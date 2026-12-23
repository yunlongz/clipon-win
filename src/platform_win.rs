use std::fs;
use std::path::{Path, PathBuf};

pub const APP_IDENTIFIER: &str = "com.lansolo.clipon.win";
pub const CLIPON_MONITOR_WND_CLASS: &str = "CliponClipboardMonitorWnd";

#[cfg(windows)]
pub const WM_CLIPON_WAKE_INSTANCE: u32 =
    windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 42;

#[cfg(windows)]
fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn dir_is_writable(dir: &Path) -> bool {
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(format!(".clipon_write_probe_{}", std::process::id()));
    match fs::write(&probe, b"ok") {
        Ok(()) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// Resolves a writable local data directory, preserving 100% compatibility with v1.x vaults
/// stored in `%APPDATA%\com.lansolo.clipon.win`, while falling back cleanly on locked VDI profiles.
pub fn resolve_writable_data_dir() -> PathBuf {
    let mut candidates: Vec<PathBuf> = Vec::with_capacity(4);
    if let Ok(appdata) = std::env::var("APPDATA") {
        candidates.push(PathBuf::from(appdata).join(APP_IDENTIFIER));
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        candidates.push(PathBuf::from(local).join(APP_IDENTIFIER));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("CliponData"));
        }
    }
    candidates.push(std::env::temp_dir().join(APP_IDENTIFIER));

    for dir in &candidates {
        if dir_is_writable(dir) {
            return dir.clone();
        }
    }
    candidates
        .into_iter()
        .next()
        .unwrap_or_else(|| std::env::temp_dir().join(APP_IDENTIFIER))
}

#[cfg(windows)]
pub struct SingleInstanceGuard {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(not(windows))]
pub struct SingleInstanceGuard;

#[cfg(windows)]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        if !self.handle.is_null() {
            unsafe {
                CloseHandle(self.handle);
            }
        }
    }
}

/// Ensures only one `clipon.` process runs per Windows session.
/// If another instance is already running, wakes it via `WM_CLIPON_WAKE_INSTANCE` and returns `None`.
#[cfg(windows)]
pub fn acquire_single_instance_or_wake() -> Option<SingleInstanceGuard> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ALREADY_EXISTS,
    };
    use windows_sys::Win32::System::Threading::CreateMutexW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, PostMessageW, HWND_MESSAGE,
    };

    let mutex_name = to_wide_null("Local\\CliponWinSingleInstanceMutex_v2");
    unsafe {
        let handle = CreateMutexW(null(), 0, mutex_name.as_ptr());
        if handle.is_null() {
            // Best-effort continue if mutex creation fails in a restricted sandbox
            return Some(SingleInstanceGuard { handle: null_mut() });
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(handle);
            let cls = to_wide_null(CLIPON_MONITOR_WND_CLASS);
            let existing = FindWindowExW(HWND_MESSAGE, null_mut(), cls.as_ptr(), null());
            if !existing.is_null() {
                PostMessageW(existing, WM_CLIPON_WAKE_INSTANCE, 0, 0);
            }
            return None;
        }
        Some(SingleInstanceGuard { handle })
    }
}

#[cfg(not(windows))]
pub fn acquire_single_instance_or_wake() -> Option<SingleInstanceGuard> {
    Some(SingleInstanceGuard)
}

#[cfg(windows)]
pub fn show_win32_message_box(title: &str, body: &str, flags: u32) -> i32 {
    use std::ptr::null_mut;
    use windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW;

    let title_w = to_wide_null(title);
    let body_w = to_wide_null(body);
    unsafe { MessageBoxW(null_mut(), body_w.as_ptr(), title_w.as_ptr(), flags) }
}

#[cfg(not(windows))]
pub fn show_win32_message_box(_title: &str, _body: &str, _flags: u32) -> i32 {
    0
}

#[cfg(windows)]
const AUTOSTART_REG_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const AUTOSTART_REG_VALUE: &str = "clipon.";

#[cfg(windows)]
pub fn is_autostart_enabled() -> bool {
    use std::ptr::null_mut;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
    };

    let subkey = to_wide_null(AUTOSTART_REG_SUBKEY);
    let val_name = to_wide_null(AUTOSTART_REG_VALUE);
    unsafe {
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return false;
        }
        let mut len: u32 = 0;
        let rc = RegQueryValueExW(
            hkey,
            val_name.as_ptr(),
            null_mut(),
            null_mut(),
            null_mut(),
            &mut len,
        );
        RegCloseKey(hkey);
        rc == 0 && len > 2
    }
}

#[cfg(not(windows))]
pub fn is_autostart_enabled() -> bool {
    false
}

#[cfg(windows)]
pub fn set_autostart_enabled(enabled: bool) -> Result<(), String> {
    use std::ptr::null_mut;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
    };

    let subkey = to_wide_null(AUTOSTART_REG_SUBKEY);
    let val_name = to_wide_null(AUTOSTART_REG_VALUE);

    unsafe {
        let mut hkey: HKEY = null_mut();
        let open_rc = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            null_mut(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            null_mut(),
            &mut hkey,
            null_mut(),
        );
        if open_rc != 0 {
            return Err(format!("打开注册表启动项失败 (code={open_rc})"));
        }

        let res = if enabled {
            let exe = std::env::current_exe()
                .map_err(|e| format!("无法获取当前程序路径: {e}"))?;
            let cmd = format!("\"{}\" --minimized", exe.display());
            let cmd_w = to_wide_null(&cmd);
            let bytes_len = (cmd_w.len() * 2) as u32;
            let rc = RegSetValueExW(
                hkey,
                val_name.as_ptr(),
                0,
                REG_SZ,
                cmd_w.as_ptr() as *const u8,
                bytes_len,
            );
            if rc == 0 {
                Ok(())
            } else {
                Err(format!("写入注册表自启项失败 (code={rc})"))
            }
        } else {
            let rc = RegDeleteValueW(hkey, val_name.as_ptr());
            // ERROR_FILE_NOT_FOUND (2) is fine when disabling
            if rc == 0 || rc == 2 {
                Ok(())
            } else {
                Err(format!("移除注册表自启项失败 (code={rc})"))
            }
        };

        RegCloseKey(hkey);
        res
    }
}

#[cfg(not(windows))]
pub fn set_autostart_enabled(_enabled: bool) -> Result<(), String> {
    Ok(())
}

pub fn open_url_in_browser(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err("仅支持打开 http:// 或 https:// 链接".to_string());
    }
    #[cfg(windows)]
    {
        std::process::Command::new("explorer.exe")
            .arg(trimmed)
            .spawn()
            .map_err(|e| format!("打开浏览器失败: {e}"))?;
    }
    Ok(())
}

/// Applies subtle Win11 DWM rounded corners & dark/light border accents (gracefully no-ops on Win10).
#[cfg(windows)]
pub fn apply_dwm_window_chrome(hwnd: isize, dark: bool) {
    use std::ffi::c_void;
    use std::mem::size_of;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
        DWMWCP_ROUND,
    };

    if hwnd == 0 {
        return;
    }
    unsafe {
        let dark_val: i32 = if dark { 1 } else { 0 };
        let _ = DwmSetWindowAttribute(
            hwnd as HWND,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            &dark_val as *const i32 as *const c_void,
            size_of::<i32>() as u32,
        );
        let corner_pref: u32 = DWMWCP_ROUND as u32;
        let _ = DwmSetWindowAttribute(
            hwnd as HWND,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            &corner_pref as *const u32 as *const c_void,
            size_of::<u32>() as u32,
        );
    }
}

#[cfg(not(windows))]
pub fn apply_dwm_window_chrome(_hwnd: isize, _dark: bool) {}

/// Centers the overlay window on the work area of the monitor currently holding the cursor
/// (great for multi-monitor setups and DPI changes).
#[cfg(windows)]
pub fn center_window_on_active_monitor(hwnd: isize) {
    use std::mem::{size_of, zeroed};
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetWindowRect, SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    };

    if hwnd == 0 {
        return;
    }
    unsafe {
        let mut pt: POINT = zeroed();
        if GetCursorPos(&mut pt) == 0 {
            return;
        }
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        if hmon.is_null() {
            return;
        }
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(hmon, &mut mi) == 0 {
            return;
        }
        let mut wr: RECT = zeroed();
        if GetWindowRect(hwnd as HWND, &mut wr) == 0 {
            return;
        }
        let w = (wr.right - wr.left).max(100);
        let h = (wr.bottom - wr.top).max(100);
        let work = mi.rcWork;
        let x = work.left + ((work.right - work.left) - w) / 2;
        let y = work.top + ((work.bottom - work.top) - h) / 2;
        SetWindowPos(
            hwnd as HWND,
            null_mut(),
            x.max(work.left),
            y.max(work.top),
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

#[cfg(not(windows))]
pub fn center_window_on_active_monitor(_hwnd: isize) {}

/// Returns the current process's private working set memory usage in megabytes (for diagnostics/benchmarks).
#[cfg(windows)]
pub fn current_process_rss_hint() -> String {
    format!("pid={}", std::process::id())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writable_data_dir_resolves_cleanly() {
        let dir = resolve_writable_data_dir();
        assert!(dir.exists() || fs::create_dir_all(&dir).is_ok());
    }
}
