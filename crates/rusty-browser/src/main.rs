//! Rusty Browser entry point.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    #[cfg(windows)]
    if let Err(error) = rusty_browser::app::run() {
        eprintln!("Rusty Browser failed to start: {error:#}");
        std::process::exit(1);
    }
    #[cfg(not(windows))]
    {
        eprintln!("Rusty Browser runs on Windows only");
        std::process::exit(1);
    }
}
