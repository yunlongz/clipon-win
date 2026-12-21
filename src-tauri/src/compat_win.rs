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

/// Returns the architecture-matched `EBWebView/<arch>/EmbeddedBrowserWebView.dll` relative path
/// required by Microsoft's `WebView2LoaderStatic.lib`.
pub fn expected_embedded_webview_dll_rel() -> &'static str {
    #[cfg(target_arch = "x86_64")]
    {
        r"EBWebView\x64\EmbeddedBrowserWebView.dll"
    }
    #[cfg(target_arch = "x86")]
    {
        r"EBWebView\x86\EmbeddedBrowserWebView.dll"
    }
    #[cfg(target_arch = "aarch64")]
    {
        r"EBWebView\arm64\EmbeddedBrowserWebView.dll"
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64")))]
    {
        r"EBWebView\x64\EmbeddedBrowserWebView.dll"
    }
}

/// Checks whether `dir` is a complete, arch-matched WebView2 / EdgeCore runtime folder.
/// Note: Regular `Edge\Application\<ver>` only ships `msedge.exe` (which fails
/// `CreateCoreWebView2EnvironmentWithOptions` with `0x80070032 ERROR_NOT_SUPPORTED`), so
/// `msedgewebview2.exe`, `msedge.dll`, and arch-matched `EmbeddedBrowserWebView.dll` are all required.
pub fn is_valid_webview2_runtime_dir(dir: &Path) -> bool {
    dir.join("msedgewebview2.exe").is_file()
        && dir.join("msedge.dll").is_file()
        && dir.join(expected_embedded_webview_dll_rel()).is_file()
}

/// Detects whether `clipon.exe` was double-clicked directly inside a Windows Explorer / 7-Zip / WinRAR
/// ZIP preview temp folder (where only `clipon.exe` is extracted without `WebView2Runtime`).
/// Matches actual archive preview directory segments inside a user Temp directory to avoid false positives
/// on legitimate paths like `D:\temp\7zoly\tools\clipon.exe`.
pub fn looks_like_unextracted_zip_path(exe_path: &Path) -> bool {
    let lower = exe_path.to_string_lossy().to_lowercase();
    let in_user_temp = lower.contains(r"\appdata\local\temp\") || {
        let sys_temp = env::temp_dir().to_string_lossy().to_lowercase();
        !sys_temp.is_empty() && lower.starts_with(&sys_temp)
    };
    if !in_user_temp {
        return false;
    }

    for comp in exe_path.components() {
        let seg = comp.as_os_str().to_string_lossy().to_lowercase();
        // Windows Explorer zip preview: Temp1_archive.zip / Temp2_archive.zip
        if seg.starts_with("temp")
            && seg.ends_with(".zip")
            && seg[4..]
                .split_once('_')
                .map(|(digits, _)| !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()))
                .unwrap_or(false)
        {
            return true;
        }
        // 7-Zip preview temp dir: 7zO<hex>.tmp (or 7zE<hex>.tmp)
        if (seg.starts_with("7zo") || seg.starts_with("7ze")) && seg.len() >= 7 {
            let rest = seg[3..].trim_end_matches(".tmp");
            if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_hexdigit()) {
                return true;
            }
        }
        // WinRAR preview temp dir: Rar$EXa1234.5678 / Rar$DIa...
        if seg.starts_with("rar$") {
            return true;
        }
    }
    false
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

fn push_versioned_subdirs(parent: &Path, max_depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    let mut versioned: Vec<((u32, u32, u32, u32), PathBuf)> = Vec::new();
    let mut nested_dirs: Vec<PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if is_valid_webview2_runtime_dir(&path) {
            let ver = path
                .file_name()
                .and_then(|s| s.to_str())
                .map(parse_version_tuple)
                .unwrap_or((0, 0, 0, 0));
            versioned.push((ver, path));
        } else if max_depth > 1 {
            nested_dirs.push(path);
        }
    }
    // Highest version first
    versioned.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, p) in versioned {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    for sub in nested_dirs {
        push_versioned_subdirs(&sub, max_depth - 1, out);
    }
}

#[cfg(windows)]
fn read_registry_string(root: windows_sys::Win32::System::Registry::HKEY, subkey: &str, value_name: &str) -> Option<String> {
    use std::ptr::null_mut;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, KEY_READ, REG_EXPAND_SZ, REG_SZ,
    };

    let sub_w = wide_null(subkey);
    let val_w = wide_null(value_name);
    unsafe {
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(root, sub_w.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return None;
        }
        let mut reg_type: u32 = 0;
        let mut byte_len: u32 = 0;
        let status = RegQueryValueExW(
            hkey,
            val_w.as_ptr(),
            null_mut(),
            &mut reg_type,
            null_mut(),
            &mut byte_len,
        );
        if status != 0 || byte_len == 0 || (reg_type != REG_SZ && reg_type != REG_EXPAND_SZ) {
            RegCloseKey(hkey);
            return None;
        }
        let mut buf = vec![0u16; (byte_len as usize / 2) + 1];
        let mut actual_bytes = (buf.len() * 2) as u32;
        let ok = RegQueryValueExW(
            hkey,
            val_w.as_ptr(),
            null_mut(),
            &mut reg_type,
            buf.as_mut_ptr() as *mut u8,
            &mut actual_bytes,
        );
        RegCloseKey(hkey);
        if ok != 0 {
            return None;
        }
        let u16_len = (actual_bytes as usize / 2).min(buf.len());
        let nul = buf[..u16_len].iter().position(|&c| c == 0).unwrap_or(u16_len);
        let s = String::from_utf16_lossy(&buf[..nul]).trim().to_string();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }
}

#[cfg(windows)]
fn discover_registry_webview2_parents() -> Vec<(u8, PathBuf)> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

    // EdgeUpdate Client GUIDs with explicit channel priority:
    // Dedicated Evergreen WebView2 Runtime (5) > Edge Beta (3) > Edge Dev (2) > Edge Canary (1)
    let client_guids: [(&str, u8); 4] = [
        ("{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}", 5),
        ("{2CD8A007-E189-409D-A2C8-9AF4EF3C72AA}", 3),
        ("{0D50BFEC-CD6A-4F9A-964C-C7416E3ACB10}", 2),
        ("{65C35B14-6C1D-4122-AC46-7148CC9D6497}", 1),
    ];
    let prefixes = [
        r"SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\",
        r"SOFTWARE\Microsoft\EdgeUpdate\Clients\",
    ];

    let mut parents: Vec<(u8, PathBuf)> = Vec::new();
    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        for prefix in prefixes {
            for (guid, priority) in client_guids {
                let key = format!("{prefix}{guid}");
                if let Some(loc) = read_registry_string(root, &key, "location") {
                    let p = PathBuf::from(&loc);
                    if p.is_dir() && !parents.iter().any(|(_, existing)| existing == &p) {
                        parents.push((priority, p));
                    }
                }
            }
        }
    }
    parents
}

#[cfg(not(windows))]
fn discover_registry_webview2_parents() -> Vec<(u8, PathBuf)> {
    Vec::new()
}

/// Scans local sidecar folders, Windows Registry EdgeUpdate paths, and Microsoft system/user roots
/// for arch-matched WebView2 / EdgeCore runtimes.
pub fn discover_local_webview2_dirs() -> Vec<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();

    // 1. Portable sidecar folders next to clipon.exe (highest priority for offline portable zip!)
    //    Supports direct `./WebView2Runtime`, `./WebView2Runtime/<ver>`, and Microsoft's official
    //    `./WebView2Runtime/Microsoft.WebView2.FixedVersionRuntime.<ver>.x64` nested extraction!
    if let Ok(exe) = env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            for direct in [
                exe_dir.join("WebView2Runtime"),
                exe_dir.join("webview2"),
                exe_dir.join("runtime"),
            ] {
                if is_valid_webview2_runtime_dir(&direct) {
                    if !candidates.contains(&direct) {
                        candidates.push(direct);
                    }
                } else if direct.is_dir() {
                    push_versioned_subdirs(&direct, 2, &mut candidates);
                }
            }
            push_versioned_subdirs(exe_dir, 1, &mut candidates);
        }
    }

    // 2. Registry-registered EdgeWebView / Beta / Dev / Canary locations (handles non-C: custom installs!)
    // Tuple: (channel_priority, version_tuple, path) — channel priority ALWAYS wins over raw version number
    // so dedicated EdgeWebView\Application (5) > EdgeCore (4) > Beta (3) > Dev (2) > Canary (1).
    let mut discovered_ms: Vec<(u8, (u32, u32, u32, u32), PathBuf)> = Vec::new();
    for (priority, reg_parent) in discover_registry_webview2_parents() {
        if is_valid_webview2_runtime_dir(&reg_parent) {
            discovered_ms.push((priority, (0, 0, 0, 2), reg_parent.clone()));
        }
        if let Ok(entries) = fs::read_dir(&reg_parent) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() && is_valid_webview2_runtime_dir(&path) {
                    let ver = path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .map(parse_version_tuple)
                        .unwrap_or((0, 0, 0, 0));
                    discovered_ms.push((priority, ver, path));
                }
            }
        }
    }

    // 3. Microsoft system & per-user roots (EdgeWebView + EdgeCore + Beta/Dev/Canary)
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
        r"E:\Program Files (x86)\Microsoft",
        r"E:\Program Files\Microsoft",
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

    // Explicit channel priority: EdgeWebView (5) > EdgeCore (4) > Beta (3) > Dev (2) > Canary (1)
    // Never scan Stable Edge\Application (fails CreateCoreWebView2Environment with 0x80070032).
    let sub_channel_paths: [(&str, u8); 5] = [
        (r"EdgeWebView\Application", 5),
        ("EdgeCore", 4),
        (r"Edge Beta\Application", 3),
        (r"Edge Dev\Application", 2),
        (r"Edge Canary\Application", 1),
    ];

    for root in &ms_roots {
        for (sub, priority) in sub_channel_paths {
            let parent = root.join(sub);
            if !parent.is_dir() {
                continue;
            }
            if is_valid_webview2_runtime_dir(&parent) {
                discovered_ms.push((priority, (0, 0, 0, 1), parent.clone()));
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
                        discovered_ms.push((priority, ver, path));
                    }
                }
            }
        }
    }

    discovered_ms.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    for (_, _, p) in discovered_ms {
        if !candidates.contains(&p) {
            candidates.push(p);
        }
    }

    // 4. Common Office / Teams bundled Fixed-Version WebView2 directories
    for office_addin_root in [
        r"C:\Program Files\Microsoft Office\root\Office16\ADDINS",
        r"C:\Program Files (x86)\Microsoft Office\root\Office16\ADDINS",
    ] {
        let p = Path::new(office_addin_root);
        if let Ok(entries) = fs::read_dir(p) {
            for e in entries.flatten() {
                push_versioned_subdirs(&e.path(), 2, &mut candidates);
            }
        }
    }

    candidates
}

/// Runs a non-destructive WebView2 diagnostic report (used by `--diag-webview2` CLI flag and error dialogs).
pub fn diagnose_webview2_environment() -> String {
    let mut lines = Vec::new();
    let exe_path = env::current_exe().ok();
    lines.push(format!(
        "exe: {}",
        exe_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "<unknown>".to_string())
    ));
    if let Some(ref p) = exe_path {
        if looks_like_unextracted_zip_path(p) {
            lines.push("warning: 检测到程序疑似从压缩包预览临时目录直接双击运行（未完整解压 WebView2Runtime）".to_string());
        }
    }
    lines.push(format!(
        "env WEBVIEW2_BROWSER_EXECUTABLE_FOLDER: {:?}",
        env::var("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER").ok()
    ));
    lines.push(format!(
        "data_dir: {}",
        resolve_local_webview2_data_dir().display()
    ));
    match tauri::webview_version() {
        Ok(ver) => lines.push(format!("system tauri::webview_version(): OK ({ver})")),
        Err(e) => lines.push(format!("system tauri::webview_version(): ERR ({e})")),
    }
    let dirs = discover_local_webview2_dirs();
    lines.push(format!("discovered local runtime candidates: {}", dirs.len()));
    for (idx, d) in dirs.iter().take(6).enumerate() {
        lines.push(format!("  [{idx}] {}", d.display()));
    }
    lines.join("\n")
}

/// Ensures WebView2 has a writable user-data folder and a working browser runtime BEFORE
/// `tauri::Builder` initializes. Automatically rescues enterprise/VDI machines that have
/// Microsoft Edge (`EdgeCore`), sidecar `WebView2Runtime`, or an unregistered `EdgeWebView` on disk!
pub fn prepare_webview2_runtime() -> Result<String, String> {
    let mut diag_notes: Vec<String> = Vec::new();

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

    let unextracted_zip = env::current_exe()
        .map(|p| looks_like_unextracted_zip_path(&p))
        .unwrap_or(false);
    if unextracted_zip {
        diag_notes.push("检测到程序在压缩包临时预览目录中启动（请先将完整 zip 解压到本地文件夹）".to_string());
    }

    // 3. Priority check: if a portable `./WebView2Runtime` or `./webview2` folder (or nested fixed runtime)
    //    sits next to clipon.exe, bind it first!
    let user_preconfigured_env = env::var_os("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER").is_some();
    if !user_preconfigured_env {
        if let Ok(exe) = env::current_exe() {
            if let Some(exe_dir) = exe.parent() {
                let mut sidecars = Vec::new();
                for sidecar_name in ["WebView2Runtime", "webview2", "runtime"] {
                    let sidecar = exe_dir.join(sidecar_name);
                    if is_valid_webview2_runtime_dir(&sidecar) {
                        sidecars.push(sidecar);
                    } else if sidecar.is_dir() {
                        push_versioned_subdirs(&sidecar, 2, &mut sidecars);
                    }
                }
                for sc in sidecars {
                    env::set_var("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER", &sc);
                    match tauri::webview_version() {
                        Ok(ver) => return Ok(ver),
                        Err(err) => diag_notes.push(format!("sidecar {} -> {err}", sc.display())),
                    }
                }
                env::remove_var("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER");
            }
        }
    }

    // 4. Standard system Evergreen WebView2 check (or user-provided WEBVIEW2_BROWSER_EXECUTABLE_FOLDER)
    match tauri::webview_version() {
        Ok(ver) => return Ok(ver),
        Err(err) => diag_notes.push(format!("system Evergreen -> {err}")),
    }

    // 5. Auto-discovery fallback: bind to existing EdgeWebView / EdgeCore / Beta / Dev / Canary!
    let discovered = discover_local_webview2_dirs();
    if discovered.is_empty() {
        diag_notes.push("全盘未发现含 msedgewebview2.exe + x64 EmbeddedBrowserWebView.dll 的目录".to_string());
    }
    for candidate in discovered {
        env::set_var("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER", &candidate);
        match tauri::webview_version() {
            Ok(ver) => return Ok(ver),
            Err(err) => diag_notes.push(format!("{} -> {err}", candidate.display())),
        }
    }
    if !user_preconfigured_env {
        env::remove_var("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER");
    }

    let summary = diag_notes
        .into_iter()
        .take(4)
        .collect::<Vec<_>>()
        .join("\n• ");
    Err(summary)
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
pub fn prompt_and_try_install_webview2(diag_summary: &str) -> bool {
    use std::process::Command;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDNO, IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_TOPMOST,
        MB_YESNOCANCEL,
    };

    let diag_block = if diag_summary.trim().is_empty() {
        String::new()
    } else {
        format!("\n\n【探测诊断】\n• {diag_summary}")
    };

    let msg = format!(
        "当前电脑未检测到可用的 Microsoft Edge WebView2 运行时（且未找到可复用的 EdgeCore 内核）。{diag_block}\n\n\
请选择解决方式：\n\
• 点击【是】：立即联网自动下载并安装微软官方 WebView2 运行时（约 1.8 MB，支持普通账户免管理员安装），安装完成后自动启动 clipon.\n\
• 点击【否】：如果是【企业内网 / 离线云桌面】，请打开下载页获取离线全内置版（clipon-win-x64-offline-portable.zip，务必完整解压后再双击 clipon.exe，无需安装、无需联网），或将含 msedgewebview2.exe 的目录放入同级 WebView2Runtime 文件夹。\n\
• 点击【取消】：退出程序。"
    );

    let choice = show_win32_message_box(
        "clipon. — 运行环境兼容性引导",
        &msg,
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
1. 下载 GitHub Release 中的离线全内置包：clipon-win-x64-offline-portable.zip（完整解压后直接双击 clipon.exe 即可，无需管理员权限）；\n\
2. 或从任意装有 Edge 的电脑复制 EdgeWebView\\Application\\<版本号> 目录到本程序旁并重命名为 WebView2Runtime。",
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
pub fn prompt_and_try_install_webview2(_diag_summary: &str) -> bool {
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
    fn detects_unextracted_zip_temp_paths() {
        assert!(looks_like_unextracted_zip_path(Path::new(
            r"C:\Users\alice\AppData\Local\Temp\Temp1_clipon-win-x64-offline-portable.zip\clipon.exe"
        )));
        assert!(looks_like_unextracted_zip_path(Path::new(
            r"C:\Users\alice\AppData\Local\Temp\7zO123456.tmp\clipon.exe"
        )));
        assert!(looks_like_unextracted_zip_path(Path::new(
            r"C:\Users\alice\AppData\Local\Temp\Rar$EXa1234.5678\clipon.exe"
        )));
        // Legitimate user paths that happen to contain "temp\7zo..." must NOT false-positive!
        assert!(!looks_like_unextracted_zip_path(Path::new(
            r"D:\temp\7zoly\tools\clipon.exe"
        )));
        assert!(!looks_like_unextracted_zip_path(Path::new(
            r"D:\Tools\clipon-win-offline\clipon.exe"
        )));
    }

    #[test]
    fn rejects_incomplete_runtime_dir_without_embedded_webview_dll() {
        let dir = std::env::temp_dir().join(format!("clipon_wv_check_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("msedgewebview2.exe"), b"stub").unwrap();
        fs::write(dir.join("msedge.dll"), b"stub").unwrap();
        assert!(!is_valid_webview2_runtime_dir(&dir));

        let dll_path = dir.join(expected_embedded_webview_dll_rel());
        fs::create_dir_all(dll_path.parent().unwrap()).unwrap();
        fs::write(&dll_path, b"stub").unwrap();
        assert!(is_valid_webview2_runtime_dir(&dir));

        let _ = fs::remove_dir_all(&dir);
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
