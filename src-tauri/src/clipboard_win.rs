use crate::models::FileEntryInfo;
use arboard::{Clipboard, ImageData};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
use image::{DynamicImage, ExtendedColorType, ImageEncoder, RgbaImage};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

#[derive(Debug, Clone)]
pub enum RawClipboardCapture {
    PrivacyExcluded {
        reason: String,
    },
    Files {
        files: Vec<FileEntryInfo>,
        source_app: String,
        source_title: String,
        content_hash: String,
    },
    Image {
        png_bytes: Vec<u8>,
        thumbnail_data_url: String,
        width: u32,
        height: u32,
        source_app: String,
        source_title: String,
        content_hash: String,
    },
    /// Deferred-encoding raw RGBA capture: carries raw pixels into `ingest_capture` so
    /// rule-excluded apps and duplicate screenshots skip PNG & thumbnail encoding completely
    /// with ZERO TOCTOU race window if an earlier clip is concurrently evicted.
    ImageRaw {
        rgba_bytes: Vec<u8>,
        width: u32,
        height: u32,
        source_app: String,
        source_title: String,
        content_hash: String,
    },
    Text {
        text: String,
        html: Option<String>,
        source_app: String,
        source_title: String,
        content_hash: String,
    },
}

const CF_HDROP_FORMAT: u32 = 15;

#[repr(C)]
struct DropFilesHeader {
    p_files: u32,
    pt_x: i32,
    pt_y: i32,
    f_nc: i32,
    f_wide: i32,
}

#[cfg(windows)]
pub fn get_clipboard_sequence() -> u32 {
    unsafe { windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber() }
}

#[cfg(not(windows))]
pub fn get_clipboard_sequence() -> u32 {
    0
}

#[cfg(windows)]
pub fn get_foreground_hwnd() -> isize {
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() as isize }
}

#[cfg(not(windows))]
pub fn get_foreground_hwnd() -> isize {
    0
}

#[cfg(windows)]
pub fn get_source_window_info() -> (String, String) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::DataExchange::GetClipboardOwner;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId,
    };

    unsafe {
        let fg = GetForegroundWindow();
        let owner = GetClipboardOwner();
        let target_hwnd = if !fg.is_null() { fg } else { owner };
        if target_hwnd.is_null() {
            return ("System".to_string(), String::new());
        }

        let mut title_buf = [0u16; 256];
        let title_len = GetWindowTextW(target_hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32);
        let window_title = if title_len > 0 {
            String::from_utf16_lossy(&title_buf[..title_len as usize])
        } else {
            String::new()
        };

        // Prefer owner PID for clipboard attribution if available, else foreground PID
        let mut pid: u32 = 0;
        if !owner.is_null() {
            GetWindowThreadProcessId(owner, &mut pid);
        }
        if pid == 0 {
            GetWindowThreadProcessId(target_hwnd, &mut pid);
        }

        let mut exe_name = String::from("Windows");
        if pid != 0 {
            let proc_handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if !proc_handle.is_null() {
                let mut path_buf = [0u16; 520];
                let mut size = path_buf.len() as u32;
                if QueryFullProcessImageNameW(proc_handle, 0, path_buf.as_mut_ptr(), &mut size) != 0
                    && size > 0
                {
                    let full_path = String::from_utf16_lossy(&path_buf[..size as usize]);
                    if let Some(base) = Path::new(&full_path).file_name().and_then(|s| s.to_str()) {
                        exe_name = base.to_string();
                    }
                }
                CloseHandle(proc_handle);
            }
        }

        (exe_name, window_title)
    }
}

#[cfg(not(windows))]
pub fn get_source_window_info() -> (String, String) {
    ("System".to_string(), String::new())
}

fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Fast lossless PNG encoder using zlib Fast compression + Sub row filtering (5x-10x faster
/// than default PNG encoding on 1080p/2K screenshots while remaining 100% lossless PNG).
pub fn encode_png_fast(img: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity((img.width() as usize * img.height() as usize) / 2);
    let encoder = PngEncoder::new_with_quality(&mut out, CompressionType::Fast, PngFilter::Sub);
    encoder
        .write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            ExtendedColorType::Rgba8,
        )
        .map_err(|e| format!("Fast PNG encode failed: {e}"))?;
    Ok(out)
}

#[cfg(windows)]
fn cached_clipboard_format(slot: &OnceLock<u32>, name: &str) -> u32 {
    *slot.get_or_init(|| unsafe {
        windows_sys::Win32::System::DataExchange::RegisterClipboardFormatW(wide_null(name).as_ptr())
    })
}

#[cfg(windows)]
fn open_clipboard_with_retry() -> bool {
    use std::ptr::null_mut;
    use windows_sys::Win32::System::DataExchange::OpenClipboard;
    for attempt in 0..5u64 {
        if unsafe { OpenClipboard(null_mut()) } != 0 {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(8 * (attempt + 1)));
    }
    false
}

/// Checks Windows standard password manager & cloud-clipboard exclusion markers:
/// - `ExcludeClipboardContentFromMonitorProcessing`
/// - `Clipboard Viewer Ignore`
/// - `CanIncludeInClipboardHistory` == DWORD(0)
#[cfg(windows)]
pub fn check_windows_privacy_exclusion() -> Option<String> {
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

    static FMT_EXCLUDE: OnceLock<u32> = OnceLock::new();
    static FMT_VIEWER_IGNORE: OnceLock<u32> = OnceLock::new();
    static FMT_CAN_INCLUDE: OnceLock<u32> = OnceLock::new();

    unsafe {
        let fmt_exclude =
            cached_clipboard_format(&FMT_EXCLUDE, "ExcludeClipboardContentFromMonitorProcessing");
        if fmt_exclude != 0 && IsClipboardFormatAvailable(fmt_exclude) != 0 {
            return Some("ExcludeClipboardContentFromMonitorProcessing".to_string());
        }

        let fmt_viewer_ignore =
            cached_clipboard_format(&FMT_VIEWER_IGNORE, "Clipboard Viewer Ignore");
        if fmt_viewer_ignore != 0 && IsClipboardFormatAvailable(fmt_viewer_ignore) != 0 {
            return Some("Clipboard Viewer Ignore".to_string());
        }

        let fmt_can_include =
            cached_clipboard_format(&FMT_CAN_INCLUDE, "CanIncludeInClipboardHistory");
        if fmt_can_include != 0 && IsClipboardFormatAvailable(fmt_can_include) != 0 {
            if open_clipboard_with_retry() {
                let hdata = GetClipboardData(fmt_can_include);
                let mut disallowed = false;
                if !hdata.is_null() && GlobalSize(hdata) >= 4 {
                    let ptr = GlobalLock(hdata) as *const u32;
                    if !ptr.is_null() {
                        if *ptr == 0 {
                            disallowed = true;
                        }
                        GlobalUnlock(hdata);
                    }
                }
                CloseClipboard();
                if disallowed {
                    return Some("CanIncludeInClipboardHistory=0".to_string());
                }
            }
        }
    }
    None
}

#[cfg(not(windows))]
pub fn check_windows_privacy_exclusion() -> Option<String> {
    None
}

#[cfg(windows)]
fn read_clipboard_files() -> Option<Vec<FileEntryInfo>> {
    use std::ptr::null_mut;
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable,
    };
    use windows_sys::Win32::UI::Shell::{DragQueryFileW, HDROP};

    unsafe {
        if IsClipboardFormatAvailable(CF_HDROP_FORMAT) == 0 {
            return None;
        }
        if !open_clipboard_with_retry() {
            return None;
        }
        let hdata = GetClipboardData(CF_HDROP_FORMAT);
        if hdata.is_null() {
            CloseClipboard();
            return None;
        }
        let hdrop = hdata as HDROP;
        let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, null_mut(), 0);
        let mut entries = Vec::with_capacity(count as usize);
        for idx in 0..count {
            let needed = DragQueryFileW(hdrop, idx, null_mut(), 0);
            if needed == 0 {
                continue;
            }
            let mut buf = vec![0u16; (needed + 1) as usize];
            let read = DragQueryFileW(hdrop, idx, buf.as_mut_ptr(), needed + 1);
            if read > 0 {
                let path_str = String::from_utf16_lossy(&buf[..read as usize]);
                let p = Path::new(&path_str);
                let name = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&path_str)
                    .to_string();
                let meta = fs::metadata(p).ok();
                let exists = meta.is_some();
                let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
                let size_bytes = meta
                    .as_ref()
                    .map(|m| if m.is_file() { m.len() } else { 0 })
                    .unwrap_or(0);
                entries.push(FileEntryInfo {
                    path: path_str,
                    name,
                    is_dir,
                    size_bytes,
                    exists,
                });
            }
        }
        CloseClipboard();
        if entries.is_empty() {
            None
        } else {
            Some(entries)
        }
    }
}

#[cfg(not(windows))]
fn read_clipboard_files() -> Option<Vec<FileEntryInfo>> {
    None
}

#[cfg(windows)]
fn read_clipboard_html_fragment() -> Option<String> {
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

    static FMT_HTML: OnceLock<u32> = OnceLock::new();

    unsafe {
        let fmt_html = cached_clipboard_format(&FMT_HTML, "HTML Format");
        if fmt_html == 0 || IsClipboardFormatAvailable(fmt_html) == 0 {
            return None;
        }
        if !open_clipboard_with_retry() {
            return None;
        }
        let hdata = GetClipboardData(fmt_html);
        let mut out: Option<String> = None;
        if !hdata.is_null() {
            let size = GlobalSize(hdata);
            if size > 0 && size <= 2 * 1024 * 1024 {
                let ptr = GlobalLock(hdata) as *const u8;
                if !ptr.is_null() {
                    let bytes = std::slice::from_raw_parts(ptr, size);
                    let nul_pos = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
                    if let Ok(raw_utf8) = std::str::from_utf8(&bytes[..nul_pos]) {
                        out = Some(extract_cf_html_fragment(raw_utf8));
                    }
                    GlobalUnlock(hdata);
                }
            }
        }
        CloseClipboard();
        out
    }
}

#[cfg(not(windows))]
fn read_clipboard_html_fragment() -> Option<String> {
    None
}

fn extract_cf_html_fragment(cf_html: &str) -> String {
    let start_marker = "<!--StartFragment-->";
    let end_marker = "<!--EndFragment-->";
    if let (Some(s), Some(e)) = (cf_html.find(start_marker), cf_html.find(end_marker)) {
        let frag_start = s + start_marker.len();
        if e >= frag_start {
            return cf_html[frag_start..e].trim().to_string();
        }
    }
    cf_html.trim().to_string()
}

#[cfg(windows)]
fn clipboard_has_supported_format() -> bool {
    use windows_sys::Win32::System::DataExchange::IsClipboardFormatAvailable;
    const CF_TEXT: u32 = 1;
    const CF_BITMAP: u32 = 2;
    const CF_DIB: u32 = 8;
    const CF_UNICODETEXT: u32 = 13;
    const CF_DIBV5: u32 = 17;
    unsafe {
        IsClipboardFormatAvailable(CF_HDROP_FORMAT) != 0
            || IsClipboardFormatAvailable(CF_UNICODETEXT) != 0
            || IsClipboardFormatAvailable(CF_TEXT) != 0
            || IsClipboardFormatAvailable(CF_DIB) != 0
            || IsClipboardFormatAvailable(CF_DIBV5) != 0
            || IsClipboardFormatAvailable(CF_BITMAP) != 0
    }
}

#[cfg(not(windows))]
fn clipboard_has_supported_format() -> bool {
    true
}

/// Encodes raw RGBA pixels into lossless PNG + thumbnail data URL (reusing full PNG if already <= 360x240).
pub fn encode_image_and_thumbnail(
    rgba_bytes: Vec<u8>,
    width: u32,
    height: u32,
) -> Option<(Vec<u8>, String)> {
    let rgba = RgbaImage::from_raw(width, height, rgba_bytes)?;
    let png_bytes = encode_png_fast(&rgba).ok()?;
    let thumbnail_data_url = if width <= 360 && height <= 240 {
        format!("data:image/png;base64,{}", B64.encode(&png_bytes))
    } else {
        let thumb_rgba = DynamicImage::ImageRgba8(rgba).thumbnail(360, 240).to_rgba8();
        let thumb_png = encode_png_fast(&thumb_rgba).ok()?;
        format!("data:image/png;base64,{}", B64.encode(&thumb_png))
    };
    Some((png_bytes, thumbnail_data_url))
}

pub fn capture_current_clipboard_with_retry(
    honor_privacy_flags: bool,
) -> Option<RawClipboardCapture> {
    const RETRY_DELAYS_MS: [u64; 4] = [0, 15, 35, 70];
    for delay_ms in RETRY_DELAYS_MS {
        if delay_ms > 0 {
            std::thread::sleep(std::time::Duration::from_millis(delay_ms));
        }
        if let Some(captured) = capture_current_clipboard(honor_privacy_flags) {
            return Some(captured);
        }
        // If clipboard genuinely holds no supported format (empty or proprietary), avoid wasting sleep!
        if !clipboard_has_supported_format() {
            return None;
        }
    }
    None
}

pub fn capture_current_clipboard(honor_privacy_flags: bool) -> Option<RawClipboardCapture> {
    if honor_privacy_flags {
        if let Some(reason) = check_windows_privacy_exclusion() {
            return Some(RawClipboardCapture::PrivacyExcluded { reason });
        }
    }

    let (source_app, source_title) = get_source_window_info();

    // 1. Check CF_HDROP (copied files / folders in Explorer)
    if let Some(files) = read_clipboard_files() {
        let mut hasher = Sha256::new();
        hasher.update(b"FILES:");
        for f in &files {
            hasher.update(f.path.as_bytes());
            hasher.update(b"\n");
        }
        let content_hash = format!("{:x}", hasher.finalize());
        return Some(RawClipboardCapture::Files {
            files,
            source_app,
            source_title,
            content_hash,
        });
    }

    let mut cb = Clipboard::new().ok()?;

    // 2. Check Text first if non-empty (Note: copying text from browsers/IDEs should capture text, not accidental icon bitmap)
    if let Ok(text) = cb.get_text() {
        if !text.trim().is_empty() {
            let html = read_clipboard_html_fragment();
            let mut hasher = Sha256::new();
            hasher.update(b"TEXT:");
            hasher.update(text.as_bytes());
            let content_hash = format!("{:x}", hasher.finalize());
            return Some(RawClipboardCapture::Text {
                text,
                html,
                source_app,
                source_title,
                content_hash,
            });
        }
    }

    // 3. Check Image (Screenshots, Copy Image) — defer PNG/thumbnail encoding into `ingest_capture`
    //    so excluded apps and duplicate screenshots do zero PNG work with zero race window!
    if let Ok(img) = cb.get_image() {
        if img.width > 0 && img.height > 0 {
            let width = img.width as u32;
            let height = img.height as u32;
            let rgba_bytes = img.bytes.into_owned();
            if rgba_bytes.len() != (width as usize).saturating_mul(height as usize).saturating_mul(4)
            {
                return None;
            }

            let mut hasher = Sha256::new();
            hasher.update(b"IMG:");
            hasher.update(width.to_le_bytes());
            hasher.update(height.to_le_bytes());
            hasher.update(&rgba_bytes);
            let content_hash = format!("{:x}", hasher.finalize());

            return Some(RawClipboardCapture::ImageRaw {
                rgba_bytes,
                width,
                height,
                source_app,
                source_title,
                content_hash,
            });
        }
    }

    None
}

pub fn write_text_to_clipboard(text: &str, html: Option<&str>) -> Result<(), String> {
    if let Some(html_frag) = html {
        if write_text_and_html_win32(text, html_frag).is_ok() {
            return Ok(());
        }
    }
    let mut cb = Clipboard::new().map_err(|e| format!("Clipboard open error: {e}"))?;
    cb.set_text(text.to_string())
        .map_err(|e| format!("Failed to write text to clipboard: {e}"))
}

#[cfg(windows)]
fn build_cf_html_payload(fragment: &str) -> Vec<u8> {
    let prefix = "<!DOCTYPE html><html><body><!--StartFragment-->";
    let suffix = "<!--EndFragment--></body></html>";
    let header_template = "Version:0.9\r\nStartHTML:0000000000\r\nEndHTML:0000000000\r\nStartFragment:0000000000\r\nEndFragment:0000000000\r\n";
    let start_html = header_template.len();
    let start_frag = start_html + prefix.len();
    let end_frag = start_frag + fragment.len();
    let end_html = end_frag + suffix.len();
    let header = format!(
        "Version:0.9\r\nStartHTML:{start_html:010}\r\nEndHTML:{end_html:010}\r\nStartFragment:{start_frag:010}\r\nEndFragment:{end_frag:010}\r\n"
    );
    let mut out = Vec::with_capacity(end_html + 1);
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(prefix.as_bytes());
    out.extend_from_slice(fragment.as_bytes());
    out.extend_from_slice(suffix.as_bytes());
    out.push(0);
    out
}

#[cfg(windows)]
fn write_text_and_html_win32(text: &str, html_fragment: &str) -> Result<(), String> {
    use std::ptr::copy_nonoverlapping;
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT,
    };

    const CF_UNICODETEXT_FMT: u32 = 13;
    static FMT_HTML_WRITE: OnceLock<u32> = OnceLock::new();

    unsafe {
        if !open_clipboard_with_retry() {
            return Err("OpenClipboard failed".to_string());
        }
        EmptyClipboard();

        // 1. CF_UNICODETEXT
        let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let byte_len = utf16.len() * 2;
        let h_text = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, byte_len);
        if !h_text.is_null() {
            let dst = GlobalLock(h_text) as *mut u8;
            if !dst.is_null() {
                copy_nonoverlapping(utf16.as_ptr() as *const u8, dst, byte_len);
                GlobalUnlock(h_text);
                if SetClipboardData(CF_UNICODETEXT_FMT, h_text).is_null() {
                    GlobalFree(h_text);
                }
            } else {
                GlobalFree(h_text);
            }
        }

        // 2. HTML Format
        let fmt_html = cached_clipboard_format(&FMT_HTML_WRITE, "HTML Format");
        if fmt_html != 0 {
            let cf_html = build_cf_html_payload(html_fragment);
            let h_html = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, cf_html.len());
            if !h_html.is_null() {
                let dst = GlobalLock(h_html) as *mut u8;
                if !dst.is_null() {
                    copy_nonoverlapping(cf_html.as_ptr(), dst, cf_html.len());
                    GlobalUnlock(h_html);
                    if SetClipboardData(fmt_html, h_html).is_null() {
                        GlobalFree(h_html);
                    }
                } else {
                    GlobalFree(h_html);
                }
            }
        }

        CloseClipboard();
    }
    Ok(())
}

#[cfg(not(windows))]
fn write_text_and_html_win32(_text: &str, _html_fragment: &str) -> Result<(), String> {
    Err("Unsupported platform".to_string())
}

pub fn write_image_png_to_clipboard(png_bytes: &[u8]) -> Result<(), String> {
    let img = image::load_from_memory(png_bytes)
        .map_err(|e| format!("Failed to decode PNG image: {e}"))?
        .to_rgba8();
    let (w, h) = img.dimensions();
    let mut cb = Clipboard::new().map_err(|e| format!("Clipboard open error: {e}"))?;
    cb.set_image(ImageData {
        width: w as usize,
        height: h as usize,
        bytes: Cow::Owned(img.into_raw()),
    })
    .map_err(|e| format!("Failed to set clipboard image: {e}"))
}

#[cfg(windows)]
pub fn write_files_to_clipboard(paths: &[String]) -> Result<(), String> {
    use std::mem::size_of;
    use std::ptr::copy_nonoverlapping;
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT,
    };

    if paths.is_empty() {
        return Err("No file paths provided".to_string());
    }

    let mut wide_list: Vec<u16> = Vec::new();
    for p in paths {
        wide_list.extend(p.encode_utf16());
        wide_list.push(0);
    }
    wide_list.push(0); // Double-null terminator required by DROPFILES

    let header_size = size_of::<DropFilesHeader>();
    let total_bytes = header_size + wide_list.len() * 2;

    unsafe {
        if !open_clipboard_with_retry() {
            return Err("OpenClipboard failed for CF_HDROP".to_string());
        }
        EmptyClipboard();
        let hmem = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, total_bytes);
        if hmem.is_null() {
            CloseClipboard();
            return Err("GlobalAlloc failed".to_string());
        }
        let ptr = GlobalLock(hmem) as *mut u8;
        if ptr.is_null() {
            GlobalFree(hmem);
            CloseClipboard();
            return Err("GlobalLock failed".to_string());
        }

        let header = DropFilesHeader {
            p_files: header_size as u32,
            pt_x: 0,
            pt_y: 0,
            f_nc: 0,
            f_wide: 1, // Unicode UTF-16 paths
        };
        copy_nonoverlapping(
            &header as *const DropFilesHeader as *const u8,
            ptr,
            header_size,
        );
        copy_nonoverlapping(
            wide_list.as_ptr() as *const u8,
            ptr.add(header_size),
            wide_list.len() * 2,
        );
        GlobalUnlock(hmem);

        let res = SetClipboardData(CF_HDROP_FORMAT, hmem);
        if res.is_null() {
            GlobalFree(hmem);
        }
        CloseClipboard();
        if res.is_null() {
            return Err("SetClipboardData(CF_HDROP) failed".to_string());
        }
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn write_files_to_clipboard(_paths: &[String]) -> Result<(), String> {
    Err("CF_HDROP only supported on Windows".to_string())
}

#[cfg(windows)]
pub fn hide_window_win32(hwnd_val: isize) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};
    if hwnd_val != 0 {
        unsafe {
            ShowWindow(hwnd_val as HWND, SW_HIDE);
        }
    }
}

#[cfg(not(windows))]
pub fn hide_window_win32(_hwnd_val: isize) {}

#[cfg(windows)]
pub fn is_window_visible_win32(hwnd_val: isize) -> bool {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible;
    hwnd_val != 0 && unsafe { IsWindowVisible(hwnd_val as HWND) != 0 }
}

#[cfg(not(windows))]
pub fn is_window_visible_win32(_hwnd_val: isize) -> bool {
    false
}

/// Shows a window topmost on screen WITHOUT stealing focus or caret from the user's active editor
/// (macOS NSPanel `.nonactivatingPanel` equivalent for Hold Ctrl+V Quick-Select mode).
#[cfg(windows)]
pub fn show_window_topmost_no_activate(hwnd_val: isize) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, ShowWindow, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SWP_SHOWWINDOW, SW_SHOWNOACTIVATE,
    };

    if hwnd_val == 0 {
        return;
    }
    unsafe {
        let hwnd = hwnd_val as HWND;
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

#[cfg(not(windows))]
pub fn show_window_topmost_no_activate(_hwnd_val: isize) {}

/// Reliably shows and activates a window into foreground (for normal Search overlay mode).
#[cfg(windows)]
pub fn show_window_and_activate(hwnd_val: isize) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, SetWindowPos, ShowWindow, HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE,
        SWP_SHOWWINDOW, SW_SHOW,
    };

    if hwnd_val == 0 {
        return;
    }
    unsafe {
        let hwnd = hwnd_val as HWND;
        ShowWindow(hwnd, SW_SHOW);
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        );
        BringWindowToTop(hwnd);
    }
    focus_target_hwnd(hwnd_val);
}

#[cfg(not(windows))]
pub fn show_window_and_activate(_hwnd_val: isize) {}

/// Transfers foreground focus to `target_hwnd` using `AttachThreadInput`.
/// Returns `true` if focus actually had to be switched from another window, `false` if `target_hwnd`
/// was ALREADY the foreground window.
#[cfg(windows)]
pub fn focus_target_hwnd(target_hwnd: isize) -> bool {
    use std::mem::{size_of, zeroed};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, IsWindow,
        SetForegroundWindow, ShowWindow, SW_RESTORE,
    };

    const VK_UNASSIGNED_UNLOCK: u16 = 0xE8;

    if target_hwnd == 0 {
        return false;
    }
    unsafe {
        let hwnd = target_hwnd as HWND;
        if IsWindow(hwnd) == 0 {
            return false;
        }
        let fg = GetForegroundWindow();
        if fg == hwnd {
            return false; // Already foreground — do not touch focus or disturb active caret!
        }
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        let cur_tid = GetCurrentThreadId();
        let fg_tid = if !fg.is_null() {
            GetWindowThreadProcessId(fg, std::ptr::null_mut())
        } else {
            0
        };
        let target_tid = GetWindowThreadProcessId(hwnd, std::ptr::null_mut());

        if fg_tid != 0 && fg_tid != cur_tid {
            AttachThreadInput(cur_tid, fg_tid, 1);
        }
        if target_tid != 0 && target_tid != cur_tid && target_tid != fg_tid {
            AttachThreadInput(cur_tid, target_tid, 1);
        }

        // Unlock win32k foreground lock even when a mouse click went to out-of-process msedgewebview2.exe
        let make_unlock = |up: bool| -> INPUT {
            let mut input: INPUT = zeroed();
            input.r#type = INPUT_KEYBOARD;
            input.Anonymous = INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_UNASSIGNED_UNLOCK,
                    wScan: 0,
                    dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                    time: 0,
                    dwExtraInfo: crate::keyboard_hook::CLIPON_INJECTED_EXTRA_INFO,
                },
            };
            input
        };
        let unlock_inputs = [make_unlock(false), make_unlock(true)];
        SendInput(
            unlock_inputs.len() as u32,
            unlock_inputs.as_ptr(),
            size_of::<INPUT>() as i32,
        );

        BringWindowToTop(hwnd);
        SetForegroundWindow(hwnd);

        if target_tid != 0 && target_tid != cur_tid && target_tid != fg_tid {
            AttachThreadInput(cur_tid, target_tid, 0);
        }
        if fg_tid != 0 && fg_tid != cur_tid {
            AttachThreadInput(cur_tid, fg_tid, 0);
        }
        true
    }
}

#[cfg(not(windows))]
pub fn focus_target_hwnd(_target_hwnd: isize) -> bool {
    false
}

/// Restores focus to the target application HWND (if not already focused) and synthesizes a clean
/// `Ctrl+V` paste keystroke. Pass `switched_focus_earlier = true` if `focus_target_hwnd` was just
/// called prior to hiding Clipon (e.g. after a mouse click activated Clipon), ensuring the target
/// window has 35ms to process `WM_ACTIVATE` and restore child-control caret focus before paste!
#[cfg(windows)]
pub fn restore_focus_and_send_paste_ext(target_hwnd: isize, switched_focus_earlier: bool) {
    use std::mem::{size_of, zeroed};
    use std::sync::OnceLock;
    use std::thread;
    use std::time::Duration;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
        KEYEVENTF_KEYUP, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_MENU, VK_RCONTROL, VK_RMENU,
        VK_RSHIFT, VK_SHIFT,
    };

    const VK_V_KEY: u16 = 0x56;
    static CACHED_SCANCODES: OnceLock<(u16, u16)> = OnceLock::new();

    unsafe {
        let &(scan_lctrl, scan_v) = CACHED_SCANCODES.get_or_init(|| {
            (
                MapVirtualKeyW(VK_LCONTROL as u32, 0) as u16,
                MapVirtualKeyW(VK_V_KEY as u32, 0) as u16,
            )
        });

        let switched_now = focus_target_hwnd(target_hwnd);
        let focus_changed = switched_focus_earlier || switched_now;

        // Only wait if Alt or Shift is actually held (e.g., global hotkey Alt+Shift+V / Alt+1..9)
        let mut waited_for_mods = false;
        for _ in 0..12 {
            let alt_down = (GetAsyncKeyState(VK_MENU as i32) as u16 & 0x8000) != 0;
            let shift_down = (GetAsyncKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0;
            if !alt_down && !shift_down {
                break;
            }
            waited_for_mods = true;
            thread::sleep(Duration::from_millis(12));
        }

        // Zero sleep when target window never lost focus; 35ms settle delay when focus switched
        // back from Clipon (e.g. mouse single-click or Search mode) so target child editor regains caret!
        if focus_changed || waited_for_mods {
            thread::sleep(Duration::from_millis(35));
        }

        let make_key = |vk: u16, scan: u16, up: bool| -> INPUT {
            let mut input: INPUT = zeroed();
            input.r#type = INPUT_KEYBOARD;
            input.Anonymous = INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: scan,
                    dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                    time: 0,
                    dwExtraInfo: crate::keyboard_hook::CLIPON_INJECTED_EXTRA_INFO,
                },
            };
            input
        };

        let mut inputs: Vec<INPUT> = Vec::with_capacity(8);

        // Only release a modifier if it is physically held right now (never send bogus Alt Up!)
        for mod_vk in [VK_LMENU, VK_RMENU, VK_LSHIFT, VK_RSHIFT, VK_RCONTROL] {
            if (GetAsyncKeyState(mod_vk as i32) as u16 & 0x8000) != 0 {
                let sc = MapVirtualKeyW(mod_vk as u32, 0) as u16;
                inputs.push(make_key(mod_vk, sc, true));
            }
        }

        inputs.push(make_key(VK_LCONTROL, scan_lctrl, false));
        inputs.push(make_key(VK_V_KEY, scan_v, false));
        inputs.push(make_key(VK_V_KEY, scan_v, true));
        inputs.push(make_key(VK_LCONTROL, scan_lctrl, true));

        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            size_of::<INPUT>() as i32,
        );
    }
}

#[cfg(not(windows))]
pub fn restore_focus_and_send_paste_ext(_target_hwnd: isize, _switched_focus_earlier: bool) {}

pub fn restore_focus_and_send_paste(target_hwnd: isize) {
    restore_focus_and_send_paste_ext(target_hwnd, false);
}

#[cfg(not(windows))]
pub fn restore_focus_and_send_paste(_target_hwnd: isize) {}
