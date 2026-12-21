#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
fn emit_cli_output(text: &str, is_stderr: bool, dialog_title_if_no_console: Option<&str>) {
    use std::io::Write;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Console::{
        AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
    };

    let std_id = if is_stderr {
        STD_ERROR_HANDLE
    } else {
        STD_OUTPUT_HANDLE
    };
    let h = unsafe { GetStdHandle(std_id) };
    // Redirected pipe/file or debug console subsystem already has a valid stdout/stderr handle
    if !h.is_null() && h != INVALID_HANDLE_VALUE {
        if is_stderr {
            eprintln!("{text}");
        } else {
            println!("{text}");
        }
        return;
    }

    // Release GUI binary (`windows_subsystem = "windows"`) run from interactive cmd.exe / PowerShell:
    // attach parent console and write directly to CONOUT$ so output is visible!
    let attached = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) != 0 };
    if attached {
        if let Ok(mut con) = std::fs::OpenOptions::new().write(true).open("CONOUT$") {
            let _ = writeln!(con, "{text}");
            let _ = con.flush();
            return;
        }
    }

    if let Some(title) = dialog_title_if_no_console {
        clipon_win_lib::compat_win::show_win32_message_box(
            title,
            text,
            0x0000_0040 | 0x0004_0000, // MB_ICONINFORMATION | MB_TOPMOST
        );
    }
}

#[cfg(not(windows))]
fn emit_cli_output(text: &str, is_stderr: bool, _dialog_title_if_no_console: Option<&str>) {
    if is_stderr {
        eprintln!("{text}");
    } else {
        println!("{text}");
    }
}

fn main() {
    if std::env::args().any(|a| a == "--diag-webview2") {
        let report = clipon_win_lib::compat_win::diagnose_webview2_environment();
        let has_report_file = std::env::args()
            .position(|a| a == "--report-file")
            .and_then(|idx| std::env::args().nth(idx + 1))
            .map(|path| {
                let _ = std::fs::write(path, &report);
                true
            })
            .unwrap_or(false);
        let fallback_dialog = if has_report_file {
            None
        } else {
            Some("clipon. — WebView2 环境诊断")
        };
        emit_cli_output(&report, false, fallback_dialog);
        std::process::exit(0);
    }
    if std::env::args().any(|a| a == "--self-test") {
        match clipon_win_lib::run_production_self_test() {
            Ok(report) => {
                if let Some(out_idx) = std::env::args().position(|a| a == "--report-file") {
                    if let Some(path) = std::env::args().nth(out_idx + 1) {
                        let _ = std::fs::write(path, &report);
                    }
                }
                emit_cli_output(&report, false, None);
                std::process::exit(0);
            }
            Err(err) => {
                let msg = format!("SELF_TEST_FAILED: {err}");
                if let Some(out_idx) = std::env::args().position(|a| a == "--report-file") {
                    if let Some(path) = std::env::args().nth(out_idx + 1) {
                        let _ = std::fs::write(path, &msg);
                    }
                }
                emit_cli_output(&msg, true, None);
                std::process::exit(1);
            }
        }
    }
    clipon_win_lib::run()
}
