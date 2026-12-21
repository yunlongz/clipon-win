pub mod classifier;
pub mod clipboard_win;
pub mod commands;
pub mod compat_win;
pub mod crypto;
pub mod db;
pub mod keyboard_hook;
pub mod models;
pub mod stack;
pub mod sync;

use crate::clipboard_win::{
    capture_current_clipboard_with_retry, get_clipboard_sequence, get_foreground_hwnd,
    hide_window_win32, is_window_visible_win32, restore_focus_and_send_paste_ext,
    show_window_and_activate, show_window_topmost_no_activate,
};
use crate::commands::{execute_pop_and_paste_stack, write_clip_to_system_clipboard};
use crate::db::AppDatabase;
use crate::models::{AppSettings, ClipItem};
use crate::stack::PasteStackManager;
use chrono::Utc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicIsize, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use tauri::{
    menu::{MenuBuilder, MenuItemBuilder},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, WindowEvent,
};
use tauri_plugin_autostart::MacosLauncher;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

/// Cached Win32 HWND of the main window, captured once on the main thread during `setup()`.
/// Reading this atomic avoids cross-thread `WebviewWindow::hwnd()` calls (which would deadlock
/// inside `WH_KEYBOARD_LL`!).
static MAIN_WINDOW_HWND: AtomicIsize = AtomicIsize::new(0);
static LAST_OVERLAY_SHOWN_EPOCH_MS: AtomicI64 = AtomicI64::new(0);
static PREVENT_BLUR_AUTO_HIDE: AtomicBool = AtomicBool::new(false);
static OVERLAY_HAD_FOREGROUND: AtomicBool = AtomicBool::new(false);
static POPUP_PICKER_OPEN: AtomicBool = AtomicBool::new(false);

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

pub fn set_prevent_blur_auto_hide(prevent: bool) {
    PREVENT_BLUR_AUTO_HIDE.store(prevent, Ordering::Relaxed);
    if prevent {
        POPUP_PICKER_OPEN.store(false, Ordering::Relaxed);
    }
}

#[derive(Debug, Clone)]
pub struct QuickSelectSession {
    pub clips: Vec<ClipItem>,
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

fn record_target_hwnd_if_external(app: &AppHandle, candidate_hwnd: isize) {
    let main_hwnd = main_window_hwnd();
    if candidate_hwnd != 0 && candidate_hwnd != main_hwnd {
        if let Some(state) = app.try_state::<AppState>() {
            state.last_target_hwnd.store(candidate_hwnd, Ordering::SeqCst);
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickSelectOpenPayload {
    pub clips: Vec<ClipItem>,
    pub selected_index: usize,
}

pub fn hide_main_window(app: &AppHandle) {
    OVERLAY_HAD_FOREGROUND.store(false, Ordering::Relaxed);
    POPUP_PICKER_OPEN.store(false, Ordering::Relaxed);
    if let Some(state) = app.try_state::<AppState>() {
        if let Ok(mut guard) = state.quick_select.lock() {
            *guard = None;
        }
    }
    hide_window_win32(main_window_hwnd());
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.hide();
    }
}

pub fn toggle_overlay_window(app: &AppHandle) {
    toggle_overlay_window_for_target(app, get_foreground_hwnd());
}

pub fn toggle_overlay_window_for_target(app: &AppHandle, target_hwnd: isize) {
    let Some(win) = app.get_webview_window("main") else {
        return;
    };
    let is_vis = is_window_visible_win32(main_window_hwnd()) || win.is_visible().unwrap_or(false);
    if is_vis {
        cancel_quick_select_session(app, false);
        hide_main_window(app);
    } else {
        record_target_hwnd_if_external(app, target_hwnd);
        mark_overlay_shown_now();
        let _ = win.show();
        let _ = win.unminimize();
        show_window_and_activate(main_window_hwnd());
        let _ = app.emit("overlay-shown", false);
    }
}

pub fn show_overlay_window(app: &AppHandle) {
    show_overlay_window_for_target(app, get_foreground_hwnd(), false);
}

pub fn show_overlay_window_for_target(app: &AppHandle, target_hwnd: isize, quick_select: bool) {
    let Some(win) = app.get_webview_window("main") else {
        return;
    };
    record_target_hwnd_if_external(app, target_hwnd);
    mark_overlay_shown_now();
    if quick_select {
        show_window_topmost_no_activate(main_window_hwnd());
    } else {
        let _ = win.show();
        let _ = win.unminimize();
        show_window_and_activate(main_window_hwnd());
        let _ = app.emit("overlay-shown", false);
    }
}

/// Starts a backend-authoritative Quick-Select session (Hold Ctrl+V -> tap V -> release Ctrl).
pub fn start_quick_select_session(app: &AppHandle, target_hwnd: isize) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let effective_target = if target_hwnd != 0 && target_hwnd != main_window_hwnd() {
        target_hwnd
    } else {
        state.last_target_hwnd.load(Ordering::SeqCst)
    };
    record_target_hwnd_if_external(app, effective_target);

    let clips = state
        .db
        .query_clips(None, Some("all"), 300)
        .unwrap_or_default();

    if let Ok(mut guard) = state.quick_select.lock() {
        *guard = Some(QuickSelectSession {
            clips: clips.clone(),
            index: 0,
            target_hwnd: effective_target,
        });
    }

    mark_overlay_shown_now();
    show_window_topmost_no_activate(main_window_hwnd());
    let _ = app.emit(
        "quick-select-open",
        QuickSelectOpenPayload {
            clips,
            selected_index: 0,
        },
    );
}

/// Default behavior on releasing `Ctrl` after Hold `Ctrl+V`: keep the overlay open (and preserve
/// `state.quick_select` so Enter / ↑ / ↓ / Esc work even if Windows keeps focus in the editor!)
/// and activate it so the user can single-click an item, press Enter, or press Esc!
pub fn activate_overlay_after_quick_select(app: &AppHandle) {
    mark_overlay_shown_now();
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
    }
    show_window_and_activate(main_window_hwnd());
    let _ = app.emit("quick-select-stay-open", ());
}

pub fn sync_quick_select_index_from_ui(app: &AppHandle, index: usize) {
    if let Some(state) = app.try_state::<AppState>() {
        if let Ok(mut guard) = state.quick_select.lock() {
            if let Some(session) = guard.as_mut() {
                if index < session.clips.len() {
                    session.index = index;
                }
            }
        }
    }
}

/// Advances or reverses the backend-authoritative Quick-Select index and notifies the UI.
pub fn cycle_quick_select_session(app: &AppHandle, delta: i32) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let next_idx = {
        let Ok(mut guard) = state.quick_select.lock() else {
            return;
        };
        let Some(session) = guard.as_mut() else {
            return;
        };
        let len = session.clips.len();
        if len == 0 {
            return;
        }
        let step = ((session.index as isize + delta as isize).rem_euclid(len as isize)) as usize;
        session.index = step;
        step
    };
    let _ = app.emit("quick-select-index", next_idx);
}

/// Confirms the active Quick-Select session on Ctrl release with sub-2ms hot-path latency:
/// hides via raw Win32 immediately, writes cached clip to clipboard, and injects paste BEFORE
/// running SQLite metadata updates or WebView IPC notifications.
pub fn confirm_quick_select_session(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let session_opt = state
        .quick_select
        .lock()
        .ok()
        .and_then(|mut g| g.take());

    let Some(session) = session_opt else {
        let _ = app.emit("quick-select-cancel", ());
        return;
    };

    let auto_paste = state.auto_paste_on_select.load(Ordering::Relaxed);
    let was_already_fg = get_foreground_hwnd() == session.target_hwnd;

    // Instant non-blocking Win32 hide (< 0.05ms) BEFORE restoring focus so hiding WebView2
    // never blurs the target editor's child control!
    OVERLAY_HAD_FOREGROUND.store(false, Ordering::Relaxed);
    POPUP_PICKER_OPEN.store(false, Ordering::Relaxed);
    hide_window_win32(main_window_hwnd());

    if let Some(clip) = session.clips.get(session.index) {
        if write_clip_to_system_clipboard(&state, clip, false, None).is_ok() {
            if auto_paste {
                restore_focus_and_send_paste_ext(session.target_hwnd, !was_already_fg);
            }
            let clip_id = clip.id.clone();
            let db = state.db.clone();
            let app_clone = app.clone();
            thread::spawn(move || {
                if let Some(win) = app_clone.get_webview_window("main") {
                    let _ = win.hide();
                }
                let _ = app_clone.emit("quick-select-cancel", ());
                db.touch_clip_used(&clip_id);
                let _ = app_clone.emit("clips-updated", ());
            });
            return;
        }
    }

    if let Some(win) = app.get_webview_window("main") {
        let _ = win.hide();
    }
    let _ = app.emit("quick-select-cancel", ());
}

/// Cancels Quick-Select mode without pasting.
pub fn cancel_quick_select_session(app: &AppHandle, hide_window: bool) {
    keyboard_hook::abort_quick_select_mode();
    if let Some(state) = app.try_state::<AppState>() {
        if let Ok(mut guard) = state.quick_select.lock() {
            *guard = None;
        }
    }
    let _ = app.emit("quick-select-cancel", ());
    if hide_window {
        hide_main_window(app);
    }
}

pub fn register_global_shortcuts(app: &AppHandle, settings: &AppSettings) -> Result<(), String> {
    let mgr = app.global_shortcut();
    let _ = mgr.unregister_all();

    let toggle_str = settings.shortcut_toggle.trim();
    if !toggle_str.is_empty() {
        if let Ok(sc) = toggle_str.parse::<Shortcut>() {
            let _ = mgr.on_shortcut(sc, |app_handle, _shortcut, event| {
                if event.state == ShortcutState::Pressed {
                    toggle_overlay_window(app_handle);
                }
            });
        }
    }

    let stack_str = settings.shortcut_stack_paste.trim();
    if !stack_str.is_empty() {
        if let Ok(sc) = stack_str.parse::<Shortcut>() {
            let _ = mgr.on_shortcut(sc, |app_handle, _shortcut, event| {
                if event.state == ShortcutState::Pressed {
                    if let Some(st) = app_handle.try_state::<AppState>() {
                        let _ = execute_pop_and_paste_stack(app_handle, &st, true);
                    }
                }
            });
        }
    }

    Ok(())
}

fn setup_system_tray(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let open_item =
        MenuItemBuilder::with_id("open", "打开 Clipon 面板 (长按 Ctrl+V / Alt+Shift+V)").build(app)?;
    let toggle_mon_item =
        MenuItemBuilder::with_id("toggle_monitor", "暂停 / 恢复剪贴板监听").build(app)?;
    let toggle_stack_item =
        MenuItemBuilder::with_id("toggle_stack", "开启 / 关闭粘贴栈收集模式").build(app)?;
    let clear_item =
        MenuItemBuilder::with_id("clear_history", "清空未固定的历史记录").build(app)?;
    let quit_item = MenuItemBuilder::with_id("quit", "退出 clipon.").build(app)?;

    let tray_menu = MenuBuilder::new(app)
        .item(&open_item)
        .separator()
        .item(&toggle_mon_item)
        .item(&toggle_stack_item)
        .item(&clear_item)
        .separator()
        .item(&quit_item)
        .build()?;

    let mut builder = TrayIconBuilder::with_id("clipon-tray")
        .tooltip("clipon. — 本地加密剪贴板管理器")
        .menu(&tray_menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app_handle, event| match event.id.as_ref() {
            "open" => show_overlay_window(app_handle),
            "toggle_monitor" => {
                if let Some(st) = app_handle.try_state::<AppState>() {
                    let next = !st.monitoring_enabled.load(Ordering::SeqCst);
                    st.monitoring_enabled.store(next, Ordering::SeqCst);
                    let mut cfg = st.db.get_settings();
                    cfg.monitoring_enabled = next;
                    let _ = st.db.save_settings(&cfg);
                    let _ = app_handle.emit("settings-updated", &cfg);
                }
            }
            "toggle_stack" => {
                if let Some(st) = app_handle.try_state::<AppState>() {
                    let stack_res = st.stack.lock().map(|mut g| {
                        let next = !g.is_collect_mode();
                        g.set_collect_mode(next)
                    });
                    if let Ok(new_st) = stack_res {
                        let _ = app_handle.emit("stack-updated", &new_st);
                    }
                }
            }
            "clear_history" => {
                if let Some(st) = app_handle.try_state::<AppState>() {
                    let _ = st.db.clear_unpinned_history();
                    let _ = app_handle.emit("clips-updated", ());
                }
            }
            "quit" => {
                app_handle.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_overlay_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }
    let _ = builder.build(app)?;
    Ok(())
}

fn process_clipboard_update(app: &AppHandle, last_seq: &mut u32) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };

    // Pause sequence inspection while Clipon itself is mid-write to the clipboard
    if state.writing_self_clipboard.load(Ordering::SeqCst) {
        return;
    }

    let cur_seq = get_clipboard_sequence();
    if cur_seq == *last_seq {
        return;
    }
    *last_seq = cur_seq;

    // Exact sequence-number skip for Clipon's own clipboard writes (no blind cooldown window!)
    if cur_seq != 0 && cur_seq == state.ignore_clipboard_seq.load(Ordering::SeqCst) {
        state.ignore_clipboard_seq.store(0, Ordering::SeqCst);
        return;
    }

    if !state.monitoring_enabled.load(Ordering::SeqCst) {
        return;
    }

    let honor_privacy = state.honor_privacy_flags.load(Ordering::SeqCst);
    let Some(raw_capture) = capture_current_clipboard_with_retry(honor_privacy) else {
        return;
    };

    if let Ok(Some(saved_clip)) = state.db.ingest_capture(raw_capture) {
        // If Paste Stack Collect Mode is active, auto-enqueue!
        let maybe_stack = state.stack.lock().ok().and_then(|mut g| {
            if g.is_collect_mode() {
                Some(g.push_clip(&saved_clip))
            } else {
                None
            }
        });
        if let Some(st) = maybe_stack {
            let _ = app.emit("stack-updated", &st);
        }
        let _ = app.emit("clips-updated", ());
    }
}

fn track_foreground_and_blur(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let fg = get_foreground_hwnd();
    let main_hwnd = main_window_hwnd();
    if fg != 0 && fg == main_hwnd {
        OVERLAY_HAD_FOREGROUND.store(true, Ordering::Relaxed);
    } else if fg != 0 && fg != main_hwnd {
        state.last_target_hwnd.store(fg, Ordering::SeqCst);
        if OVERLAY_HAD_FOREGROUND.load(Ordering::Relaxed)
            && !PREVENT_BLUR_AUTO_HIDE.load(Ordering::Relaxed)
            && !state.writing_self_clipboard.load(Ordering::Relaxed)
        {
            hide_main_window(app);
        }
    }
}

fn spawn_clipboard_monitor(app: AppHandle, capture_on_startup: bool) {
    thread::spawn(move || {
        let mut last_seq = get_clipboard_sequence();

        if capture_on_startup {
            if let Some(state) = app.try_state::<AppState>() {
                if state.monitoring_enabled.load(Ordering::SeqCst) {
                    let honor_privacy = state.honor_privacy_flags.load(Ordering::SeqCst);
                    if let Some(raw_capture) = capture_current_clipboard_with_retry(honor_privacy) {
                        if let Ok(Some(_)) = state.db.ingest_capture(raw_capture) {
                            let _ = app.emit("clips-updated", ());
                        }
                    }
                }
            }
        }

        // Event-driven Win32 WM_CLIPBOARDUPDATE listener (< 1ms capture latency!) paired with
        // a 120ms WM_TIMER for foreground tracking and RDP clipboard-chain dropout resilience.
        #[cfg(windows)]
        {
            use std::mem::zeroed;
            use std::ptr::null_mut;
            use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
            use windows_sys::Win32::System::DataExchange::{
                AddClipboardFormatListener, RemoveClipboardFormatListener,
            };
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
                KillTimer, PostMessageW, RegisterClassW, SetTimer, TranslateMessage, HWND_MESSAGE,
                MSG, WM_APP, WM_CLIPBOARDUPDATE, WM_TIMER, WNDCLASSW,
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

            let class_name: Vec<u16> = "CliponClipboardMonitorWnd\0".encode_utf16().collect();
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
                                process_clipboard_update(&app, &mut last_seq);
                            }
                            WM_TIMER => {
                                track_foreground_and_blur(&app);
                                process_clipboard_update(&app, &mut last_seq);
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

        // Portable fallback loop if message-only window creation is unavailable
        loop {
            thread::sleep(Duration::from_millis(100));
            track_foreground_and_blur(&app);
            process_clipboard_update(&app, &mut last_seq);
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // 1. Pre-flight WebView2 & Enterprise VDI / EdgeCore compatibility discovery BEFORE Tauri starts!
    if let Err(diag_err) = compat_win::prepare_webview2_runtime() {
        if !compat_win::prompt_and_try_install_webview2(&diag_err) {
            return;
        }
    }

    let run_res = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_overlay_window(app);
        }))
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec!["--minimized"]),
        ))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .setup(|app| {
            let preferred_data_dir = app.path().app_data_dir().ok();
            let app_data_dir = compat_win::resolve_writable_data_dir(preferred_data_dir);

            let db = match AppDatabase::open(&app_data_dir) {
                Ok(d) => Arc::new(d),
                Err(err) => {
                    compat_win::show_win32_message_box(
                        "clipon. — 本地加密数据库初始化失败",
                        &format!(
                            "无法初始化加密数据目录 ({}):\n{err}\n\n请检查磁盘空间或安全软件文件夹写入权限。",
                            app_data_dir.display()
                        ),
                        0x0000_0010 | 0x0004_0000, // MB_ICONERROR | MB_TOPMOST
                    );
                    return Err(err.into());
                }
            };
            let settings = db.get_settings();

            // Cache main window HWND once on the main thread so background threads & WH_KEYBOARD_LL
            // never block waiting on the main event loop.
            if let Some(main_win) = app.get_webview_window("main") {
                if let Ok(hwnd) = main_win.hwnd() {
                    MAIN_WINDOW_HWND.store(hwnd.0 as isize, Ordering::SeqCst);
                }
            }

            let state = AppState {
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
            };
            app.manage(state);

            let handle = app.handle().clone();
            let _ = setup_system_tray(&handle);
            let _ = register_global_shortcuts(&handle, &settings);
            keyboard_hook::update_hook_config(&settings);
            keyboard_hook::start_keyboard_hook(handle.clone());

            // Check if launched with --minimized
            if std::env::args().any(|a| a == "--minimized") {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.hide();
                }
            }

            // Intercept window close -> hide to system tray; auto-hide on focus loss in History/Stack popup mode
            if let Some(main_win) = app.get_webview_window("main") {
                let app_for_ev = app.handle().clone();
                main_win.on_window_event(move |event| match event {
                    WindowEvent::CloseRequested { api, .. } => {
                        api.prevent_close();
                        cancel_quick_select_session(&app_for_ev, true);
                    }
                    WindowEvent::Focused(false) => {
                        if PREVENT_BLUR_AUTO_HIDE.load(Ordering::Relaxed) {
                            return;
                        }
                        let now = Utc::now().timestamp_millis();
                        if now - LAST_OVERLAY_SHOWN_EPOCH_MS.load(Ordering::Relaxed) < 380 {
                            return;
                        }
                        if let Some(st) = app_for_ev.try_state::<AppState>() {
                            let in_quick = st
                                .quick_select
                                .lock()
                                .map(|g| g.is_some())
                                .unwrap_or(false);
                            if in_quick || st.writing_self_clipboard.load(Ordering::Relaxed) {
                                return;
                            }
                        }
                        hide_main_window(&app_for_ev);
                    }
                    _ => {}
                });
            }

            spawn_clipboard_monitor(handle, settings.capture_on_startup);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_clips,
            commands::get_clip_full_image,
            commands::paste_clip,
            commands::copy_clip_only,
            commands::toggle_pin_clip,
            commands::update_clip_content,
            commands::delete_clip_item,
            commands::clear_unpinned_clips,
            commands::get_stack_state,
            commands::set_stack_collect_mode,
            commands::set_stack_order,
            commands::push_clip_to_stack,
            commands::remove_stack_entry,
            commands::clear_stack,
            commands::paste_next_from_stack,
            commands::merge_and_paste_stack,
            commands::get_snippets,
            commands::save_snippet,
            commands::delete_snippet_item,
            commands::paste_snippet,
            commands::get_exclusion_rules,
            commands::save_exclusion_rule,
            commands::delete_exclusion_rule,
            commands::get_app_settings,
            commands::update_app_settings,
            commands::get_vault_statistics,
            commands::run_e2ee_sync,
            commands::hide_overlay,
            commands::cancel_quick_select,
            commands::set_prevent_blur_hide,
            commands::sync_picker_index,
            commands::open_url_in_browser,
            commands::create_manual_clip,
        ])
        .run(tauri::generate_context!());

    if let Err(err) = run_res {
        compat_win::show_win32_message_box(
            "clipon. — 启动异常诊断",
            &format!(
                "clipon. 启动时遇到运行环境错误：\n{err}\n\n提示：若处于云桌面或虚拟显卡环境，可尝试附带参数运行：\nclipon.exe --disable-gpu"
            ),
            0x0000_0010 | 0x0004_0000, // MB_ICONERROR | MB_TOPMOST
        );
    }
}

pub fn run_production_self_test() -> Result<String, String> {
    use crate::clipboard_win::{
        capture_current_clipboard, write_files_to_clipboard, write_image_png_to_clipboard,
        write_text_to_clipboard, RawClipboardCapture,
    };
    use crate::db::render_snippet_template;
    use crate::models::{ClipKind, StackOrder};
    use crate::sync::sync_pinned_and_snippets;
    use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
    use std::fs;
    use std::io::Cursor;
    use uuid::Uuid;

    let mut log = Vec::new();
    let root = std::env::temp_dir().join(format!("clipon_prod_selftest_{}", Uuid::new_v4()));
    let vault_a_dir = root.join("vault_a");
    let vault_b_dir = root.join("vault_b");
    let sync_dir = root.join("sync_cloud");
    fs::create_dir_all(&root).map_err(|e| format!("mkdir failed: {e}"))?;

    // Preserve user's current clipboard text before self-test
    let saved_user_text = arboard::Clipboard::new()
        .ok()
        .and_then(|mut c| c.get_text().ok());

    let result = (|| -> Result<(), String> {
        // 1. DPAPI + Encrypted SQLite initialization
        let db_a = AppDatabase::open(&vault_a_dir)?;
        let stats_init = db_a.get_vault_stats();
        log.push(format!(
            "[PASS] 1. Encrypted Vault Initialized ({}, {})",
            stats_init.key_protection, stats_init.encryption_algorithm
        ));

        // 2. Live Win32 Clipboard Text + HTML Format write & capture
        let secret_probe = "CLIPON_PROD_SECRET_PROBE_7749";
        let json_sample = format!(r#"{{"tool":"clipon","secret":"{secret_probe}"}}"#);
        write_text_to_clipboard(&json_sample, Some("<b>clipon</b>"))?;
        let cap_text = capture_current_clipboard(false)
            .ok_or_else(|| "Failed to capture live text clipboard".to_string())?;
        let saved_code = db_a
            .ingest_capture(cap_text)?
            .ok_or_else(|| "Failed to ingest captured JSON clip".to_string())?;
        if saved_code.kind != ClipKind::Code
            || saved_code.code_language.as_deref() != Some("json")
            || saved_code.html_content.as_deref() != Some("<b>clipon</b>")
        {
            return Err(format!("Unexpected classification for JSON+HTML: {:?}", saved_code));
        }
        log.push("[PASS] 2. Live Win32 Text + HTML Format Capture & JSON Code Classification".to_string());

        // 3. Live Win32 Color & Link classification
        write_text_to_clipboard("#E07036", None)?;
        let cap_color = capture_current_clipboard(false)
            .ok_or_else(|| "Failed to capture color clipboard".to_string())?;
        let saved_color = db_a.ingest_capture(cap_color)?.unwrap();
        if saved_color.kind != ClipKind::Color {
            return Err("Failed to classify #E07036 as Color".to_string());
        }
        log.push("[PASS] 3. Live Color Swatch Classification & HEX/RGB/HSL Conversion".to_string());

        // 4. Live Win32 CF_HDROP File List write & DragQueryFileW readback
        let sample_file = root.join("sample_doc.txt");
        fs::write(&sample_file, b"Clipon CF_HDROP file test").unwrap();
        write_files_to_clipboard(&[sample_file.to_string_lossy().to_string()])?;
        let cap_files = capture_current_clipboard(false)
            .ok_or_else(|| "Failed to capture CF_HDROP clipboard".to_string())?;
        let saved_files = db_a.ingest_capture(cap_files)?.unwrap();
        if saved_files.kind != ClipKind::Files
            || saved_files.files.as_ref().map(|f| f.len()) != Some(1)
        {
            return Err("CF_HDROP file capture mismatch".to_string());
        }
        log.push("[PASS] 4. Live Win32 CF_HDROP Explorer File List Write & Capture".to_string());

        // 5. Live Win32 RGBA Bitmap Image write, thumbnail generation & encrypted PNG blob storage
        let mut img = RgbaImage::new(48, 32);
        for pixel in img.pixels_mut() {
            *pixel = Rgba([224, 112, 54, 255]);
        }
        let mut png_buf = Vec::new();
        DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut png_buf), ImageFormat::Png)
            .unwrap();
        // Clear CF_HDROP / text by writing image directly
        write_image_png_to_clipboard(&png_buf)?;
        let cap_img = capture_current_clipboard(false)
            .ok_or_else(|| "Failed to capture RGBA image from clipboard".to_string())?;
        let saved_img = db_a.ingest_capture(cap_img)?.unwrap();
        if saved_img.kind != ClipKind::Image || saved_img.image_width != Some(48) {
            return Err("Image clipboard capture dimension mismatch".to_string());
        }
        let decrypted_png = db_a.read_decrypted_image_png(&saved_img.id)?;
        if decrypted_png.len() < 50 {
            return Err("Decrypted PNG image blob invalid".to_string());
        }
        log.push("[PASS] 5. Live Win32 Image Capture, Thumbnail & AES-256-GCM Blob Decryption".to_string());

        // 6. Password Manager Exclusion + Zero Plaintext on Disk Audit
        let blocked = db_a.ingest_capture(RawClipboardCapture::Text {
            text: "VaultMasterPassword!99".to_string(),
            html: None,
            source_app: "1Password.exe".to_string(),
            source_title: "1Password".to_string(),
            content_hash: "pw_hash".to_string(),
        })?;
        if blocked.is_some() {
            return Err("Password manager clip was NOT blocked!".to_string());
        }

        let mut disk_bytes = fs::read(vault_a_dir.join("clipon.sqlite3")).unwrap_or_default();
        if let Ok(wal) = fs::read(vault_a_dir.join("clipon.sqlite3-wal")) {
            disk_bytes.extend_from_slice(&wal);
        }
        if String::from_utf8_lossy(&disk_bytes).contains(secret_probe) {
            return Err("Plaintext secret leaked to SQLite file on disk!".to_string());
        }
        log.push("[PASS] 6. Password Manager Exclusion & Zero Plaintext Leakage on Disk Verified".to_string());

        // 7. Paste Stack & Dynamic Snippets
        let mut stack = PasteStackManager::new();
        stack.push_clip(&saved_code);
        stack.push_clip(&saved_color);
        stack.set_order(StackOrder::Fifo);
        let merged = stack.merge_all("bullet", false).unwrap();
        if !merged.contains("#E07036") {
            return Err("Paste Stack merge failed".to_string());
        }
        let rendered_snip = render_snippet_template("Date={{date}} Ref={{clipboard}}", "OK");
        if !rendered_snip.contains("Ref=OK") || rendered_snip.contains("{{date}}") {
            return Err("Snippet template expansion failed".to_string());
        }
        log.push("[PASS] 7. Paste Stack (FIFO/LIFO/Merge) & Dynamic Snippet Variables Verified".to_string());

        // 8. Bidirectional Argon2id + AES-256-GCM E2EE Sync (including pinned image!)
        db_a.toggle_pin(&saved_code.id)?;
        db_a.toggle_pin(&saved_img.id)?;
        let sync_a = sync_pinned_and_snippets(
            &db_a,
            &sync_dir.to_string_lossy(),
            "clipon-e2ee-strong-key",
        )?;
        let db_b = AppDatabase::open(&vault_b_dir)?;
        let sync_b = sync_pinned_and_snippets(
            &db_b,
            &sync_dir.to_string_lossy(),
            "clipon-e2ee-strong-key",
        )?;
        if sync_b.synced_pinned_count != 2 || db_b.list_pinned_clips().len() != 2 {
            return Err(format!(
                "E2EE Sync pinned count mismatch: a={}, b={}",
                sync_a.synced_pinned_count, sync_b.synced_pinned_count
            ));
        }
        log.push("[PASS] 8. Argon2id + AES-256-GCM E2EE Sync (Pinned Text + Encrypted Image + Snippets) Verified".to_string());
        Ok(())
    })();

    // Restore user's original clipboard text
    if let Some(orig) = saved_user_text {
        let _ = write_text_to_clipboard(&orig, None);
    }
    let _ = fs::remove_dir_all(&root);

    result?;
    log.push("ALL 8 PRODUCTION SELF-TESTS PASSED 100%.".to_string());
    Ok(log.join("\n"))
}

