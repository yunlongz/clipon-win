#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if std::env::args().any(|a| a == "--self-test") {
        match clipon_win_lib::run_production_self_test() {
            Ok(report) => {
                if let Some(out_idx) = std::env::args().position(|a| a == "--report-file") {
                    if let Some(path) = std::env::args().nth(out_idx + 1) {
                        let _ = std::fs::write(path, &report);
                    }
                }
                println!("{report}");
                std::process::exit(0);
            }
            Err(err) => {
                if let Some(out_idx) = std::env::args().position(|a| a == "--report-file") {
                    if let Some(path) = std::env::args().nth(out_idx + 1) {
                        let _ = std::fs::write(path, format!("SELF_TEST_FAILED: {err}"));
                    }
                }
                eprintln!("SELF_TEST_FAILED: {err}");
                std::process::exit(1);
            }
        }
    }
    clipon_win_lib::run()
}

