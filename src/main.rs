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
    if !h.is_null() && h != INVALID_HANDLE_VALUE {
        if is_stderr {
            eprintln!("{text}");
        } else {
            println!("{text}");
        }
        return;
    }

    let attached = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) != 0 };
    if attached {
        if let Ok(mut con) = std::fs::OpenOptions::new().write(true).open("CONOUT$") {
            let _ = writeln!(con, "{text}");
            let _ = con.flush();
            return;
        }
    }

    if let Some(title) = dialog_title_if_no_console {
        clipon_win_lib::platform_win::show_win32_message_box(
            title,
            text,
            0x0000_0040 | 0x0004_0000,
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

fn write_optional_report_file(report: &str) {
    if let Some(idx) = std::env::args().position(|a| a == "--report-file") {
        if let Some(path) = std::env::args().nth(idx + 1) {
            let _ = std::fs::write(path, report);
        }
    }
}

fn main() {
    if std::env::args().any(|a| a == "--self-test") {
        match clipon_win_lib::run_production_self_test() {
            Ok(report) => {
                write_optional_report_file(&report);
                emit_cli_output(&report, false, None);
                std::process::exit(0);
            }
            Err(err) => {
                let msg = format!("SELF_TEST_FAILED: {err}");
                write_optional_report_file(&msg);
                emit_cli_output(&msg, true, None);
                std::process::exit(1);
            }
        }
    }

    if std::env::args().any(|a| a == "--bench-native") {
        match clipon_win_lib::run_native_benchmarks() {
            Ok(report) => {
                write_optional_report_file(&report);
                emit_cli_output(&report, false, Some("clipon. — 性能基准测试"));
                std::process::exit(0);
            }
            Err(err) => {
                let msg = format!("BENCH_FAILED: {err}");
                write_optional_report_file(&msg);
                emit_cli_output(&msg, true, None);
                std::process::exit(1);
            }
        }
    }

    if let Some(idx) = std::env::args().position(|a| a == "--render-qa") {
        let dir = std::env::args()
            .nth(idx + 1)
            .unwrap_or_else(|| "qa-shots".to_string());
        match clipon_win_lib::render_visual_qa_screenshots(std::path::Path::new(&dir)) {
            Ok(msg) => {
                emit_cli_output(&msg, false, None);
                std::process::exit(0);
            }
            Err(err) => {
                emit_cli_output(&format!("RENDER_QA_FAILED: {err}"), true, None);
                std::process::exit(1);
            }
        }
    }

    clipon_win_lib::run();
}
