use crate::clipboard_win::{
    capture_current_clipboard_with_retry, get_clipboard_sequence, get_foreground_hwnd,
    hide_window_win32, is_window_visible_win32, restore_focus_and_send_paste,
    restore_focus_and_send_paste_ext, show_window_and_activate, show_window_topmost_no_activate,
    write_files_to_clipboard, write_image_png_to_clipboard, write_text_to_clipboard,
    RawClipboardCapture,
};
use crate::db::{render_snippet_template, AppDatabase};
use crate::keyboard_hook;
use crate::models::{AppSettings, ClipItem, ClipKind, StackOrder, StackState, SyncResult};
use crate::platform_win::{center_window_on_active_monitor, CLIPON_MONITOR_WND_CLASS};
use crate::stack::PasteStackManager;
use crate::sync::sync_pinned_and_snippets;
use chrono::Utc;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicIsize, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;
use winit::event_loop::EventLoopProxy;

/// Cached Win32 HWND of the main native window, captured once on the UI thread after creation.
/// Reading this atomic avoids any cross-thread window calls inside `WH_KEYBOARD_LL`!
static MAIN_WINDOW_HWND: AtomicIsize = AtomicIsize::new(0);
static LAST_OVERLAY_SHOWN_EPOCH_MS: AtomicI64 = AtomicI64::new(0);
static PREVENT_BLUR_AUTO_HIDE: AtomicBool = AtomicBool::new(false);
static OVERLAY_HAD_FOREGROUND: AtomicBool = AtomicBool::new(false);
static POPUP_PICKER_OPEN: AtomicBool = AtomicBool::new(false);

pub fn set_main_window_hwnd(hwnd: isize) {
    MAIN_WINDOW_HWND.store(hwnd, Ordering::SeqCst);
}

pub fn main_window_hwnd() -> isize {
    MAIN_WINDOW_HWND.load(Ordering::Relaxed)
}

pub fn is_popup_picker_open() -> bool {
    POPUP_PICKER_OPEN.load(Ordering::Relaxed)
}

pub fn mark_overlay_shown_now() {
    LAST_OVERLAY_SHOWN_EPOCH_MS.store(Utc::now().timestamp_millis(), Ordering::Relaxed);
    OVERLAY_HAD_FOREGROUND.store(false, Ordering::Relaxed);
    POPUP_PICKER_OPEN.store(true, Ordering::Relaxed);
}

pub fn last_overlay_shown_epoch_ms() -> i64 {
    LAST_OVERLAY_SHOWN_EPOCH_MS.load(Ordering::Relaxed)
}

pub fn set_prevent_blur_auto_hide(prevent: bool) {
    PREVENT_BLUR_AUTO_HIDE.store(prevent, Ordering::Relaxed);
    if prevent {
        POPUP_PICKER_OPEN.store(false, Ordering::Relaxed);
    }
}

pub fn prevent_blur_auto_hide() -> bool {
    PREVENT_BLUR_AUTO_HIDE.load(Ordering::Relaxed)
}

#[derive(Debug, Clone)]
pub enum UiEvent {
    RequestRepaint,
    ShowOverlay { focus_search: bool },
    HideOverlay,
    QuickSelectOpen {
        clips: Vec<Arc<ClipItem>>,
        selected_index: usize,
    },
    QuickSelectIndex(usize),
    QuickSelectStayOpen,
    QuickSelectCancel,
    ClipsUpdated,
    StackUpdated(StackState),
    SettingsUpdated(AppSettings),
    SnippetsUpdated,
    RebindHotkeys(AppSettings),
    GlobalHotkeyTriggered(u32),
    TrayLeftClick,
    TrayMenuAction(String),
    SyncFinished(Result<SyncResult, String>),
    ImagePreviewDecoded {
        clip_id: String,
        width: usize,
        height: usize,
        rgba: Vec<u8>,
    },
    ImagePreviewFailed {
        clip_id: String,
    },
    Toast(String),
    Quit,
}

#[derive(Debug, Clone)]
pub struct QuickSelectSession {
    pub clips: Vec<Arc<ClipItem>>,
    pub index: usize,
    pub target_hwnd: isize,
}

pub struct AppState {
    pub db: Arc<AppDatabase>,
    pub stack: Arc<Mutex<PasteStackManager>>,
    pub quick_select: Arc<Mutex<Option<QuickSelectSession>>>,
    pub writing_self_clipboard: Arc<AtomicBool>,
    pub ignore_clipboard_seq: Arc<AtomicU32>,
    pub last_target_hwnd: Arc<AtomicIsize>,
    pub monitoring_enabled: Arc<AtomicBool>,
    pub honor_privacy_flags: Arc<AtomicBool>,
    pub auto_paste_on_select: Arc<AtomicBool>,
}

impl AppState {
    pub fn new(db: Arc<AppDatabase>) -> Self {
        let settings = db.get_settings();
        Self {
            db,
            stack: Arc::new(Mutex::new(PasteStackManager::new())),
            quick_select: Arc::new(Mutex::new(None)),
            writing_self_clipboard: Arc::new(AtomicBool::new(false)),
            ignore_clipboard_seq: Arc::new(AtomicU32::new(0)),
            last_target_hwnd: Arc::new(AtomicIsize::new(get_foreground_hwnd())),
            monitoring_enabled: Arc::new(AtomicBool::new(settings.monitoring_enabled)),
            honor_privacy_flags: Arc::new(AtomicBool::new(
                settings.honor_windows_privacy_flags,
            )),
            auto_paste_on_select: Arc::new(AtomicBool::new(settings.auto_paste_on_select)),
        }
    }
}

#[derive(Clone)]
pub struct AppRuntime {
    pub state: Arc<AppState>,
    proxy: Option<EventLoopProxy<UiEvent>>,
    settings_tx: Arc<Mutex<Option<mpsc::Sender<(AppSettings, bool)>>>>,
    image_req_slot: Arc<(Mutex<Option<String>>, Condvar)>,
}

impl AppRuntime {
    pub fn new(state: Arc<AppState>, proxy: Option<EventLoopProxy<UiEvent>>) -> Self {
        let rt = Self {
            state,
            proxy,
            settings_tx: Arc::new(Mutex::new(None)),
            image_req_slot: Arc::new((Mutex::new(None), Condvar::new())),
        };
        if rt.proxy.is_some() {
            rt.spawn_background_workers();
        }
        rt
    }

    fn spawn_background_workers(&self) {
        // 1. Dedicated serialized settings persistence worker (0ms UI-thread SQLite blocking)
        let (tx, rx) = mpsc::channel::<(AppSettings, bool)>();
        if let Ok(mut guard) = self.settings_tx.lock() {
            *guard = Some(tx);
        }
        let rt_cfg = self.clone();
        thread::spawn(move || {
            while let Ok((mut latest, mut need_retention)) = rx.recv() {
                // Coalesce rapid consecutive toggles so only the latest state hits disk
                while let Ok((next, next_ret)) = rx.try_recv() {
                    latest = next;
                    need_retention |= next_ret;
                }
                if let Ok(pruned) = rt_cfg
                    .state
                    .db
                    .persist_settings_and_retention(&latest, need_retention)
                {
                    if pruned > 0 {
                        rt_cfg.emit(UiEvent::ClipsUpdated);
                    }
                }
            }
        });

        // 2. Coalesced background image preview decoder & downscaler (<= 1024x768)
        // Eliminates 97ms synchronous 4K PNG decodes on the UI thread!
        let slot = Arc::clone(&self.image_req_slot);
        let rt_img = self.clone();
        thread::spawn(move || {
            const MAX_PREVIEW_W: u32 = 1024;
            const MAX_PREVIEW_H: u32 = 768;

            loop {
                let clip_id = {
                    let (lock, cvar) = &*slot;
                    let Ok(mut guard) = lock.lock() else {
                        break;
                    };
                    while guard.is_none() {
                        match cvar.wait(guard) {
                            Ok(g) => guard = g,
                            Err(_) => return,
                        }
                    }
                    guard.take().unwrap()
                };

                let decoded = (|| -> Option<(usize, usize, Vec<u8>)> {
                    let png = rt_img.state.db.read_decrypted_image_png(&clip_id).ok()?;
                    let mut dyn_img = image::load_from_memory(&png).ok()?;
                    let (w, h) = (dyn_img.width(), dyn_img.height());
                    if w > MAX_PREVIEW_W || h > MAX_PREVIEW_H {
                        dyn_img = dyn_img.resize(
                            MAX_PREVIEW_W,
                            MAX_PREVIEW_H,
                            image::imageops::FilterType::Triangle,
                        );
                    }
                    let rgba = dyn_img.to_rgba8();
                    let (rw, rh) = (rgba.width() as usize, rgba.height() as usize);
                    if rw == 0 || rh == 0 {
                        return None;
                    }
                    Some((rw, rh, rgba.into_raw()))
                })();

                match decoded {
                    Some((width, height, rgba)) => {
                        rt_img.emit(UiEvent::ImagePreviewDecoded {
                            clip_id,
                            width,
                            height,
                            rgba,
                        });
                    }
                    None => {
                        rt_img.emit(UiEvent::ImagePreviewFailed { clip_id });
                    }
                }
            }
        });
    }

    /// Requests asynchronous background decode & downscale for an image clip preview.
    /// Coalesces rapid hover sweeps so only the latest hovered clip is decoded.
    pub fn request_image_preview_decode(&self, clip_id: &str) {
        let (lock, cvar) = &*self.image_req_slot;
        if let Ok(mut guard) = lock.lock() {
            *guard = Some(clip_id.to_string());
            cvar.notify_one();
        }
    }

    #[inline]
    pub fn emit(&self, ev: UiEvent) {
        if let Some(proxy) = &self.proxy {
            let _ = proxy.send_event(ev);
        }
    }

    pub fn record_target_hwnd_if_external(&self, candidate_hwnd: isize) {
        let main_hwnd = main_window_hwnd();
        if candidate_hwnd != 0 && candidate_hwnd != main_hwnd {
            self.state
                .last_target_hwnd
                .store(candidate_hwnd, Ordering::SeqCst);
        }
    }

    pub fn hide_main_window(&self) {
        OVERLAY_HAD_FOREGROUND.store(false, Ordering::Relaxed);
        POPUP_PICKER_OPEN.store(false, Ordering::Relaxed);
        if let Ok(mut guard) = self.state.quick_select.lock() {
            *guard = None;
        }
        hide_window_win32(main_window_hwnd());
        self.emit(UiEvent::HideOverlay);
    }

    pub fn show_overlay_window(&self) {
        self.show_overlay_window_for_target(get_foreground_hwnd(), false);
    }

    pub fn show_overlay_window_for_target(&self, target_hwnd: isize, quick_select: bool) {
        self.record_target_hwnd_if_external(target_hwnd);
        mark_overlay_shown_now();
        let hwnd = main_window_hwnd();
        center_window_on_active_monitor(hwnd);
        if quick_select {
            show_window_topmost_no_activate(hwnd);
        } else {
            show_window_and_activate(hwnd);
            self.emit(UiEvent::ShowOverlay { focus_search: true });
        }
    }

    pub fn toggle_overlay_window(&self) {
        self.toggle_overlay_window_for_target(get_foreground_hwnd());
    }

    pub fn toggle_overlay_window_for_target(&self, target_hwnd: isize) {
        let is_vis = is_window_visible_win32(main_window_hwnd());
        if is_vis {
            self.cancel_quick_select_session(true);
        } else {
            self.show_overlay_window_for_target(target_hwnd, false);
        }
    }

    /// Starts a backend-authoritative Quick-Select session (Hold Ctrl+V -> tap V -> release Ctrl).
    /// Zero-copy `Arc<ClipItem>` query + instant Win32 topmost non-activating reveal (< 1ms).
    pub fn start_quick_select_session(&self, target_hwnd: isize) {
        let effective_target = if target_hwnd != 0 && target_hwnd != main_window_hwnd() {
            target_hwnd
        } else {
            self.state.last_target_hwnd.load(Ordering::SeqCst)
        };
        self.record_target_hwnd_if_external(effective_target);

        let clips = self
            .state
            .db
            .query_clip_refs(None, Some("all"), 300)
            .unwrap_or_default();

        if let Ok(mut guard) = self.state.quick_select.lock() {
            *guard = Some(QuickSelectSession {
                clips: clips.clone(),
                index: 0,
                target_hwnd: effective_target,
            });
        }

        mark_overlay_shown_now();
        let hwnd = main_window_hwnd();
        center_window_on_active_monitor(hwnd);
        show_window_topmost_no_activate(hwnd);
        self.emit(UiEvent::QuickSelectOpen {
            clips,
            selected_index: 0,
        });
    }

    pub fn activate_overlay_after_quick_select(&self) {
        mark_overlay_shown_now();
        show_window_and_activate(main_window_hwnd());
        self.emit(UiEvent::QuickSelectStayOpen);
    }

    pub fn sync_quick_select_index_from_ui(&self, index: usize) {
        if let Ok(mut guard) = self.state.quick_select.lock() {
            if let Some(session) = guard.as_mut() {
                if index < session.clips.len() {
                    session.index = index;
                }
            }
        }
    }

    pub fn cycle_quick_select_session(&self, delta: i32) {
        let next_idx = {
            let Ok(mut guard) = self.state.quick_select.lock() else {
                return;
            };
            let Some(session) = guard.as_mut() else {
                return;
            };
            let len = session.clips.len();
            if len == 0 {
                return;
            }
            let step =
                ((session.index as isize + delta as isize).rem_euclid(len as isize)) as usize;
            session.index = step;
            step
        };
        self.emit(UiEvent::QuickSelectIndex(next_idx));
    }

    /// Confirms the active Quick-Select session on Ctrl release / Enter with sub-1ms hot-path latency:
    /// hides via raw Win32 immediately, writes cached clip to clipboard, and injects paste BEFORE
    /// running SQLite metadata updates on a background thread.
    pub fn confirm_quick_select_session(&self) {
        let session_opt = self
            .state
            .quick_select
            .lock()
            .ok()
            .and_then(|mut g| g.take());

        let Some(session) = session_opt else {
            self.emit(UiEvent::QuickSelectCancel);
            return;
        };

        let auto_paste = self.state.auto_paste_on_select.load(Ordering::Relaxed);
        let was_already_fg = get_foreground_hwnd() == session.target_hwnd;

        OVERLAY_HAD_FOREGROUND.store(false, Ordering::Relaxed);
        POPUP_PICKER_OPEN.store(false, Ordering::Relaxed);
        hide_window_win32(main_window_hwnd());

        if let Some(clip) = session.clips.get(session.index) {
            if self
                .write_clip_to_system_clipboard(clip, false, None)
                .is_ok()
            {
                if auto_paste {
                    restore_focus_and_send_paste_ext(session.target_hwnd, !was_already_fg);
                }
                let clip_id = clip.id.clone();
                let rt = self.clone();
                thread::spawn(move || {
                    rt.emit(UiEvent::HideOverlay);
                    rt.emit(UiEvent::QuickSelectCancel);
                    rt.state.db.touch_clip_used(&clip_id);
                    rt.emit(UiEvent::ClipsUpdated);
                });
                return;
            }
        }

        self.emit(UiEvent::HideOverlay);
        self.emit(UiEvent::QuickSelectCancel);
    }

    pub fn cancel_quick_select_session(&self, hide_window: bool) {
        keyboard_hook::abort_quick_select_mode();
        if let Ok(mut guard) = self.state.quick_select.lock() {
            *guard = None;
        }
        self.emit(UiEvent::QuickSelectCancel);
        if hide_window {
            self.hide_main_window();
        }
    }

    fn with_self_clipboard_write<F>(&self, op: F) -> Result<(), String>
    where
        F: FnOnce() -> Result<(), String>,
    {
        self.state
            .writing_self_clipboard
            .store(true, Ordering::SeqCst);
        let res = op();
        if res.is_ok() {
            let seq = get_clipboard_sequence();
            self.state
                .ignore_clipboard_seq
                .store(seq, Ordering::SeqCst);
        }
        self.state
            .writing_self_clipboard
            .store(false, Ordering::SeqCst);
        res
    }

    fn hide_window_and_trigger_paste(&self, auto_paste: bool) {
        let target_hwnd = self.state.last_target_hwnd.load(Ordering::SeqCst);
        let was_already_fg = get_foreground_hwnd() == target_hwnd;
        self.hide_main_window();
        if auto_paste {
            thread::spawn(move || {
                restore_focus_and_send_paste_ext(target_hwnd, !was_already_fg);
            });
        }
    }

    pub fn write_clip_to_system_clipboard(
        &self,
        clip: &ClipItem,
        plain_text_only: bool,
        override_text: Option<&str>,
    ) -> Result<(), String> {
        self.with_self_clipboard_write(|| {
            if let Some(custom_txt) = override_text {
                return write_text_to_clipboard(custom_txt, None);
            }

            match clip.kind {
                ClipKind::Image => {
                    let png = self.state.db.read_decrypted_image_png(&clip.id)?;
                    write_image_png_to_clipboard(&png)
                }
                ClipKind::Files => {
                    if plain_text_only {
                        write_text_to_clipboard(&clip.content, None)
                    } else if let Some(files) = &clip.files {
                        let paths: Vec<String> = files.iter().map(|f| f.path.clone()).collect();
                        write_files_to_clipboard(&paths)
                    } else {
                        write_text_to_clipboard(&clip.content, None)
                    }
                }
                _ => {
                    let html = if plain_text_only {
                        None
                    } else {
                        clip.html_content.as_deref()
                    };
                    write_text_to_clipboard(&clip.content, html)
                }
            }
        })
    }

    pub fn paste_clip(
        &self,
        clip: &ClipItem,
        plain_text_only: bool,
        override_text: Option<&str>,
    ) -> Result<(), String> {
        keyboard_hook::abort_quick_select_mode();
        if let Ok(mut guard) = self.state.quick_select.lock() {
            *guard = None;
        }
        self.write_clip_to_system_clipboard(clip, plain_text_only, override_text)?;
        let auto_paste = self.state.auto_paste_on_select.load(Ordering::Relaxed);
        self.hide_window_and_trigger_paste(auto_paste);
        self.emit(UiEvent::QuickSelectCancel);
        let clip_id = clip.id.clone();
        let rt = self.clone();
        thread::spawn(move || {
            rt.state.db.touch_clip_used(&clip_id);
            rt.emit(UiEvent::ClipsUpdated);
        });
        Ok(())
    }

    pub fn copy_clip_only(
        &self,
        clip: &ClipItem,
        plain_text_only: bool,
        override_text: Option<&str>,
    ) -> Result<(), String> {
        self.write_clip_to_system_clipboard(clip, plain_text_only, override_text)?;
        self.state.db.touch_clip_used(&clip.id);
        self.emit(UiEvent::ClipsUpdated);
        Ok(())
    }

    pub fn toggle_pin_clip(&self, id: &str) -> Result<ClipItem, String> {
        let updated = self.state.db.toggle_pin(id)?;
        self.emit(UiEvent::ClipsUpdated);
        Ok(updated)
    }

    pub fn update_clip_content(&self, id: &str, content: &str) -> Result<ClipItem, String> {
        let updated = self.state.db.update_clip_text(id, content)?;
        self.emit(UiEvent::ClipsUpdated);
        Ok(updated)
    }

    pub fn delete_clip_item(&self, id: &str) -> Result<(), String> {
        self.state.db.delete_clip(id)?;
        self.emit(UiEvent::ClipsUpdated);
        Ok(())
    }

    pub fn clear_unpinned_clips(&self) -> Result<usize, String> {
        let count = self.state.db.clear_unpinned_history()?;
        self.emit(UiEvent::ClipsUpdated);
        Ok(count)
    }

    pub fn create_manual_clip(&self, text: &str, pin: bool) -> Result<ClipItem, String> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err("内容不能为空".to_string());
        }
        let mut hasher = Sha256::new();
        hasher.update(b"TEXT:");
        hasher.update(trimmed.as_bytes());
        let content_hash = format!("{:x}", hasher.finalize());

        let item = self
            .state
            .db
            .ingest_capture(RawClipboardCapture::Text {
                text: trimmed.to_string(),
                html: None,
                source_app: "clipon.exe".to_string(),
                source_title: "Clipon Manual Entry".to_string(),
                content_hash,
            })?
            .ok_or_else(|| "创建条目被排除规则拦截".to_string())?;

        let final_item = if pin && !item.is_pinned {
            self.state.db.toggle_pin(&item.id)?
        } else {
            item
        };
        self.emit(UiEvent::ClipsUpdated);
        Ok(final_item)
    }

    // ---------------- Paste Stack ----------------

    pub fn get_stack_state(&self) -> StackState {
        self.state
            .stack
            .lock()
            .map(|g| g.state())
            .unwrap_or(StackState {
                collect_mode: false,
                order: StackOrder::Fifo,
                items: Vec::new(),
            })
    }

    pub fn set_stack_collect_mode(&self, enabled: bool) -> Result<StackState, String> {
        let st = {
            let mut guard = self
                .state
                .stack
                .lock()
                .map_err(|_| "Stack lock poisoned")?;
            guard.set_collect_mode(enabled)
        };
        self.emit(UiEvent::StackUpdated(st.clone()));
        Ok(st)
    }

    pub fn set_stack_order(&self, order: StackOrder) -> Result<StackState, String> {
        let st = {
            let mut guard = self
                .state
                .stack
                .lock()
                .map_err(|_| "Stack lock poisoned")?;
            guard.set_order(order)
        };
        self.emit(UiEvent::StackUpdated(st.clone()));
        Ok(st)
    }

    pub fn push_clip_to_stack(&self, clip: &ClipItem) -> Result<StackState, String> {
        let st = {
            let mut guard = self
                .state
                .stack
                .lock()
                .map_err(|_| "Stack lock poisoned")?;
            guard.push_clip(clip)
        };
        self.emit(UiEvent::StackUpdated(st.clone()));
        Ok(st)
    }

    pub fn remove_stack_entry(&self, entry_id: &str) -> Result<StackState, String> {
        let st = {
            let mut guard = self
                .state
                .stack
                .lock()
                .map_err(|_| "Stack lock poisoned")?;
            guard.remove_entry(entry_id)
        };
        self.emit(UiEvent::StackUpdated(st.clone()));
        Ok(st)
    }

    pub fn clear_stack(&self) -> Result<StackState, String> {
        let st = {
            let mut guard = self
                .state
                .stack
                .lock()
                .map_err(|_| "Stack lock poisoned")?;
            guard.clear()
        };
        self.emit(UiEvent::StackUpdated(st.clone()));
        Ok(st)
    }

    pub fn execute_pop_and_paste_stack(
        &self,
        called_from_global_hotkey: bool,
    ) -> Result<Option<String>, String> {
        let (popped, new_state) = {
            let mut guard = self
                .state
                .stack
                .lock()
                .map_err(|_| "Stack lock poisoned")?;
            let next = guard.pop_next();
            (next, guard.state())
        };
        self.emit(UiEvent::StackUpdated(new_state));

        let Some(entry) = popped else {
            return Ok(None);
        };

        if let Some(full_clip) = self.state.db.get_clip_arc_by_id(&entry.clip_id) {
            self.write_clip_to_system_clipboard(&full_clip, false, None)?;
        } else {
            self.with_self_clipboard_write(|| write_text_to_clipboard(&entry.content, None))?;
        }

        if called_from_global_hotkey {
            let current_fg = get_foreground_hwnd();
            let main_hwnd = main_window_hwnd();
            let target = if current_fg != 0 && current_fg != main_hwnd {
                current_fg
            } else {
                self.state.last_target_hwnd.load(Ordering::SeqCst)
            };
            hide_window_win32(main_hwnd);
            self.emit(UiEvent::HideOverlay);
            thread::spawn(move || {
                restore_focus_and_send_paste(target);
            });
        } else {
            let auto_paste = self.state.auto_paste_on_select.load(Ordering::Relaxed);
            self.hide_window_and_trigger_paste(auto_paste);
        }

        Ok(Some(entry.preview))
    }

    pub fn merge_and_paste_stack(
        &self,
        separator_mode: &str,
        clear_after: bool,
    ) -> Result<String, String> {
        let (merged_opt, new_state) = {
            let mut guard = self
                .state
                .stack
                .lock()
                .map_err(|_| "Stack lock poisoned")?;
            let m = guard.merge_all(separator_mode, clear_after);
            (m, guard.state())
        };
        let merged = merged_opt.ok_or_else(|| "粘贴栈当前为空".to_string())?;
        self.emit(UiEvent::StackUpdated(new_state));

        self.with_self_clipboard_write(|| write_text_to_clipboard(&merged, None))?;
        let auto_paste = self.state.auto_paste_on_select.load(Ordering::Relaxed);
        self.hide_window_and_trigger_paste(auto_paste);
        Ok(merged)
    }

    // ---------------- Snippets ----------------

    pub fn paste_snippet(&self, id: &str) -> Result<String, String> {
        let snip = self
            .state
            .db
            .increment_snippet_use(id)?
            .ok_or_else(|| "未找到该常用片段".to_string())?;

        let current_clip_text = if snip.content.contains("{{clipboard}}") {
            arboard::Clipboard::new()
                .ok()
                .and_then(|mut c| c.get_text().ok())
                .unwrap_or_default()
        } else {
            String::new()
        };
        let rendered = render_snippet_template(&snip.content, &current_clip_text);
        self.with_self_clipboard_write(|| write_text_to_clipboard(&rendered, None))?;
        let auto_paste = self.state.auto_paste_on_select.load(Ordering::Relaxed);
        self.hide_window_and_trigger_paste(auto_paste);
        self.emit(UiEvent::SnippetsUpdated);
        Ok(rendered)
    }

    // ---------------- Settings & E2EE Sync ----------------

    pub fn update_app_settings(&self, mut settings: AppSettings) -> Result<AppSettings, String> {
        let prev = self.state.db.get_settings();
        settings.hold_ctrl_v_ms = keyboard_hook::clamp_hold_ms(settings.hold_ctrl_v_ms);

        let hotkeys_changed = prev.shortcut_toggle != settings.shortcut_toggle
            || prev.shortcut_stack_paste != settings.shortcut_stack_paste;
        let retention_changed = prev.max_history_items != settings.max_history_items
            || prev.retention_days != settings.retention_days;

        // Instant zero-blocking in-memory update (< 2 us on UI thread!)
        self.state
            .monitoring_enabled
            .store(settings.monitoring_enabled, Ordering::SeqCst);
        self.state
            .honor_privacy_flags
            .store(settings.honor_windows_privacy_flags, Ordering::SeqCst);
        self.state
            .auto_paste_on_select
            .store(settings.auto_paste_on_select, Ordering::SeqCst);
        self.state.db.update_settings_memory_only(&settings);
        keyboard_hook::update_hook_config(&settings);

        // Persist SQLite + optional retention asynchronously when UI runtime is active
        let sent_async = self
            .settings_tx
            .lock()
            .ok()
            .and_then(|g| {
                g.as_ref()
                    .and_then(|tx| tx.send((settings.clone(), retention_changed)).ok())
            })
            .is_some();
        if !sent_async {
            let _ = self
                .state
                .db
                .persist_settings_and_retention(&settings, retention_changed)?;
        }

        if hotkeys_changed {
            self.emit(UiEvent::RebindHotkeys(settings.clone()));
        }
        self.emit(UiEvent::SettingsUpdated(settings.clone()));
        Ok(settings)
    }

    /// Runs Argon2id + AES-256-GCM E2EE sync on a worker thread so the native UI stays 100% responsive.
    pub fn spawn_e2ee_sync(&self, folder_path: String, passphrase: String) {
        let rt = self.clone();
        thread::spawn(move || {
            let res = sync_pinned_and_snippets(&rt.state.db, &folder_path, &passphrase);
            if res.is_ok() {
                let updated_settings = rt.state.db.get_settings();
                rt.emit(UiEvent::SettingsUpdated(updated_settings));
                rt.emit(UiEvent::SnippetsUpdated);
                rt.emit(UiEvent::ClipsUpdated);
            }
            rt.emit(UiEvent::SyncFinished(res));
        });
    }

    // ---------------- Background Clipboard & Foreground Monitor ----------------

    fn process_clipboard_update(&self, last_seq: &mut u32) {
        if self.state.writing_self_clipboard.load(Ordering::SeqCst) {
            return;
        }

        let cur_seq = get_clipboard_sequence();
        if cur_seq == *last_seq {
            return;
        }
        *last_seq = cur_seq;

        if cur_seq != 0 && cur_seq == self.state.ignore_clipboard_seq.load(Ordering::SeqCst) {
            self.state.ignore_clipboard_seq.store(0, Ordering::SeqCst);
            return;
        }

        if !self.state.monitoring_enabled.load(Ordering::SeqCst) {
            return;
        }

        let honor_privacy = self.state.honor_privacy_flags.load(Ordering::SeqCst);
        let Some(raw_capture) = capture_current_clipboard_with_retry(honor_privacy) else {
            return;
        };

        if let Ok(Some(saved_clip)) = self.state.db.ingest_capture(raw_capture) {
            let maybe_stack = self.state.stack.lock().ok().and_then(|mut g| {
                if g.is_collect_mode() {
                    Some(g.push_clip(&saved_clip))
                } else {
                    None
                }
            });
            if let Some(st) = maybe_stack {
                self.emit(UiEvent::StackUpdated(st));
            }
            self.emit(UiEvent::ClipsUpdated);
        }
    }

    fn track_foreground_and_blur(&self) {
        let fg = get_foreground_hwnd();
        let main_hwnd = main_window_hwnd();
        if fg != 0 && fg == main_hwnd {
            OVERLAY_HAD_FOREGROUND.store(true, Ordering::Relaxed);
        } else if fg != 0 && fg != main_hwnd {
            self.state.last_target_hwnd.store(fg, Ordering::SeqCst);
            if OVERLAY_HAD_FOREGROUND.load(Ordering::Relaxed)
                && !PREVENT_BLUR_AUTO_HIDE.load(Ordering::Relaxed)
                && !self.state.writing_self_clipboard.load(Ordering::Relaxed)
            {
                self.hide_main_window();
            }
        }
    }

    pub fn spawn_clipboard_monitor(&self, capture_on_startup: bool) {
        let rt = self.clone();
        thread::spawn(move || {
            let mut last_seq = get_clipboard_sequence();

            if capture_on_startup && rt.state.monitoring_enabled.load(Ordering::SeqCst) {
                let honor_privacy = rt.state.honor_privacy_flags.load(Ordering::SeqCst);
                if let Some(raw_capture) = capture_current_clipboard_with_retry(honor_privacy) {
                    if let Ok(Some(_)) = rt.state.db.ingest_capture(raw_capture) {
                        rt.emit(UiEvent::ClipsUpdated);
                    }
                }
            }

            #[cfg(windows)]
            {
                use crate::platform_win::WM_CLIPON_WAKE_INSTANCE;
                use std::mem::zeroed;
                use std::ptr::null_mut;
                use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
                use windows_sys::Win32::System::DataExchange::{
                    AddClipboardFormatListener, RemoveClipboardFormatListener,
                };
                use windows_sys::Win32::UI::WindowsAndMessaging::{
                    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
                    KillTimer, PostMessageW, RegisterClassW, SetTimer, TranslateMessage,
                    HWND_MESSAGE, MSG, WM_APP, WM_CLIPBOARDUPDATE, WM_TIMER, WNDCLASSW,
                };

                const WM_CLIPON_UPDATE: u32 = WM_APP + 1;

                unsafe extern "system" fn clip_wnd_proc(
                    hwnd: HWND,
                    msg: u32,
                    wparam: WPARAM,
                    lparam: LPARAM,
                ) -> LRESULT {
                    if msg == WM_CLIPBOARDUPDATE {
                        PostMessageW(hwnd, WM_CLIPON_UPDATE, 0, 0);
                        return 0;
                    }
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                }

                let class_name: Vec<u16> = format!("{CLIPON_MONITOR_WND_CLASS}\0")
                    .encode_utf16()
                    .collect();
                unsafe {
                    let mut wc: WNDCLASSW = zeroed();
                    wc.lpfnWndProc = Some(clip_wnd_proc);
                    wc.lpszClassName = class_name.as_ptr();
                    let _ = RegisterClassW(&wc);

                    let hwnd = CreateWindowExW(
                        0,
                        class_name.as_ptr(),
                        class_name.as_ptr(),
                        0,
                        0,
                        0,
                        0,
                        0,
                        HWND_MESSAGE,
                        null_mut(),
                        null_mut(),
                        null_mut(),
                    );
                    if !hwnd.is_null() {
                        let listening = AddClipboardFormatListener(hwnd) != 0;
                        let timer_id = SetTimer(hwnd, 1, 120, None);
                        let mut msg: MSG = zeroed();
                        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                            match msg.message {
                                WM_CLIPON_UPDATE => {
                                    rt.process_clipboard_update(&mut last_seq);
                                }
                                WM_CLIPON_WAKE_INSTANCE => {
                                    rt.show_overlay_window();
                                }
                                WM_TIMER => {
                                    rt.track_foreground_and_blur();
                                    rt.process_clipboard_update(&mut last_seq);
                                }
                                _ => {
                                    TranslateMessage(&msg);
                                    DispatchMessageW(&msg);
                                }
                            }
                        }
                        if timer_id != 0 {
                            KillTimer(hwnd, timer_id);
                        }
                        if listening {
                            RemoveClipboardFormatListener(hwnd);
                        }
                        DestroyWindow(hwnd);
                        return;
                    }
                }
            }

            loop {
                thread::sleep(Duration::from_millis(100));
                rt.track_foreground_and_blur();
                rt.process_clipboard_update(&mut last_seq);
            }
        });
    }
}

/// Parses human-readable shortcut strings like `"Alt+Shift+V"`, `"Ctrl+Shift+B"`, `"Win+V"` into `HotKey`.
pub fn parse_hotkey_string(raw: &str) -> Option<HotKey> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut mods = Modifiers::empty();
    let mut key_code: Option<Code> = None;

    for part in trimmed.split('+').map(str::trim).filter(|s| !s.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "commandorcontrol" | "cmdorctrl" => mods |= Modifiers::CONTROL,
            "alt" | "option" => mods |= Modifiers::ALT,
            "shift" => mods |= Modifiers::SHIFT,
            "win" | "super" | "meta" | "cmd" | "command" => mods |= Modifiers::META,
            other => {
                key_code = parse_key_code(other);
            }
        }
    }

    let code = key_code?;
    let opt_mods = if mods.is_empty() { None } else { Some(mods) };
    Some(HotKey::new(opt_mods, code))
}

fn parse_key_code(k: &str) -> Option<Code> {
    Some(match k {
        "a" | "keya" => Code::KeyA,
        "b" | "keyb" => Code::KeyB,
        "c" | "keyc" => Code::KeyC,
        "d" | "keyd" => Code::KeyD,
        "e" | "keye" => Code::KeyE,
        "f" | "keyf" => Code::KeyF,
        "g" | "keyg" => Code::KeyG,
        "h" | "keyh" => Code::KeyH,
        "i" | "keyi" => Code::KeyI,
        "j" | "keyj" => Code::KeyJ,
        "k" | "keyk" => Code::KeyK,
        "l" | "keyl" => Code::KeyL,
        "m" | "keym" => Code::KeyM,
        "n" | "keyn" => Code::KeyN,
        "o" | "keyo" => Code::KeyO,
        "p" | "keyp" => Code::KeyP,
        "q" | "keyq" => Code::KeyQ,
        "r" | "keyr" => Code::KeyR,
        "s" | "keys" => Code::KeyS,
        "t" | "keyt" => Code::KeyT,
        "u" | "keyu" => Code::KeyU,
        "v" | "keyv" => Code::KeyV,
        "w" | "keyw" => Code::KeyW,
        "x" | "keyx" => Code::KeyX,
        "y" | "keyy" => Code::KeyY,
        "z" | "keyz" => Code::KeyZ,
        "0" | "digit0" => Code::Digit0,
        "1" | "digit1" => Code::Digit1,
        "2" | "digit2" => Code::Digit2,
        "3" | "digit3" => Code::Digit3,
        "4" | "digit4" => Code::Digit4,
        "5" | "digit5" => Code::Digit5,
        "6" | "digit6" => Code::Digit6,
        "7" | "digit7" => Code::Digit7,
        "8" | "digit8" => Code::Digit8,
        "9" | "digit9" => Code::Digit9,
        "f1" => Code::F1,
        "f2" => Code::F2,
        "f3" => Code::F3,
        "f4" => Code::F4,
        "f5" => Code::F5,
        "f6" => Code::F6,
        "f7" => Code::F7,
        "f8" => Code::F8,
        "f9" => Code::F9,
        "f10" => Code::F10,
        "f11" => Code::F11,
        "f12" => Code::F12,
        "space" => Code::Space,
        "tab" => Code::Tab,
        "backquote" | "`" => Code::Backquote,
        "insert" => Code::Insert,
        "home" => Code::Home,
        "end" => Code::End,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_hotkey_supports_standard_combos() {
        let hk1 = parse_hotkey_string("Alt+Shift+V").unwrap();
        let hk2 = parse_hotkey_string("Ctrl+Shift+B").unwrap();
        let hk3 = parse_hotkey_string("Win+F9").unwrap();
        assert_ne!(hk1.id(), hk2.id());
        assert_ne!(hk2.id(), hk3.id());
        assert!(parse_hotkey_string("").is_none());
        assert!(parse_hotkey_string("Alt+InvalidKey999").is_none());
    }
}
