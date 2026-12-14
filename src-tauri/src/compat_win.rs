use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// Parses a Chromium/Edge version folder name like `"158.0.4370.45"` into a sortable tuple.
/// Non-version folder names (e.g. `"Optimized"` or `"WebView2Runtime"`) return `(0, 0, 0, 0)`.
pub fn parse_version_tuple(name: &str) -> (u32, u32, u32, u32) {
    let mut parts = name.trim().split('.');
    let Some(a) = parts.next().and_then(|s| s.parse::<u32>().ok()) else {
        return (0, 0, 0, 0);
    };
    let b = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    let c = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    let d = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    (a, b, c, d)
}

/// Checks whether `dir` looks like a complete, usable WebView2 / EdgeCore runtime folder.
pub fn is_valid_webview2_runtime_dir(dir: &Path) -> bool {
    dir.join("msedgewebview2.exe").is_file() && dir.join("msedge.dll").is_file()
}

/// Verifies that a directory can be created and written to on disk.
pub fn ensure_writable_dir(dir: &Path) -> bool {
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(".clipon_write_probe");
    match fs::write(&probe, b"ok") {
        Ok(()) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// Picks a guaranteed-writable LOCAL (non-UNC) directory for WebView2's `EBWebView` profile,
/// preferring `%LOCALAPPDATA%` over `%APPDATA%` because enterprise VDI profiles often redirect
/// `%APPDATA%` to an SMB `\\server\share` where Chromium/WebView2 refuses to lock LevelDB files.
pub fn resolve_local_webview2_data_dir() -> PathBuf {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(local_appdata) = env::var("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(local_appdata)
                .join("com.lansolo.clipon.win")
                .join("EBWebView"),
        );
    }
    candidates.push(
        env::temp_dir()
            .join("com.lansolo.clipon.win")
            .join("EBWebView"),
    );
    if let Ok(exe) = env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            candidates.push(exe_dir.join("clipon-data").join("EBWebView"));
        }
    }

    for dir in candidates {
        let is_unc = dir.to_string_lossy().starts_with(r"\\");
        if !is_unc && ensure_writable_dir(&dir) {
            return dir;
        }
    }
    let fallback = env::temp_dir()
        .join("com.lansolo.clipon.win")
        .join("EBWebView");
    let _ = fs::create_dir_all(&fallback);
    fallback
}
/// Picks a guaranteed-writable data directory across restricted corporate / VDI profiles.
pub fn resolve_writable_data_dir(preferred: Option<PathBuf>) -> PathBuf {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(p) = preferred {
        candidates.push(p);
    }
    if let Ok(appdata) = env::var("APPDATA") {
        candidates.push(PathBuf::from(appdata).join("com.lansolo.clipon.win"));
    }
    if let Ok(local_appdata) = env::var("LOCALAPPDATA") {
        candidates.push(PathBuf::from(local_appdata).join("com.lansolo.clipon.win"));
    }
    if let Ok(exe) = env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            candidates.push(exe_dir.join("clipon-data"));
        }
    }
    candidates.push(env::temp_dir().join("com.lansolo.clipon.win"));

    for dir in candidates {
        if ensure_writable_dir(&dir) {
            return dir;
        }
    }
    env::temp_dir().join("com.lansolo.clipon.win")
}

fn push_versioned_subdirs(parent: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    let mut versioned: Vec<((u32, u32, u32, u32), PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() && is_valid_webview2_runtime_dir(&path) {
            let ver = path
                .file_name()
                .and_then(|s| s.to_str())
                .map(parse_version_tuple)
                .unwrap_or((0, 0, 0, 0));
            versioned.push((ver, path));
        }
    }
    // Highest version first
    versioned.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, p) in versioned {
        if !out.contains(&p) {
            out.push(p);
        }
    }
}

/// Scans all local disk locations where `msedgewebview2.exe` + `msedge.dll` may already exist,
/// including portable sidecar folders, `Microsoft\EdgeWebView`, and `Microsoft\EdgeCore`
/// (which comes pre-installed with regular Microsoft Edge browser on enterprise cloud desktops!).
pub fn discover_local_webview2_dirs() -> Vec<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();

    // 1. Portable sidecar folders next to clipon.exe (highest priority for offline portable zip!)
    if let Ok(exe) = env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            for direct in [
                exe_dir.join("WebView2Runtime"),
                exe_dir.join("webview2"),
                exe_dir.join("runtime"),
            ] {
                if is_valid_webview2_runtime_dir(&direct) {
                    candidates.push(direct);
                } else if direct.is_dir() {
                    push_versioned_subdirs(&direct, &mut candidates);
                }
            }
            push_versioned_subdirs(exe_dir, &mut candidates);
        }
    }

    // 2. Microsoft system & per-user roots (EdgeWebView + EdgeCore + Beta/Dev/Canary)
    let mut ms_roots: Vec<PathBuf> = Vec::new();
    for var in ["ProgramFiles(x86)", "ProgramFiles", "ProgramW6432", "LOCALAPPDATA"] {
        if let Ok(val) = env::var(var) {
            let p = PathBuf::from(val).join("Microsoft");
            if !ms_roots.contains(&p) {
                ms_roots.push(p);
            }
        }
    }
    for fixed in [
        r"C:\Program Files (x86)\Microsoft",
        r"C:\Program Files\Microsoft",
        r"D:\Program Files (x86)\Microsoft",
        r"D:\Program Files\Microsoft",
    ] {
        let p = PathBuf::from(fixed);
        if !ms_roots.contains(&p) {
            ms_roots.push(p);
        }
    }

    // Also inspect C:\Users\*\AppData\Local\Microsoft (handles "installed on another user account")
    if let Ok(users) = fs::read_dir(r"C:\Users") {
        for u in users.flatten() {
            let p = u.path().join(r"AppData\Local\Microsoft");
            if p.is_dir() && !ms_roots.contains(&p) {
                ms_roots.push(p);
            }
        }
    }

    let sub_channel_paths = [
        r"EdgeWebView\Application",
        "EdgeCore",
        r"Edge\Application",
        r"Edge Beta\Application",
        r"Edge Dev\Application",
        r"Edge Canary\Application",
    ];

    let mut discovered_ms: Vec<((u32, u32, u32, u32), PathBuf)> = Vec::new();
    for root in &ms_roots {
        for sub in &sub_channel_paths {
            let parent = root.join(sub);
            if !parent.is_dir() {
                continue;
            }
            if is_valid_webview2_runtime_dir(&parent) {
                discovered_ms.push(((0, 0, 0, 1), parent.clone()));
            }
            if let Ok(entries) = fs::read_dir(&parent) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_dir() && is_valid_webview2_runtime_dir(&path) {
                        let ver = path
                            .file_name()
                            .and_then(|s| s.to_str())
                            .map(parse_version_tuple)
                            .unwrap_or((0, 0, 0, 0));
                        discovered_ms.push((ver, path));
                    }
                }
            }
        }
    }

    discovered_ms.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, p) in discovered_ms {
        if !candidates.contains(&p) {
            candidates.push(p);
        }
    }

    // 3. Common Office / Teams bundled Fixed-Version WebView2 directories
    for office_addin_root in [
        r"C:\Program Files\Microsoft Office\root\Office16\ADDINS",
        r"C:\Program Files (x86)\Microsoft Office\root\Office16\ADDINS",
    ] {
        let p = Path::new(office_addin_root);
        if let Ok(entries) = fs::read_dir(p) {
            for e in entries.flatten() {
                push_versioned_subdirs(&e.path(), &mut candidates);
            }
        }
    }

    candidates
}

/// Ensures WebView2 has a writable user-data folder and a working browser runtime BEFORE
/// `tauri::Builder` initializes. Automatically rescues enterprise/VDI machines that have
/// Microsoft Edge (`EdgeCore`) or an unregistered `EdgeWebView` on disk!
pub fn prepare_webview2_runtime() -> Result<String, String> {
    // 1. Support software-rendering fallback flag for broken VDI virtual GPUs
    let disable_gpu = env::args().any(|a| a == "--disable-gpu")
        || env::var("CLIPON_DISABLE_GPU").as_deref() == Ok("1");
    if disable_gpu {
        let existing = env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS").unwrap_or_default();
        if !existing.contains("--disable-gpu") {
            let merged = if existing.trim().is_empty() {
                "--disable-gpu".to_string()
            } else {
                format!("{existing} --disable-gpu")
            };
            env::set_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", merged);
        }
    }

    // 2. Always guarantee a writable, non-UNC local WEBVIEW2_USER_DATA_FOLDER
    if env::var_os("WEBVIEW2_USER_DATA_FOLDER").is_none() {
        let wv_data = resolve_local_webview2_data_dir();
        env::set_var("WEBVIEW2_USER_DATA_FOLDER", &wv_data);
    }

    // 3. Priority check: if a portable `./WebView2Runtime` or `./webview2` folder (or versioned child)
    //    sits next to clipon.exe, bind it first!
    if env::var_os("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER").is_none() {
        if let Ok(exe) = env::current_exe() {
            if let Some(exe_dir) = exe.parent() {
                let mut sidecars = Vec::new();
                for sidecar_name in ["WebView2Runtime", "webview2", "runtime"] {
                    let sidecar = exe_dir.join(sidecar_name);
                    if is_valid_webview2_runtime_dir(&sidecar) {
                        sidecars.push(sidecar);
                    } else if sidecar.is_dir() {
                        push_versioned_subdirs(&sidecar, &mut sidecars);
                    }
                }
                for sc in sidecars {
                    env::set_var("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER", &sc);
                    if let Ok(ver) = tauri::webview_version() {
                        return Ok(ver);
                    }
                }
                env::remove_var("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER");
            }
        }
    }

    // 4. Standard system Evergreen WebView2 check
    if let Ok(ver) = tauri::webview_version() {
        return Ok(ver);
    }

    // 5. Auto-discovery fallback: bind to existing Microsoft Edge `EdgeCore` / unregistered `EdgeWebView`!
    for candidate in discover_local_webview2_dirs() {
        env::set_var("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER", &candidate);
        if let Ok(ver) = tauri::webview_version() {
            return Ok(ver);
        }
    }
    env::remove_var("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER");

    Err("未在系统中找到可用的 WebView2 或 Microsoft Edge (EdgeCore) 渲染组件".to_string())
}

#[cfg(windows)]
fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
pub fn show_win32_message_box(title: &str, message: &str, flags: u32) -> i32 {
    use std::ptr::null_mut;
    use windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW;
    let t = wide_null(title);
    let m = wide_null(message);
    unsafe { MessageBoxW(null_mut(), m.as_ptr(), t.as_ptr(), flags) }
}

#[cfg(not(windows))]
pub fn show_win32_message_box(_title: &str, _message: &str, _flags: u32) -> i32 {
    0
}

/// Interactive Chinese remediation flow when a machine has neither WebView2 nor Microsoft Edge on disk.
/// Returns `true` if online auto-install succeeded and startup can immediately proceed!
#[cfg(windows)]
pub fn prompt_and_try_install_webview2() -> bool {
    use std::process::Command;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDNO, IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_TOPMOST,
        MB_YESNOCANCEL,
    };

    let msg = "当前电脑未检测到 Microsoft Edge WebView2 运行时（且未找到可复用的 EdgeCore 内核）。\n\n\
请选择解决方式：\n\
• 点击【是】：立即联网自动下载并安装微软官方 WebView2 运行时（约 1.8 MB，支持普通账户免管理员安装），安装完成后自动启动 clipon.\n\
• 点击【否】：如果是【企业内网 / 离线云桌面】，请打开下载页获取离线全内置版（clipon-win-x64-offline-portable.zip，解压即用，无需安装、无需联网），或将任意含 msedgewebview2.exe 的文件夹放入本程序同级 WebView2Runtime 目录。\n\
• 点击【取消】：退出程序。";

    let choice = show_win32_message_box(
        "clipon. — 运行环境兼容性引导",
        msg,
        MB_YESNOCANCEL | MB_ICONWARNING | MB_TOPMOST,
    );

    if choice == IDYES {
        let installer_path = env::temp_dir().join("MicrosoftEdgeWebview2Setup.exe");
        let ps_script = format!(
            "[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12; \
             Invoke-WebRequest -Uri 'https://go.microsoft.com/fwlink/p/?LinkId=2124703' -OutFile '{}' -UseBasicParsing",
            installer_path.display()
        );

        let dl_ok = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
                &ps_script,
            ])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);

        if !dl_ok || !installer_path.is_file() {
            show_win32_message_box(
                "clipon. — 无法连接外网下载",
                "自动下载失败（当前可能处于企业内网或离线云桌面环境）。\n\n\
请使用以下任一离线方式免安装运行：\n\
1. 下载 GitHub Release 中的离线全内置包：clipon-win-x64-offline-portable.zip（解压后直接双击 clipon.exe 即可，无需管理员权限）；\n\
2. 或从任意装有 Edge 的电脑复制 EdgeCore\\<版本号> 目录到本程序旁并重命名为 WebView2Runtime。",
                MB_OK | MB_ICONERROR | MB_TOPMOST,
            );
            return false;
        }

        let _ = Command::new(&installer_path).status();
        let _ = fs::remove_file(&installer_path);

        if prepare_webview2_runtime().is_ok() {
            return true;
        }

        show_win32_message_box(
            "clipon. — 安装未完成",
            "WebView2 运行时安装未完成或需要重新登录当前 Windows 账户后生效。\n若无管理员权限，推荐使用离线全内置版 clipon-win-x64-offline-portable.zip。",
            MB_OK | MB_ICONINFORMATION | MB_TOPMOST,
        );
        false
    } else if choice == IDNO {
        let _ = Command::new("explorer.exe")
            .arg("https://github.com/yunlongz/clipon-win/releases")
            .spawn();
        false
    } else {
        false
    }
}

#[cfg(not(windows))]
pub fn prompt_and_try_install_webview2() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_tuple_parses_and_sorts_descending() {
        let mut vers = vec![
            parse_version_tuple("Optimized"),
            parse_version_tuple("120.0.2210.91"),
            parse_version_tuple("158.0.4370.61"),
            parse_version_tuple("158.0.4370.45"),
        ];
        vers.sort_by(|a, b| b.cmp(a));
        assert_eq!(vers[0], (158, 0, 4370, 61));
        assert_eq!(vers[1], (158, 0, 4370, 45));
        assert_eq!(vers[2], (120, 0, 2210, 91));
        assert_eq!(vers[3], (0, 0, 0, 0));
    }

    #[test]
    fn writable_data_dir_resolves_cleanly() {
        let dir = resolve_writable_data_dir(None);
        assert!(dir.exists());
    }

    #[test]
    fn discovers_local_edgecore_or_webview2_on_host() {
        let dirs = discover_local_webview2_dirs();
        assert!(
            !dirs.is_empty(),
            "Expected at least one local EdgeCore or EdgeWebView directory on Windows host"
        );
        assert!(is_valid_webview2_runtime_dir(&dirs[0]));
    }
}
