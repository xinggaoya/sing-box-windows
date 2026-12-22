// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

fn main() {
    if let Some(exit_code) = app_lib::run_special_mode_if_requested() {
        std::process::exit(exit_code);
    }
    app_lib::run();
}
