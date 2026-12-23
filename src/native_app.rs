use crate::clipboard_win::hide_window_win32;
use crate::keyboard_hook;
use crate::models::AppSettings;
use crate::platform_win::{
    acquire_single_instance_or_wake, apply_dwm_window_chrome, center_window_on_active_monitor,
    resolve_writable_data_dir, show_win32_message_box, SingleInstanceGuard,
};
use crate::runtime::{
    last_overlay_shown_epoch_ms, main_window_hwnd, parse_hotkey_string, prevent_blur_auto_hide,
    set_main_window_hwnd, AppRuntime, AppState, UiEvent,
};
use crate::sw_render::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use crate::ui::theme::install_native_fonts;
use crate::ui::CliponUiApp;
use chrono::Utc;
use global_hotkey::{hotkey::HotKey, GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{
    Icon as TrayIconImg, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton as WinitMouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Icon as WinitIcon, Window, WindowId, WindowLevel};

static ICON_32_PNG: &[u8] = include_bytes!("../assets/icons/32x32.png");

fn decode_embedded_icon_rgba() -> Option<(Vec<u8>, u32, u32)> {
    let img = image::load_from_memory(ICON_32_PNG).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some((img.into_raw(), w, h))
}

struct RegisteredHotkeys {
    manager: GlobalHotKeyManager,
    toggle_hk: Option<HotKey>,
    stack_hk: Option<HotKey>,
}

impl RegisteredHotkeys {
    fn new(settings: &AppSettings) -> Option<Self> {
        let manager = GlobalHotKeyManager::new().ok()?;
        let mut reg = Self {
            manager,
            toggle_hk: None,
            stack_hk: None,
        };
        reg.rebind(settings);
        Some(reg)
    }

    fn rebind(&mut self, settings: &AppSettings) {
        if let Some(old) = self.toggle_hk.take() {
            let _ = self.manager.unregister(old);
        }
        if let Some(old) = self.stack_hk.take() {
            let _ = self.manager.unregister(old);
        }
        if let Some(hk) = parse_hotkey_string(&settings.shortcut_toggle) {
            if self.manager.register(hk).is_ok() {
                self.toggle_hk = Some(hk);
            }
        }
        if let Some(hk) = parse_hotkey_string(&settings.shortcut_stack_paste) {
            if self.manager.register(hk).is_ok() {
                self.stack_hk = Some(hk);
            }
        }
    }
}

/// Modal-free Win32 window drag state (avoids `winit 0.30.13`'s dangling-pointer `drag_window()`
/// AND completely eliminates Win32's ~500ms synchronous `WM_NCLBUTTONDOWN`/`HTCAPTION` modal stall!).
#[derive(Debug, Clone, Copy)]
struct WindowDragState {
    start_cursor_x: i32,
    start_cursor_y: i32,
    start_win_x: i32,
    start_win_y: i32,
}

#[cfg(windows)]
fn begin_win32_drag(hwnd: isize) -> Option<WindowDragState> {
    use std::mem::zeroed;
    use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, SetCapture, VK_LBUTTON,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect};

    if hwnd == 0 {
        return None;
    }
    unsafe {
        if (GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8000) == 0 {
            return None;
        }
        let mut pt: POINT = zeroed();
        let mut wr: RECT = zeroed();
        if GetCursorPos(&mut pt) == 0 || GetWindowRect(hwnd as HWND, &mut wr) == 0 {
            return None;
        }
        SetCapture(hwnd as HWND);
        Some(WindowDragState {
            start_cursor_x: pt.x,
            start_cursor_y: pt.y,
            start_win_x: wr.left,
            start_win_y: wr.top,
        })
    }
}

#[cfg(not(windows))]
fn begin_win32_drag(_hwnd: isize) -> Option<WindowDragState> {
    None
}

#[cfg(windows)]
fn step_win32_drag(hwnd: isize, drag: WindowDragState) -> bool {
    use std::mem::zeroed;
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{HWND, POINT};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    };

    if hwnd == 0 {
        return false;
    }
    unsafe {
        if (GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8000) == 0 {
            return false;
        }
        let mut pt: POINT = zeroed();
        if GetCursorPos(&mut pt) != 0 {
            let nx = drag.start_win_x + (pt.x - drag.start_cursor_x);
            let ny = drag.start_win_y + (pt.y - drag.start_cursor_y);
            SetWindowPos(
                hwnd as HWND,
                null_mut(),
                nx,
                ny,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        true
    }
}

#[cfg(not(windows))]
fn step_win32_drag(_hwnd: isize, _drag: WindowDragState) -> bool {
    false
}

#[cfg(windows)]
fn end_win32_drag() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
    unsafe {
        ReleaseCapture();
    }
}

#[cfg(not(windows))]
fn end_win32_drag() {}

struct NativeRunner {
    _single_instance: SingleInstanceGuard,
    rt: AppRuntime,
    start_minimized: bool,
    repaint_queued: Arc<AtomicBool>,
    in_paint_frame: Arc<AtomicBool>,

    window: Option<Arc<Window>>,
    sb_ctx: Option<softbuffer::Context<Arc<Window>>>,
    sb_surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
    surface_size: (u32, u32),
    force_full_redraw: bool,

    egui_ctx: egui::Context,
    egui_state: Option<egui_winit::State>,
    sw_render: EguiSoftwareRender,
    ui_app: CliponUiApp,

    tray_icon: Option<TrayIcon>,
    hotkeys: Option<RegisteredHotkeys>,
    window_visible: bool,
    repaint_deadline: Option<Instant>,
    consecutive_zero_repaints: u32,
    background_started: bool,
    drag_state: Option<WindowDragState>,
}

impl NativeRunner {
    fn new(
        single_instance: SingleInstanceGuard,
        rt: AppRuntime,
        proxy: EventLoopProxy<UiEvent>,
        start_minimized: bool,
    ) -> Self {
        let egui_ctx = egui::Context::default();
        install_native_fonts(&egui_ctx);

        // Coalesced zero-storm repaint callback -> NEVER sends `UiEvent::ClipsUpdated`
        // and never queues redundant wakeups while already inside `paint_frame()`.
        let repaint_queued = Arc::new(AtomicBool::new(false));
        let in_paint_frame = Arc::new(AtomicBool::new(false));
        let repaint_flag = Arc::clone(&repaint_queued);
        let in_paint_flag = Arc::clone(&in_paint_frame);
        egui_ctx.set_request_repaint_callback(move |info| {
            if info.delay == Duration::ZERO
                && !in_paint_flag.load(Ordering::Acquire)
                && !repaint_flag.swap(true, Ordering::AcqRel)
            {
                let _ = proxy.send_event(UiEvent::RequestRepaint);
            }
        });

        let ui_app = CliponUiApp::new(rt.clone());
        Self {
            _single_instance: single_instance,
            rt,
            start_minimized,
            repaint_queued,
            in_paint_frame,
            window: None,
            sb_ctx: None,
            sb_surface: None,
            surface_size: (0, 0),
            force_full_redraw: true,
            egui_ctx,
            egui_state: None,
            sw_render: EguiSoftwareRender::new(ColorFieldOrder::Bgra),
            ui_app,
            tray_icon: None,
            hotkeys: None,
            window_visible: !start_minimized,
            repaint_deadline: None,
            consecutive_zero_repaints: 0,
            background_started: false,
            drag_state: None,
        }
    }

    fn setup_tray(&mut self) {
        if self.tray_icon.is_some() {
            return;
        }
        let open_item = MenuItem::with_id(
            "open",
            "打开 Clipon 面板 (长按 Ctrl+V / Alt+Shift+V)",
            true,
            None,
        );
        let toggle_mon_item =
            MenuItem::with_id("toggle_monitor", "暂停 / 恢复剪贴板监听", true, None);
        let toggle_stack_item =
            MenuItem::with_id("toggle_stack", "开启 / 关闭粘贴栈收集模式", true, None);
        let clear_item = MenuItem::with_id("clear_history", "清空未固定的历史记录", true, None);
        let quit_item = MenuItem::with_id("quit", "退出 clipon.", true, None);

        let menu = Menu::new();
        let _ = menu.append(&open_item);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&toggle_mon_item);
        let _ = menu.append(&toggle_stack_item);
        let _ = menu.append(&clear_item);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&quit_item);

        let mut builder = TrayIconBuilder::new()
            .with_tooltip("clipon. — 纯原生本地加密剪贴板管理器")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false);

        if let Some((rgba, w, h)) = decode_embedded_icon_rgba() {
            if let Ok(icon) = TrayIconImg::from_rgba(rgba, w, h) {
                builder = builder.with_icon(icon);
            }
        }

        if let Ok(tray) = builder.build() {
            self.tray_icon = Some(tray);
        }
    }

    fn request_redraw(&self) {
        if let Some(win) = &self.window {
            win.request_redraw();
        }
    }

    fn paint_frame(&mut self) {
        self.repaint_queued.store(false, Ordering::Release);
        self.in_paint_frame.store(true, Ordering::Release);

        let Some(window) = self.window.as_ref().cloned() else {
            self.in_paint_frame.store(false, Ordering::Release);
            return;
        };
        let Some(egui_state) = self.egui_state.as_mut() else {
            self.in_paint_frame.store(false, Ordering::Release);
            return;
        };
        let Some(surface) = self.sb_surface.as_mut() else {
            self.in_paint_frame.store(false, Ordering::Release);
            return;
        };

        let size = window.inner_size();
        if size.width == 0 || size.height == 0 {
            self.in_paint_frame.store(false, Ordering::Release);
            return;
        }

        if self.surface_size != (size.width, size.height) {
            let (Some(nw), Some(nh)) =
                (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
            else {
                self.in_paint_frame.store(false, Ordering::Release);
                return;
            };
            if surface.resize(nw, nh).is_err() {
                self.in_paint_frame.store(false, Ordering::Release);
                return;
            }
            self.surface_size = (size.width, size.height);
            self.force_full_redraw = true;
        }

        let raw_input = egui_state.take_egui_input(&window);
        let mut signals = None;
        let mut full_output = self.egui_ctx.run_ui(raw_input, |ui| {
            signals = Some(self.ui_app.render_ui(&self.egui_ctx, ui));
        });

        egui_state.handle_platform_output(&window, full_output.platform_output);

        let clipped_primitives = self
            .egui_ctx
            .tessellate(full_output.shapes, full_output.pixels_per_point);

        let bg_rgba = if self.ui_app.is_dark_theme() {
            [18u8, 21, 27, 255]
        } else {
            [246u8, 244, 238, 255]
        };

        if let Ok(mut buffer) = surface.buffer_mut() {
            let force_full = self.force_full_redraw || buffer.age() == 0;
            let mut buffer_ref = BufferMutRef::new(
                bytemuck::cast_slice_mut(&mut buffer),
                size.width as usize,
                size.height as usize,
            );
            let damage = self.sw_render.render_into_persistent_buffer(
                &mut buffer_ref,
                bg_rgba,
                &clipped_primitives,
                &mut full_output.textures_delta,
                full_output.pixels_per_point,
                force_full,
            );
            self.force_full_redraw = false;

            // CRITICAL WIN32 FIX: ALWAYS call `present_with_damage(&sb_damage)` even when
            // `sb_damage` is empty! In `softbuffer`'s Win32 backend, passing `&[]` executes
            // ZERO `BitBlt` calls AND still invokes `ValidateRect(hwnd, null)` so Windows
            // does NOT spin `WM_PAINT` at 100% CPU!
            let sb_damage: Vec<softbuffer::Rect> = damage
                .iter()
                .filter_map(|d| {
                    Some(softbuffer::Rect {
                        x: d.x,
                        y: d.y,
                        width: NonZeroU32::new(d.width)?,
                        height: NonZeroU32::new(d.height)?,
                    })
                })
                .collect();
            let _ = buffer.present_with_damage(&sb_damage);
        } else {
            full_output.textures_delta.clear();
        }
        self.in_paint_frame.store(false, Ordering::Release);

        // Schedule zero-CPU idle vs timed repaint (for toasts / hover debounce / font settle)
        let mut next_delay = full_output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.repaint_delay)
            .unwrap_or(Duration::MAX);

        if let Some(sig) = signals {
            if sig.start_window_drag {
                if let Some(drag) = begin_win32_drag(main_window_hwnd()) {
                    self.drag_state = Some(drag);
                }
            }
            if let Some(dark) = sig.theme_changed_dark {
                apply_dwm_window_chrome(main_window_hwnd(), dark);
            }
            if let Some(d) = sig.next_repaint_in {
                if d < next_delay {
                    next_delay = d;
                }
            }
        }

        // Softbuffer GDI `BitBlt` does NOT block on VSync! Without pacing, `next_delay == 0`
        // (e.g. egui hover/scroll/tooltip animations) would spin at 3,000+ FPS burning 100% CPU.
        // Allow 1 immediate 2-pass layout settle frame (`consecutive_zero_repaints == 0`), then
        // pace any continuous zero-delay repaints to 60 Hz (16 ms).
        if next_delay == Duration::ZERO {
            if self.consecutive_zero_repaints == 0 {
                self.consecutive_zero_repaints = 1;
                self.repaint_deadline = None;
                window.request_redraw();
            } else {
                self.consecutive_zero_repaints = self.consecutive_zero_repaints.saturating_add(1);
                self.repaint_deadline = Some(Instant::now() + Duration::from_millis(16));
            }
        } else if next_delay < Duration::from_secs(60) {
            self.consecutive_zero_repaints = 0;
            self.repaint_deadline = Some(Instant::now() + next_delay);
        } else {
            self.consecutive_zero_repaints = 0;
            self.repaint_deadline = None;
        }
    }

    fn handle_tray_menu(&mut self, id: &str, event_loop: &ActiveEventLoop) {
        match id {
            "open" => {
                self.rt.show_overlay_window();
            }
            "toggle_monitor" => {
                let next = !self.rt.state.monitoring_enabled.load(Ordering::SeqCst);
                let mut cfg = self.rt.state.db.get_settings();
                cfg.monitoring_enabled = next;
                let _ = self.rt.update_app_settings(cfg);
            }
            "toggle_stack" => {
                let cur = self.rt.get_stack_state().collect_mode;
                let _ = self.rt.set_stack_collect_mode(!cur);
            }
            "clear_history" => {
                let _ = self.rt.clear_unpinned_clips();
            }
            "quit" => {
                event_loop.exit();
            }
            _ => {}
        }
    }
}

impl ApplicationHandler<UiEvent> for NativeRunner {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        let mut attrs = Window::default_attributes()
            .with_title("clipon.")
            .with_inner_size(LogicalSize::new(900.0, 580.0))
            .with_min_inner_size(LogicalSize::new(720.0, 460.0))
            .with_decorations(false)
            .with_resizable(true)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_visible(!self.start_minimized);

        if let Some((rgba, w, h)) = decode_embedded_icon_rgba() {
            if let Ok(icon) = WinitIcon::from_rgba(rgba, w, h) {
                attrs = attrs.with_window_icon(Some(icon));
            }
        }

        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(err) => {
                show_win32_message_box(
                    "clipon. — 窗口初始化失败",
                    &format!("无法创建原生 Windows 窗口：\n{err}"),
                    0x0000_0010 | 0x0004_0000,
                );
                event_loop.exit();
                return;
            }
        };

        window.set_ime_allowed(true);

        if let Ok(handle) = window.window_handle() {
            if let RawWindowHandle::Win32(win32) = handle.as_raw() {
                let hwnd = win32.hwnd.get();
                set_main_window_hwnd(hwnd);
                apply_dwm_window_chrome(hwnd, self.ui_app.is_dark_theme());
                center_window_on_active_monitor(hwnd);
                if self.start_minimized {
                    hide_window_win32(hwnd);
                }
            }
        }

        let sb_ctx = match softbuffer::Context::new(Arc::clone(&window)) {
            Ok(c) => c,
            Err(err) => {
                show_win32_message_box(
                    "clipon. — 渲染缓冲初始化失败",
                    &format!("无法创建 CPU 渲染缓冲：\n{err}"),
                    0x0000_0010 | 0x0004_0000,
                );
                event_loop.exit();
                return;
            }
        };
        let sb_surface = match softbuffer::Surface::new(&sb_ctx, Arc::clone(&window)) {
            Ok(s) => s,
            Err(err) => {
                show_win32_message_box(
                    "clipon. — 渲染表面初始化失败",
                    &format!("无法绑定原生渲染表面：\n{err}"),
                    0x0000_0010 | 0x0004_0000,
                );
                event_loop.exit();
                return;
            }
        };

        let egui_state = egui_winit::State::new(
            self.egui_ctx.clone(),
            egui::ViewportId::ROOT,
            event_loop,
            Some(window.scale_factor() as f32),
            None,
            None,
        );

        self.window = Some(Arc::clone(&window));
        self.sb_ctx = Some(sb_ctx);
        self.sb_surface = Some(sb_surface);
        self.egui_state = Some(egui_state);

        let settings = self.rt.state.db.get_settings();
        self.setup_tray();
        self.hotkeys = RegisteredHotkeys::new(&settings);

        if !self.background_started {
            self.background_started = true;
            keyboard_hook::update_hook_config(&settings);
            keyboard_hook::start_keyboard_hook(self.rt.clone());
            self.rt.spawn_clipboard_monitor(settings.capture_on_startup);
        }

        if !self.start_minimized {
            window.request_redraw();
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UiEvent) {
        match event {
            UiEvent::RequestRepaint => {
                if self.window_visible {
                    self.request_redraw();
                } else {
                    self.repaint_queued.store(false, Ordering::Release);
                }
            }
            UiEvent::Quit => {
                event_loop.exit();
            }
            UiEvent::TrayLeftClick => {
                self.rt.toggle_overlay_window();
            }
            UiEvent::TrayMenuAction(id) => {
                self.handle_tray_menu(&id, event_loop);
            }
            UiEvent::RebindHotkeys(cfg) => {
                if let Some(hk) = self.hotkeys.as_mut() {
                    hk.rebind(&cfg);
                }
            }
            UiEvent::GlobalHotkeyTriggered(id) => {
                if let Some(hk) = &self.hotkeys {
                    if hk.toggle_hk.map(|h| h.id()) == Some(id) {
                        self.rt.toggle_overlay_window();
                    } else if hk.stack_hk.map(|h| h.id()) == Some(id) {
                        let _ = self.rt.execute_pop_and_paste_stack(true);
                    }
                }
            }
            UiEvent::ShowOverlay { focus_search } => {
                self.window_visible = true;
                self.force_full_redraw = true;
                self.ui_app
                    .handle_ui_event(UiEvent::ShowOverlay { focus_search });
                self.request_redraw();
            }
            UiEvent::HideOverlay => {
                if self.drag_state.take().is_some() {
                    end_win32_drag();
                }
                self.window_visible = false;
                self.repaint_deadline = None;
                self.force_full_redraw = true;
                self.sw_render.trim_cache_on_hide();
                self.ui_app.handle_ui_event(UiEvent::HideOverlay);
            }
            UiEvent::QuickSelectOpen {
                clips,
                selected_index,
            } => {
                self.window_visible = true;
                self.force_full_redraw = true;
                self.ui_app.handle_ui_event(UiEvent::QuickSelectOpen {
                    clips,
                    selected_index,
                });
                self.request_redraw();
            }
            UiEvent::ImagePreviewDecoded {
                clip_id,
                width,
                height,
                rgba,
            } => {
                self.ui_app
                    .handle_decoded_image(&self.egui_ctx, clip_id, width, height, rgba);
                if self.window_visible {
                    self.request_redraw();
                }
            }
            other => {
                self.ui_app.handle_ui_event(other);
                if self.window_visible {
                    self.request_redraw();
                }
            }
        }
    }

    fn window_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        // Fast modal-free Win32 window drag: move directly via SetWindowPos with ZERO egui repaint!
        if let Some(drag) = self.drag_state {
            match &event {
                WindowEvent::CursorMoved { .. } => {
                    if !step_win32_drag(main_window_hwnd(), drag) {
                        self.drag_state = None;
                        end_win32_drag();
                    }
                    return;
                }
                WindowEvent::MouseInput {
                    state: ElementState::Released,
                    button: WinitMouseButton::Left,
                    ..
                }
                | WindowEvent::Focused(false) => {
                    self.drag_state = None;
                    end_win32_drag();
                }
                _ => {}
            }
        }

        // CRITICAL PERF FIX: Handle `RedrawRequested` BEFORE `egui_state.on_window_event()`!
        // `egui-winit` returns `EventResponse { repaint: true }` for `WindowEvent::RedrawRequested`;
        // calling `win.request_redraw()` from inside `WM_PAINT` creates a perpetual 100%-CPU spin loop!
        if matches!(event, WindowEvent::RedrawRequested) {
            if self.window_visible {
                self.paint_frame();
            }
            return;
        }

        if let (Some(win), Some(egui_state)) = (self.window.as_ref(), self.egui_state.as_mut()) {
            let resp = egui_state.on_window_event(win, &event);
            if resp.repaint
                && self.window_visible
                && !matches!(event, WindowEvent::CloseRequested | WindowEvent::Destroyed)
            {
                self.consecutive_zero_repaints = 0;
                win.request_redraw();
            }
        }

        match event {
            WindowEvent::CloseRequested => {
                self.rt.cancel_quick_select_session(true);
            }
            WindowEvent::Focused(false) => {
                if prevent_blur_auto_hide() {
                    return;
                }
                let now = Utc::now().timestamp_millis();
                if now - last_overlay_shown_epoch_ms() < 380 {
                    return;
                }
                let in_quick = self
                    .rt
                    .state
                    .quick_select
                    .lock()
                    .map(|g| g.is_some())
                    .unwrap_or(false);
                if in_quick || self.rt.state.writing_self_clipboard.load(Ordering::Relaxed) {
                    return;
                }
                self.rt.hide_main_window();
            }
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                self.force_full_redraw = true;
                if self.window_visible {
                    self.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if !self.window_visible {
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }
        if let Some(deadline) = self.repaint_deadline {
            if Instant::now() >= deadline {
                self.repaint_deadline = None;
                self.request_redraw();
                event_loop.set_control_flow(ControlFlow::Wait);
            } else {
                event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
            }
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }
}

pub fn run_native_app() {
    let Some(single_instance) = acquire_single_instance_or_wake() else {
        return;
    };

    let data_dir = resolve_writable_data_dir();
    let db = match crate::db::AppDatabase::open(&data_dir) {
        Ok(d) => Arc::new(d),
        Err(err) => {
            show_win32_message_box(
                "clipon. — 本地加密数据库初始化失败",
                &format!(
                    "无法初始化加密数据目录 ({}):\n{err}\n\n请检查磁盘空间或安全软件文件夹写入权限。",
                    data_dir.display()
                ),
                0x0000_0010 | 0x0004_0000,
            );
            return;
        }
    };

    let event_loop = match EventLoop::<UiEvent>::with_user_event().build() {
        Ok(el) => el,
        Err(err) => {
            show_win32_message_box(
                "clipon. — 事件循环初始化失败",
                &format!("无法初始化 Windows 事件循环：\n{err}"),
                0x0000_0010 | 0x0004_0000,
            );
            return;
        }
    };

    let proxy = event_loop.create_proxy();

    let proxy_tray = proxy.clone();
    TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = ev
        {
            let _ = proxy_tray.send_event(UiEvent::TrayLeftClick);
        }
    }));

    let proxy_menu = proxy.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |ev: MenuEvent| {
        let _ = proxy_menu.send_event(UiEvent::TrayMenuAction(ev.id.0));
    })));

    let proxy_hk = proxy.clone();
    GlobalHotKeyEvent::set_event_handler(Some(move |ev: GlobalHotKeyEvent| {
        if ev.state == HotKeyState::Pressed {
            let _ = proxy_hk.send_event(UiEvent::GlobalHotkeyTriggered(ev.id));
        }
    }));

    let state = Arc::new(AppState::new(db));
    let rt = AppRuntime::new(state, Some(proxy.clone()));
    let start_minimized = std::env::args().any(|a| a == "--minimized");

    let mut runner = NativeRunner::new(single_instance, rt, proxy, start_minimized);
    let _ = event_loop.run_app(&mut runner);
}

/// Headless offscreen CPU render helper (zero GPU, zero display server needed!).
/// Used by production `--self-test`, benchmarks, and visual QA PNG screenshot inspection.
pub fn render_offscreen_rgba(
    ui_app: &mut CliponUiApp,
    egui_ctx: &egui::Context,
    sw_render: &mut EguiSoftwareRender,
    width: usize,
    height: usize,
    pixels_per_point: f32,
) -> (Vec<u8>, Duration) {
    let mut raw_input = egui::RawInput::default();
    raw_input.screen_rect = Some(egui::Rect::from_min_size(
        egui::pos2(0.0, 0.0),
        egui::vec2(
            width as f32 / pixels_per_point,
            height as f32 / pixels_per_point,
        ),
    ));
    raw_input.viewports.entry(egui::ViewportId::ROOT).and_modify(|v| {
        v.native_pixels_per_point = Some(pixels_per_point);
    });

    let bg = if ui_app.is_dark_theme() {
        [18u8, 21, 27, 255]
    } else {
        [246u8, 244, 238, 255]
    };

    let t0 = Instant::now();
    let mut full_output = egui_ctx.run_ui(raw_input, |ui| {
        let _ = ui_app.render_ui(egui_ctx, ui);
    });
    let clipped = egui_ctx.tessellate(full_output.shapes, pixels_per_point);

    let mut pixels = vec![bg; width * height];
    let mut buf_ref = BufferMutRef::new(&mut pixels, width, height);
    sw_render.render_full(
        &mut buf_ref,
        bg,
        &clipped,
        &mut full_output.textures_delta,
        pixels_per_point,
    );
    let elapsed = t0.elapsed();

    let mut rgba = Vec::with_capacity(width * height * 4);
    for p in pixels {
        rgba.extend_from_slice(&p);
    }
    (rgba, elapsed)
}
