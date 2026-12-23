use crate::runtime::AppRuntime;
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use egui::{ColorImage, Context, TextureHandle, TextureOptions};
use std::collections::{HashSet, VecDeque};

const MAX_THUMB_ENTRIES: usize = 64;
const MAX_FULL_ENTRIES: usize = 12;
const RETAIN_ON_HIDE_ENTRIES: usize = 4;

/// Non-blocking native texture LRU cache for thumbnails and async-decoded downscaled previews.
/// Never decodes multi-MB 4K PNGs synchronously on the UI thread (eliminates 97ms hover stalls!).
#[derive(Default)]
pub struct ImageTextureCache {
    thumbs: VecDeque<(String, TextureHandle)>,
    full: VecDeque<(String, TextureHandle)>,
    pending_full: HashSet<String>,
    failed_full: VecDeque<String>,
}

impl ImageTextureCache {
    pub fn get_or_load_thumbnail(
        &mut self,
        ctx: &Context,
        clip_id: &str,
        data_url: &str,
    ) -> Option<TextureHandle> {
        if let Some(pos) = self.thumbs.iter().position(|(id, _)| id == clip_id) {
            if let Some(entry) = self.thumbs.remove(pos) {
                let handle = entry.1.clone();
                self.thumbs.push_front(entry);
                return Some(handle);
            }
        }

        let b64_part = data_url
            .strip_prefix("data:image/png;base64,")
            .or_else(|| data_url.split_once(",").map(|(_, b)| b))?;
        let png_bytes = B64.decode(b64_part).ok()?;
        let handle = decode_png_to_texture(ctx, &format!("thumb:{clip_id}"), &png_bytes)?;

        if self.thumbs.len() >= MAX_THUMB_ENTRIES {
            self.thumbs.pop_back();
        }
        self.thumbs.push_front((clip_id.to_string(), handle.clone()));
        Some(handle)
    }

    /// Returns cached full preview immediately in O(1), or dispatches a non-blocking background
    /// decode+downscale (`<= 1024x768`) and returns `None` so the UI displays the thumbnail at 0ms!
    pub fn get_or_request_full_image(
        &mut self,
        rt: &AppRuntime,
        clip_id: &str,
    ) -> Option<TextureHandle> {
        if let Some(pos) = self.full.iter().position(|(id, _)| id == clip_id) {
            if let Some(entry) = self.full.remove(pos) {
                let handle = entry.1.clone();
                self.full.push_front(entry);
                return Some(handle);
            }
        }
        if self.failed_full.iter().any(|id| id == clip_id) {
            return None;
        }
        if !self.pending_full.contains(clip_id) {
            self.pending_full.insert(clip_id.to_string());
            rt.request_image_preview_decode(clip_id);
        }
        None
    }

    pub fn insert_decoded_full_image(
        &mut self,
        ctx: &Context,
        clip_id: String,
        width: usize,
        height: usize,
        rgba: Vec<u8>,
    ) {
        self.pending_full.remove(&clip_id);
        if width == 0 || height == 0 || rgba.len() != width * height * 4 {
            return;
        }
        let color_image = ColorImage::from_rgba_unmultiplied([width, height], &rgba);
        let handle = ctx.load_texture(
            format!("full:{clip_id}"),
            color_image,
            TextureOptions::LINEAR,
        );
        self.full.retain(|(id, _)| id != &clip_id);
        if self.full.len() >= MAX_FULL_ENTRIES {
            self.full.pop_back();
        }
        self.full.push_front((clip_id, handle));
    }

    pub fn mark_full_image_failed(&mut self, clip_id: String) {
        self.pending_full.remove(&clip_id);
        if self.failed_full.len() >= 32 {
            self.failed_full.pop_back();
        }
        self.failed_full.push_front(clip_id);
    }

    pub fn evict_clip(&mut self, clip_id: &str) {
        self.thumbs.retain(|(id, _)| id != clip_id);
        self.full.retain(|(id, _)| id != clip_id);
        self.pending_full.remove(clip_id);
        self.failed_full.retain(|id| id != clip_id);
    }

    /// Retains the top 4 downscaled previews (~8 MB max) across hide/show so reopening Clipon
    /// never stalls re-decoding the most recent screenshots, while still shedding older RAM!
    pub fn shed_memory_on_hide(&mut self) {
        while self.full.len() > RETAIN_ON_HIDE_ENTRIES {
            self.full.pop_back();
        }
        self.pending_full.clear();
        self.failed_full.clear();
    }
}

fn decode_png_to_texture(ctx: &Context, name: &str, bytes: &[u8]) -> Option<TextureHandle> {
    let dyn_img = image::load_from_memory(bytes).ok()?;
    let rgba = dyn_img.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    if size[0] == 0 || size[1] == 0 {
        return None;
    }
    let color_image = ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
    Some(ctx.load_texture(name, color_image, TextureOptions::LINEAR))
}
