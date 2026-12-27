//! End-to-end tests against the real WebView2 engine, in a hidden window (`harness = false`).
//!
//! Each scenario prints `test <REQ-ID> <name> ... ok` or `... FAILED`, and the process exits
//! non-zero when any scenario failed.

#[cfg(windows)]
fn main() {
    windows_only::run();
}

#[cfg(not(windows))]
fn main() {
    println!("engine tests need Windows and WebView2");
}

#[cfg(windows)]
mod windows_only {
    use std::path::Path;
    use std::sync::mpsc;

    use browser_core::{Engine, ViewId, ViewKind};
    use rusty_browser::engine::{self, WebEngine};
    use rusty_browser::events::EventSink;
    use rusty_browser::win;
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Environment7;
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
    use windows_core::{Interface, PWSTR};

    type Outcome = Result<(), String>;
    type Scenario = (&'static str, fn() -> Outcome);

    pub fn run() {
        // SAFETY: COM/OLE for this test thread, balanced below.
        unsafe { OleInitialize(None).expect("OleInitialize") };
        let scenarios: [Scenario; 2] = [
            (
                "MEM-01 tab views share one environment and one browser process",
                mem_01,
            ),
            (
                "SESS-01 the profile folder holds browsing data and survives engine shutdown",
                sess_01,
            ),
        ];
        let mut failed = 0;
        for (name, scenario) in scenarios {
            match scenario() {
                Ok(()) => println!("test {name} ... ok"),
                Err(why) => {
                    failed += 1;
                    println!("test {name} ... FAILED\n    {why}");
                }
            }
        }
        // SAFETY: matches OleInitialize; every COM object above has been dropped.
        unsafe { OleUninitialize() };
        println!(
            "\ntest result: {}. {} failed",
            if failed == 0 { "ok" } else { "FAILED" },
            failed
        );
        if failed > 0 {
            std::process::exit(1);
        }
    }

    fn engine_in(profile: &Path) -> Result<WebEngine, String> {
        let (tx, _rx) = mpsc::channel();
        let controls = win::create_main_window(tx.clone()).map_err(|e| e.to_string())?;
        let environment = engine::create_environment(profile).map_err(|e| e.to_string())?;
        Ok(WebEngine::new(
            environment,
            controls.main,
            EventSink::new(tx, controls.main),
        ))
    }

    fn user_data_folder(engine: &WebEngine) -> Result<String, String> {
        let env7 = engine
            .environment()
            .cast::<ICoreWebView2Environment7>()
            .map_err(|e| e.to_string())?;
        let mut folder = PWSTR::null();
        // SAFETY: `folder` is a valid out-pointer; ownership of the string passes to take_pwstr.
        unsafe { env7.UserDataFolder(&mut folder) }.map_err(|e| e.to_string())?;
        Ok(webview2_com::take_pwstr(folder))
    }

    fn mem_01() -> Outcome {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let mut engine = engine_in(dir.path())?;
        engine.create(ViewId(1), ViewKind::Tab, "about:blank");
        engine.create(ViewId(2), ViewKind::Tab, "about:blank");
        let first = engine
            .browser_process_id(ViewId(1))
            .ok_or("first view has no browser process")?;
        let second = engine
            .browser_process_id(ViewId(2))
            .ok_or("second view has no browser process")?;
        if first == 0 || first != second {
            return Err(format!("browser processes differ: {first} vs {second}"));
        }
        let folder = user_data_folder(&engine)?;
        if !Path::new(&folder).starts_with(dir.path()) {
            return Err(format!(
                "user data folder {folder} is not the profile {}",
                dir.path().display()
            ));
        }
        Ok(())
    }

    fn sess_01() -> Outcome {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let profile = dir.path().join("Profile");
        {
            let mut engine = engine_in(&profile)?;
            engine.create(ViewId(1), ViewKind::Tab, "about:blank");
        }
        let data = profile.join("EBWebView");
        let entries = std::fs::read_dir(&data)
            .map_err(|e| format!("{}: {e}", data.display()))?
            .count();
        if entries == 0 {
            return Err(format!("{} is empty after shutdown", data.display()));
        }
        Ok(())
    }
}
