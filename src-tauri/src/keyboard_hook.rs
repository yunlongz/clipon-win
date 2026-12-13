use crate::models::AppSettings;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use tauri::AppHandle;

/// Unique extra-info tag attached to all synthetic `SendInput` events produced by Clipon,
/// guaranteeing our low-level keyboard hook never intercepts its own replayed/auto-pasted keys
/// while still supporting virtual keyboard drivers (Logitech G Hub), IMEs (Sogou), and remote tools (ToDesk/RDP).
pub const CLIPON_INJECTED_EXTRA_INFO: usize = 0x434C_4950;

static HOLD_CTRL_V_ENABLED: AtomicBool = AtomicBool::new(true);
static HOLD_CTRL_V_MS: AtomicU32 = AtomicU32::new(240);
static RELEASE_CTRL_TO_PASTE: AtomicBool = AtomicBool::new(false);
static DOUBLE_CTRL_ENABLED: AtomicBool = AtomicBool::new(false);
static QUICK_SELECT_EXTERNAL_ABORT: AtomicBool = AtomicBool::new(false);

pub fn clamp_hold_ms(ms: u32) -> u32 {
    ms.clamp(150, 800)
}

pub fn update_hook_config(settings: &AppSettings) {
    HOLD_CTRL_V_ENABLED.store(settings.hold_ctrl_v_enabled, Ordering::SeqCst);
    HOLD_CTRL_V_MS.store(clamp_hold_ms(settings.hold_ctrl_v_ms), Ordering::SeqCst);
    RELEASE_CTRL_TO_PASTE.store(settings.release_ctrl_to_paste, Ordering::SeqCst);
    DOUBLE_CTRL_ENABLED.store(settings.double_ctrl_enabled, Ordering::SeqCst);
}

/// Called from UI (e.g. clicking search bar) to leave Quick-Select mode without confirming.
pub fn abort_quick_select_mode() {
    QUICK_SELECT_EXTERNAL_ABORT.store(true, Ordering::SeqCst);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldAction {
    None,
    StartTimer { hold_ms: u32 },
    CancelTimerAndReplayPaste,
    CancelTimerAndShowQuickSelect { target_hwnd: isize },
    QuickSelectCycle { delta: i32 },
    QuickSelectConfirm,
    QuickSelectStayOpen,
    QuickSelectCancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldCtrlVState {
    Idle,
    Pending {
        press_ms: u64,
        target_hwnd: isize,
    },
    /// Overlay is open in Ctrl-held quick-select session:
    /// tap `V` (or `↓`/`↑`) to cycle items, release `Ctrl` (or press `Enter`) to confirm & paste, `Esc` to cancel.
    QuickSelect {
        v_down: bool,
    },
    SwallowNextVUp,
}

#[derive(Debug)]
pub struct HoldCtrlVMachine {
    pub state: HoldCtrlVState,
}

impl Default for HoldCtrlVMachine {
    fn default() -> Self {
        Self {
            state: HoldCtrlVState::Idle,
        }
    }
}

impl HoldCtrlVMachine {
    /// Clears QuickSelect if the UI explicitly exited QuickSelect mode (e.g. user clicked search).
    pub fn check_external_abort(&mut self, aborted: bool) {
        if aborted {
            if let HoldCtrlVState::QuickSelect { v_down } = self.state {
                self.state = if v_down {
                    HoldCtrlVState::SwallowNextVUp
                } else {
                    HoldCtrlVState::Idle
                };
            }
        }
    }

    /// Handles a `V` key-down event. Returns `(swallow_event, action)`.
    pub fn on_v_down(
        &mut self,
        now_ms: u64,
        hold_ms: u32,
        ctrl_down: bool,
        eligible_new_press: bool,
        shift_down: bool,
        target_hwnd: isize,
    ) -> (bool, HoldAction) {
        // Self-heal if Ctrl was released while hook didn't see Ctrl keyup (e.g. UAC / Taskmgr)
        if !ctrl_down {
            return match self.state {
                HoldCtrlVState::QuickSelect { .. } => {
                    self.state = HoldCtrlVState::Idle;
                    (false, HoldAction::QuickSelectCancel)
                }
                HoldCtrlVState::Pending { .. } | HoldCtrlVState::SwallowNextVUp => {
                    self.state = HoldCtrlVState::Idle;
                    (false, HoldAction::None)
                }
                HoldCtrlVState::Idle => (false, HoldAction::None),
            };
        }

        match self.state {
            HoldCtrlVState::Idle => {
                if !eligible_new_press {
                    return (false, HoldAction::None);
                }
                self.state = HoldCtrlVState::Pending {
                    press_ms: now_ms,
                    target_hwnd,
                };
                (true, HoldAction::StartTimer { hold_ms })
            }
            HoldCtrlVState::Pending {
                press_ms,
                target_hwnd: saved_hwnd,
            } => {
                if now_ms.saturating_sub(press_ms) >= hold_ms as u64 {
                    self.state = HoldCtrlVState::QuickSelect { v_down: true };
                    (
                        true,
                        HoldAction::CancelTimerAndShowQuickSelect {
                            target_hwnd: saved_hwnd,
                        },
                    )
                } else {
                    (true, HoldAction::None)
                }
            }
            HoldCtrlVState::QuickSelect { v_down } => {
                if v_down {
                    // OS key repeat while V is still held down: swallow without racing past items
                    (true, HoldAction::None)
                } else {
                    // Fresh tap of V while Ctrl is still held -> cycle to next (or previous with Shift) item!
                    self.state = HoldCtrlVState::QuickSelect { v_down: true };
                    let delta = if shift_down { -1 } else { 1 };
                    (true, HoldAction::QuickSelectCycle { delta })
                }
            }
            HoldCtrlVState::SwallowNextVUp => {
                // Physical V went down again with Ctrl held -> treat as fresh press if eligible
                self.state = HoldCtrlVState::Idle;
                if eligible_new_press {
                    self.state = HoldCtrlVState::Pending {
                        press_ms: now_ms,
                        target_hwnd,
                    };
                    (true, HoldAction::StartTimer { hold_ms })
                } else {
                    (false, HoldAction::None)
                }
            }
        }
    }

    /// Handles a `V` key-up event. Returns `(swallow_event, action)`.
    pub fn on_v_up(&mut self) -> (bool, HoldAction) {
        match self.state {
            HoldCtrlVState::Idle => (false, HoldAction::None),
            HoldCtrlVState::Pending { .. } => {
                self.state = HoldCtrlVState::Idle;
                (true, HoldAction::CancelTimerAndReplayPaste)
            }
            HoldCtrlVState::QuickSelect { .. } => {
                // V lifted while Ctrl is still held: stay in QuickSelect ready for next V tap or Ctrl release!
                self.state = HoldCtrlVState::QuickSelect { v_down: false };
                (true, HoldAction::None)
            }
            HoldCtrlVState::SwallowNextVUp => {
                self.state = HoldCtrlVState::Idle;
                (true, HoldAction::None)
            }
        }
    }

    /// Handles `WM_TIMER` firing after `hold_ms`.
    pub fn on_timer_fired(&mut self) -> HoldAction {
        if let HoldCtrlVState::Pending { target_hwnd, .. } = self.state {
            self.state = HoldCtrlVState::QuickSelect { v_down: true };
            HoldAction::CancelTimerAndShowQuickSelect { target_hwnd }
        } else {
            HoldAction::None
        }
    }

    /// Handles `Ctrl` being released.
    /// - If `Pending`: fast typist (`Ctrl↓ V↓ Ctrl↑ V↑`) -> replay normal `Ctrl+V`.
    /// - If `QuickSelect`:
    ///   - when `release_to_paste == true`: confirm & paste immediately!
    ///   - when `release_to_paste == false` (default): keep overlay open & activate it so user can single-click or press Enter!
    pub fn on_ctrl_up(&mut self, release_to_paste: bool) -> HoldAction {
        match self.state {
            HoldCtrlVState::Pending { .. } => {
                self.state = HoldCtrlVState::SwallowNextVUp;
                HoldAction::CancelTimerAndReplayPaste
            }
            HoldCtrlVState::QuickSelect { v_down } => {
                self.state = if v_down {
                    HoldCtrlVState::SwallowNextVUp
                } else {
                    HoldCtrlVState::Idle
                };
                if release_to_paste {
                    HoldAction::QuickSelectConfirm
                } else {
                    HoldAction::QuickSelectStayOpen
                }
            }
            _ => HoldAction::None,
        }
    }

    /// Handles `Enter` key-down during QuickSelect: confirms & pastes immediately!
    pub fn on_enter_down(&mut self) -> (bool, HoldAction) {
        if let HoldCtrlVState::QuickSelect { v_down } = self.state {
            self.state = if v_down {
                HoldCtrlVState::SwallowNextVUp
            } else {
                HoldCtrlVState::Idle
            };
            (true, HoldAction::QuickSelectConfirm)
        } else {
            (false, HoldAction::None)
        }
    }

    /// Handles `Escape` key-down. Cancels QuickSelect and hides overlay without pasting.
    pub fn on_escape_down(&mut self) -> (bool, HoldAction) {
        match self.state {
            HoldCtrlVState::QuickSelect { v_down } => {
                self.state = if v_down {
                    HoldCtrlVState::SwallowNextVUp
                } else {
                    HoldCtrlVState::Idle
                };
                (true, HoldAction::QuickSelectCancel)
            }
            HoldCtrlVState::Pending { .. } => {
                self.state = HoldCtrlVState::SwallowNextVUp;
                (false, HoldAction::CancelTimerAndReplayPaste)
            }
            _ => (false, HoldAction::None),
        }
    }

    /// Handles `ArrowDown` / `ArrowUp` during QuickSelect so arrow keys also work while holding Ctrl.
    pub fn on_arrow_down(&mut self, delta: i32) -> (bool, HoldAction) {
        if matches!(self.state, HoldCtrlVState::QuickSelect { .. }) {
            (true, HoldAction::QuickSelectCycle { delta })
        } else {
            (false, HoldAction::None)
        }
    }

    /// Handles any unrelated key being pressed.
    /// - In `Pending`: flushes the intended short `Ctrl+V` immediately.
    /// - In `QuickSelect`: if user presses `F` (Ctrl+F), exits QuickSelect so they can search freely.
    pub fn on_other_key_down(&mut self, exit_quick_select_for_search: bool) -> HoldAction {
        match self.state {
            HoldCtrlVState::Pending { .. } => {
                self.state = HoldCtrlVState::SwallowNextVUp;
                HoldAction::CancelTimerAndReplayPaste
            }
            HoldCtrlVState::QuickSelect { v_down } if exit_quick_select_for_search => {
                self.state = if v_down {
                    HoldCtrlVState::SwallowNextVUp
                } else {
                    HoldCtrlVState::Idle
                };
                HoldAction::None
            }
            _ => HoldAction::None,
        }
    }
}

/// Non-intrusive double-tap Ctrl detector: ignores combos like `Ctrl+C` / `Ctrl+V`.
#[derive(Debug, Default)]
pub struct DoubleCtrlDetector {
    ctrl_down_at_ms: Option<u64>,
    combo_dirty: bool,
    last_clean_tap_ms: Option<u64>,
}

impl DoubleCtrlDetector {
    const MAX_TAP_HOLD_MS: u64 = 260;
    const MAX_DOUBLE_GAP_MS: u64 = 340;

    pub fn on_ctrl_down(&mut self, now_ms: u64) {
        if self.ctrl_down_at_ms.is_none() {
            self.ctrl_down_at_ms = Some(now_ms);
            self.combo_dirty = false;
        }
    }

    pub fn on_other_key_event(&mut self) {
        if self.ctrl_down_at_ms.is_some() {
            self.combo_dirty = true;
        }
        self.last_clean_tap_ms = None;
    }

    /// Returns `true` if a clean double-tap Ctrl just completed.
    pub fn on_ctrl_up(&mut self, now_ms: u64) -> bool {
        let Some(down_at) = self.ctrl_down_at_ms.take() else {
            return false;
        };
        let was_clean =
            !self.combo_dirty && now_ms.saturating_sub(down_at) <= Self::MAX_TAP_HOLD_MS;
        self.combo_dirty = false;

        if !was_clean {
            self.last_clean_tap_ms = None;
            return false;
        }

        if let Some(prev_tap) = self.last_clean_tap_ms {
            if now_ms.saturating_sub(prev_tap) <= Self::MAX_DOUBLE_GAP_MS {
                self.last_clean_tap_ms = None;
                return true;
            }
        }

        self.last_clean_tap_ms = Some(now_ms);
        false
    }
}

#[cfg(windows)]
pub fn start_keyboard_hook(app: AppHandle) {
    use crate::{
        activate_overlay_after_quick_select, cancel_quick_select_session,
        confirm_quick_select_session, cycle_quick_select_session, is_popup_picker_open,
        main_window_hwnd, start_quick_select_session, toggle_overlay_window_for_target,
    };
    use std::cell::{Cell, RefCell};
    use std::mem::{size_of, zeroed};
    use std::ptr::null_mut;
    use std::sync::mpsc;
    use std::sync::OnceLock;
    use std::thread::{self, Thread};
    use std::time::Instant;
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
        KEYEVENTF_KEYUP, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_LCONTROL, VK_LSHIFT, VK_LWIN, VK_MENU,
        VK_RCONTROL, VK_RETURN, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_UP,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, DispatchMessageW, GetForegroundWindow, GetMessageW, KillTimer, SetTimer,
        SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, HHOOK, KBDLLHOOKSTRUCT,
        LLKHF_UP, MSG, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER,
    };

    const VK_V: u32 = 0x56;
    const VK_F: u32 = 0x46;

    #[derive(Debug)]
    enum HookWorkerAction {
        ShowQuickSelect(isize),
        QuickSelectCycle(i32),
        QuickSelectConfirm,
        QuickSelectStayOpen,
        QuickSelectCancel,
        ToggleOverlay(isize),
    }

    static ACTION_TX: OnceLock<mpsc::Sender<HookWorkerAction>> = OnceLock::new();
    static START_INSTANT: OnceLock<Instant> = OnceLock::new();
    static REPLAY_REQUESTED: AtomicBool = AtomicBool::new(false);
    static REPLAY_THREAD: OnceLock<Thread> = OnceLock::new();

    if START_INSTANT.set(Instant::now()).is_err() {
        return; // Already started
    }

    // Dedicated real-time (`THREAD_PRIORITY_HIGHEST`) lock-free replay thread for short-press Ctrl+V:
    // wakes via `unpark()` in ~15-30 microseconds with pre-built hardware scan-code INPUT arrays,
    // completely isolated from SQLite/WebView UI tasks!
    let replay_handle = thread::spawn(|| unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);

        let scan_lctrl = MapVirtualKeyW(VK_LCONTROL as u32, 0) as u16;
        let scan_v = MapVirtualKeyW(VK_V, 0) as u16;

        let make_key = |vk: u16, scan: u16, up: bool| -> INPUT {
            let mut input: INPUT = zeroed();
            input.r#type = INPUT_KEYBOARD;
            input.Anonymous = INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: scan,
                    dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                    time: 0,
                    dwExtraInfo: CLIPON_INJECTED_EXTRA_INFO,
                },
            };
            input
        };

        let v_tap_only = [
            make_key(VK_V as u16, scan_v, false),
            make_key(VK_V as u16, scan_v, true),
        ];
        let full_ctrl_v = [
            make_key(VK_LCONTROL, scan_lctrl, false),
            make_key(VK_V as u16, scan_v, false),
            make_key(VK_V as u16, scan_v, true),
            make_key(VK_LCONTROL, scan_lctrl, true),
        ];

        loop {
            while !REPLAY_REQUESTED.swap(false, Ordering::Acquire) {
                thread::park();
            }

            let ctrl_still_down = (GetAsyncKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0
                || (GetAsyncKeyState(VK_LCONTROL as i32) as u16 & 0x8000) != 0
                || (GetAsyncKeyState(VK_RCONTROL as i32) as u16 & 0x8000) != 0;

            if ctrl_still_down {
                SendInput(
                    v_tap_only.len() as u32,
                    v_tap_only.as_ptr(),
                    size_of::<INPUT>() as i32,
                );
            } else {
                SendInput(
                    full_ctrl_v.len() as u32,
                    full_ctrl_v.as_ptr(),
                    size_of::<INPUT>() as i32,
                );
            }
        }
    });
    let _ = REPLAY_THREAD.set(replay_handle.thread().clone());

    let (tx, rx) = mpsc::channel::<HookWorkerAction>();
    let _ = ACTION_TX.set(tx);

    // Worker thread executes backend-authoritative QuickSelect show/cycle/confirm/cancel
    let worker_app = app;
    thread::spawn(move || {
        unsafe {
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        }
        while let Ok(action) = rx.recv() {
            match action {
                HookWorkerAction::ShowQuickSelect(target_hwnd) => {
                    QUICK_SELECT_EXTERNAL_ABORT.store(false, Ordering::SeqCst);
                    start_quick_select_session(&worker_app, target_hwnd);
                }
                HookWorkerAction::QuickSelectCycle(delta) => {
                    cycle_quick_select_session(&worker_app, delta);
                }
                HookWorkerAction::QuickSelectConfirm => {
                    confirm_quick_select_session(&worker_app);
                }
                HookWorkerAction::QuickSelectStayOpen => {
                    activate_overlay_after_quick_select(&worker_app);
                }
                HookWorkerAction::QuickSelectCancel => {
                    cancel_quick_select_session(&worker_app, true);
                }
                HookWorkerAction::ToggleOverlay(target_hwnd) => {
                    toggle_overlay_window_for_target(&worker_app, target_hwnd);
                }
            }
        }
    });

    thread_local! {
        static HOLD_MACHINE: RefCell<HoldCtrlVMachine> = RefCell::new(HoldCtrlVMachine::default());
        static DOUBLE_CTRL: RefCell<DoubleCtrlDetector> = RefCell::new(DoubleCtrlDetector::default());
        static ACTIVE_TIMER_ID: RefCell<usize> = const { RefCell::new(0) };
        static RECENT_CTRL_DOWN_MS: Cell<Option<u64>> = const { Cell::new(None) };
    }

    fn now_ms() -> u64 {
        START_INSTANT
            .get()
            .map(|t| t.elapsed().as_millis() as u64)
            .unwrap_or(0)
    }

    #[inline]
    unsafe fn is_vk_down(vk: u16) -> bool {
        (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0
    }

    /// Lock-free, instant foreground check using the cached atomic HWND — NEVER touches Tauri!
    fn is_clipon_foreground() -> bool {
        let fg = unsafe { GetForegroundWindow() as isize };
        let main = main_window_hwnd();
        fg != 0 && main != 0 && fg == main
    }

    unsafe fn apply_hold_action(action: HoldAction) {
        match action {
            HoldAction::None => {}
            HoldAction::StartTimer { hold_ms } => {
                ACTIVE_TIMER_ID.with(|cell| {
                    let prev = *cell.borrow();
                    if prev != 0 {
                        KillTimer(null_mut(), prev);
                    }
                    let id = SetTimer(null_mut(), 0, hold_ms, None);
                    *cell.borrow_mut() = id;
                });
            }
            HoldAction::CancelTimerAndReplayPaste => {
                ACTIVE_TIMER_ID.with(|cell| {
                    let prev = cell.replace(0);
                    if prev != 0 {
                        KillTimer(null_mut(), prev);
                    }
                });
                REPLAY_REQUESTED.store(true, Ordering::Release);
                if let Some(th) = REPLAY_THREAD.get() {
                    th.unpark();
                }
            }
            HoldAction::CancelTimerAndShowQuickSelect { target_hwnd } => {
                ACTIVE_TIMER_ID.with(|cell| {
                    let prev = cell.replace(0);
                    if prev != 0 {
                        KillTimer(null_mut(), prev);
                    }
                });
                if let Some(tx) = ACTION_TX.get() {
                    let _ = tx.send(HookWorkerAction::ShowQuickSelect(target_hwnd));
                }
            }
            HoldAction::QuickSelectCycle { delta } => {
                if let Some(tx) = ACTION_TX.get() {
                    let _ = tx.send(HookWorkerAction::QuickSelectCycle(delta));
                }
            }
            HoldAction::QuickSelectConfirm => {
                if let Some(tx) = ACTION_TX.get() {
                    let _ = tx.send(HookWorkerAction::QuickSelectConfirm);
                }
            }
            HoldAction::QuickSelectStayOpen => {
                if let Some(tx) = ACTION_TX.get() {
                    let _ = tx.send(HookWorkerAction::QuickSelectStayOpen);
                }
            }
            HoldAction::QuickSelectCancel => {
                if let Some(tx) = ACTION_TX.get() {
                    let _ = tx.send(HookWorkerAction::QuickSelectCancel);
                }
            }
        }
    }

    unsafe extern "system" fn ll_keyboard_proc(
        n_code: i32,
        w_param: WPARAM,
        l_param: LPARAM,
    ) -> LRESULT {
        if n_code < 0 || l_param == 0 {
            return CallNextHookEx(null_mut(), n_code, w_param, l_param);
        }

        let kb = &*(l_param as *const KBDLLHOOKSTRUCT);

        // Only skip Clipon's own tagged SendInput events; allow physical keys, Logitech virtual HID,
        // Sogou IME, ToDesk / RDP, and automated E2E tests!
        if kb.dwExtraInfo == CLIPON_INJECTED_EXTRA_INFO {
            return CallNextHookEx(null_mut(), n_code, w_param, l_param);
        }

        // Sync any external abort requested by UI (e.g. clicking search bar during QuickSelect)
        if QUICK_SELECT_EXTERNAL_ABORT.swap(false, Ordering::SeqCst) {
            HOLD_MACHINE.with(|m| m.borrow_mut().check_external_abort(true));
        }

        let msg = w_param as u32;
        let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP || (kb.flags & LLKHF_UP) != 0;
        let is_down = !is_up && (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN);
        let vk = kb.vkCode;
        let ts = now_ms();

        let is_ctrl =
            vk == VK_LCONTROL as u32 || vk == VK_RCONTROL as u32 || vk == VK_CONTROL as u32;
        let is_shift =
            vk == VK_LSHIFT as u32 || vk == VK_RSHIFT as u32 || vk == VK_SHIFT as u32;

        // 1. Handle Hold Ctrl+V & QuickSelect V-tap cycling
        if vk == VK_V {
            if is_down {
                let enabled = HOLD_CTRL_V_ENABLED.load(Ordering::Relaxed);
                let hold_ms = HOLD_CTRL_V_MS.load(Ordering::Relaxed);

                let async_ctrl =
                    is_vk_down(VK_CONTROL) || is_vk_down(VK_LCONTROL) || is_vk_down(VK_RCONTROL);
                let recent_ctrl = RECENT_CTRL_DOWN_MS.with(|c| {
                    if let Some(t0) = c.get() {
                        if ts.saturating_sub(t0) <= 40 {
                            true
                        } else {
                            if !async_ctrl {
                                c.set(None);
                            }
                            false
                        }
                    } else {
                        false
                    }
                });
                let ctrl_down = async_ctrl || recent_ctrl;
                let alt_down = is_vk_down(VK_MENU);
                let shift_down = is_vk_down(VK_SHIFT) || is_vk_down(VK_LSHIFT) || is_vk_down(VK_RSHIFT);
                let win_down = is_vk_down(VK_LWIN) || is_vk_down(VK_RWIN);

                let eligible_new = enabled
                    && ctrl_down
                    && !alt_down
                    && !shift_down
                    && !win_down
                    && !is_clipon_foreground();
                let target_hwnd = if eligible_new {
                    GetForegroundWindow() as isize
                } else {
                    0
                };

                DOUBLE_CTRL.with(|d| d.borrow_mut().on_other_key_event());

                let (swallow, action) = HOLD_MACHINE.with(|m| {
                    m.borrow_mut().on_v_down(
                        ts,
                        hold_ms,
                        ctrl_down,
                        eligible_new,
                        shift_down,
                        target_hwnd,
                    )
                });
                apply_hold_action(action);
                if swallow {
                    return 1;
                }
            } else if is_up {
                let (swallow, action) = HOLD_MACHINE.with(|m| m.borrow_mut().on_v_up());
                apply_hold_action(action);
                if swallow {
                    return 1;
                }
            }
        } else if is_ctrl {
            if is_down {
                RECENT_CTRL_DOWN_MS.with(|c| c.set(Some(ts)));
                if DOUBLE_CTRL_ENABLED.load(Ordering::Relaxed) {
                    DOUBLE_CTRL.with(|d| d.borrow_mut().on_ctrl_down(ts));
                }
            } else if is_up {
                RECENT_CTRL_DOWN_MS.with(|c| c.set(None));
                let other_ctrl_still_down = if vk == VK_LCONTROL as u32 {
                    is_vk_down(VK_RCONTROL)
                } else if vk == VK_RCONTROL as u32 {
                    is_vk_down(VK_LCONTROL)
                } else {
                    false
                };

                if !other_ctrl_still_down {
                    let release_to_paste = RELEASE_CTRL_TO_PASTE.load(Ordering::Relaxed);
                    let action =
                        HOLD_MACHINE.with(|m| m.borrow_mut().on_ctrl_up(release_to_paste));
                    apply_hold_action(action);
                }

                if DOUBLE_CTRL_ENABLED.load(Ordering::Relaxed) {
                    let triggered = DOUBLE_CTRL.with(|d| d.borrow_mut().on_ctrl_up(ts));
                    if triggered {
                        let target_hwnd = GetForegroundWindow() as isize;
                        if let Some(tx) = ACTION_TX.get() {
                            let _ = tx.send(HookWorkerAction::ToggleOverlay(target_hwnd));
                        }
                    }
                }
            }
        } else if is_shift {
            if is_down {
                DOUBLE_CTRL.with(|d| d.borrow_mut().on_other_key_event());
            }
        } else if vk == VK_RETURN as u32 && is_down {
            DOUBLE_CTRL.with(|d| d.borrow_mut().on_other_key_event());
            let (mut swallow, mut action) =
                HOLD_MACHINE.with(|m| m.borrow_mut().on_enter_down());
            // Fallback: if popup stayed open after Ctrl release and Windows kept focus in the
            // target editor, pressing Enter still confirms & pastes the highlighted clip!
            if !swallow && is_popup_picker_open() && !is_clipon_foreground() {
                swallow = true;
                action = HoldAction::QuickSelectConfirm;
            }
            apply_hold_action(action);
            if swallow {
                return 1;
            }
        } else if vk == VK_ESCAPE as u32 && is_down {
            DOUBLE_CTRL.with(|d| d.borrow_mut().on_other_key_event());
            let (mut swallow, mut action) =
                HOLD_MACHINE.with(|m| m.borrow_mut().on_escape_down());
            if !swallow && is_popup_picker_open() && !is_clipon_foreground() {
                swallow = true;
                action = HoldAction::QuickSelectCancel;
            }
            apply_hold_action(action);
            if swallow {
                return 1;
            }
        } else if (vk == VK_DOWN as u32 || vk == VK_UP as u32) && is_down {
            DOUBLE_CTRL.with(|d| d.borrow_mut().on_other_key_event());
            let delta = if vk == VK_UP as u32 { -1 } else { 1 };
            let (mut swallow, mut action) =
                HOLD_MACHINE.with(|m| m.borrow_mut().on_arrow_down(delta));
            if !swallow && is_popup_picker_open() && !is_clipon_foreground() {
                swallow = true;
                action = HoldAction::QuickSelectCycle { delta };
            }
            apply_hold_action(action);
            if swallow {
                return 1;
            }
        } else if is_down {
            DOUBLE_CTRL.with(|d| d.borrow_mut().on_other_key_event());
            let exit_for_search = vk == VK_F;
            let action = HOLD_MACHINE.with(|m| m.borrow_mut().on_other_key_down(exit_for_search));
            apply_hold_action(action);
        }

        CallNextHookEx(null_mut(), n_code, w_param, l_param)
    }

    // Dedicated Win32 message-pump thread owning the low-level keyboard hook & WM_TIMER
    thread::spawn(move || unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        let hook: HHOOK = SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard_proc), null_mut(), 0);
        if hook.is_null() {
            return;
        }

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if msg.message == WM_TIMER {
                let timer_id = msg.wParam;
                let matches_active = ACTIVE_TIMER_ID.with(|cell| {
                    if *cell.borrow() == timer_id && timer_id != 0 {
                        *cell.borrow_mut() = 0;
                        true
                    } else {
                        false
                    }
                });
                if matches_active {
                    KillTimer(null_mut(), timer_id);
                    // Only fire QuickSelect if Ctrl & V are still held
                    let ctrl_held =
                        is_vk_down(VK_CONTROL) || is_vk_down(VK_LCONTROL) || is_vk_down(VK_RCONTROL);
                    if ctrl_held {
                        let action = HOLD_MACHINE.with(|m| m.borrow_mut().on_timer_fired());
                        apply_hold_action(action);
                    } else {
                        HOLD_MACHINE.with(|m| m.borrow_mut().state = HoldCtrlVState::Idle);
                    }
                }
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        UnhookWindowsHookEx(hook);
    });
}

#[cfg(not(windows))]
pub fn start_keyboard_hook(_app: AppHandle) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hold_ctrl_v_short_press_replays_paste() {
        let mut m = HoldCtrlVMachine::default();
        let (swallow1, act1) = m.on_v_down(1000, 300, true, true, false, 42);
        assert!(swallow1);
        assert_eq!(act1, HoldAction::StartTimer { hold_ms: 300 });

        let (swallow2, act2) = m.on_v_up();
        assert!(swallow2);
        assert_eq!(act2, HoldAction::CancelTimerAndReplayPaste);
        assert_eq!(m.state, HoldCtrlVState::Idle);
    }

    #[test]
    fn hold_ctrl_v_quick_select_cycle_with_v_and_confirm_on_ctrl_release() {
        let mut m = HoldCtrlVMachine::default();
        let (swallow1, _) = m.on_v_down(1000, 300, true, true, false, 999);
        assert!(swallow1);

        let timer_act = m.on_timer_fired();
        assert_eq!(
            timer_act,
            HoldAction::CancelTimerAndShowQuickSelect { target_hwnd: 999 }
        );
        assert_eq!(m.state, HoldCtrlVState::QuickSelect { v_down: true });

        // Key repeat while V still down does NOT advance
        let (swallow_rep, act_rep) = m.on_v_down(1400, 300, true, false, false, 0);
        assert!(swallow_rep);
        assert_eq!(act_rep, HoldAction::None);

        // Lift V -> ready for fresh tap
        let (swallow_up1, act_up1) = m.on_v_up();
        assert!(swallow_up1);
        assert_eq!(act_up1, HoldAction::None);

        // Tap V -> +1
        let (swallow_tap1, act_tap1) = m.on_v_down(1600, 300, true, false, false, 0);
        assert!(swallow_tap1);
        assert_eq!(act_tap1, HoldAction::QuickSelectCycle { delta: 1 });
        m.on_v_up();

        // Tap Shift+V -> -1
        let (swallow_tap2, act_tap2) = m.on_v_down(1750, 300, true, false, true, 0);
        assert!(swallow_tap2);
        assert_eq!(act_tap2, HoldAction::QuickSelectCycle { delta: -1 });
        m.on_v_up();

        // Default mode (`release_to_paste = false`): releasing Ctrl keeps overlay open!
        let mut m_stay = HoldCtrlVMachine::default();
        m_stay.on_v_down(1000, 240, true, true, false, 999);
        m_stay.on_timer_fired();
        m_stay.on_v_up();
        assert_eq!(m_stay.on_ctrl_up(false), HoldAction::QuickSelectStayOpen);
        assert_eq!(m_stay.state, HoldCtrlVState::Idle);

        // Optional mode (`release_to_paste = true`): releasing Ctrl confirms!
        let confirm_act = m.on_ctrl_up(true);
        assert_eq!(confirm_act, HoldAction::QuickSelectConfirm);
        assert_eq!(m.state, HoldCtrlVState::Idle);
    }

    #[test]
    fn self_heals_if_ctrl_was_released_unseen() {
        let mut m = HoldCtrlVMachine::default();
        m.on_v_down(1000, 300, true, true, false, 77);
        m.on_timer_fired();
        m.on_v_up();

        // Plain 'v' typed later without Ctrl auto-cancels stuck QuickSelect and passes key through!
        let (swallow, act) = m.on_v_down(5000, 300, false, false, false, 77);
        assert!(!swallow);
        assert_eq!(act, HoldAction::QuickSelectCancel);
        assert_eq!(m.state, HoldCtrlVState::Idle);
    }

    #[test]
    fn quick_select_escape_cancels_without_pasting() {
        let mut m = HoldCtrlVMachine::default();
        m.on_v_down(1000, 300, true, true, false, 77);
        m.on_timer_fired();
        m.on_v_up();

        let (swallow, act) = m.on_escape_down();
        assert!(swallow);
        assert_eq!(act, HoldAction::QuickSelectCancel);
        assert_eq!(m.state, HoldCtrlVState::Idle);
        assert_eq!(m.on_ctrl_up(false), HoldAction::None);
        assert_eq!(m.on_ctrl_up(true), HoldAction::None);
    }

    #[test]
    fn fast_typist_releases_ctrl_before_v_still_pastes() {
        let mut m = HoldCtrlVMachine::default();
        let (swallow1, _) = m.on_v_down(500, 300, true, true, false, 123);
        assert!(swallow1);

        let ctrl_act = m.on_ctrl_up(false);
        assert_eq!(ctrl_act, HoldAction::CancelTimerAndReplayPaste);
        assert_eq!(m.state, HoldCtrlVState::SwallowNextVUp);

        let (swallow_v_up, v_up_act) = m.on_v_up();
        assert!(swallow_v_up);
        assert_eq!(v_up_act, HoldAction::None);
        assert_eq!(m.state, HoldCtrlVState::Idle);
    }

    #[test]
    fn double_ctrl_ignores_ctrl_c_and_triggers_on_clean_double_tap() {
        let mut d = DoubleCtrlDetector::default();
        d.on_ctrl_down(100);
        d.on_other_key_event();
        assert!(!d.on_ctrl_up(180));

        d.on_ctrl_down(500);
        assert!(!d.on_ctrl_up(580));

        d.on_ctrl_down(720);
        assert!(d.on_ctrl_up(790));

        d.on_ctrl_down(880);
        assert!(!d.on_ctrl_up(940));
    }
}
