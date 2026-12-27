//! Wires the controller to the native window and the engine, and runs the message loop.

use std::cell::RefCell;
use std::sync::mpsc::{self, Receiver};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use browser_core::browser::{HISTORY_FILE, HISTORY_STORE};
use browser_core::history::{History, HistoryFile};
use browser_core::store::{self, Loaded};
use browser_core::{Browser, Clock, Ports, Shell};
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, SW_SHOWDEFAULT, ShowWindow, TranslateMessage,
};

use crate::engine::{self, WebEngine};
use crate::events::{EventSink, Msg};
use crate::paths::Paths;
use crate::storage::DiskStorage;
use crate::win::{self, Controls, Win32Shell};

struct App {
    browser: Browser,
    shell: Win32Shell,
    engine: WebEngine,
    storage: DiskStorage,
    controls: Controls,
    rx: Receiver<Msg>,
}

impl App {
    fn ports(&mut self) -> (&mut Browser, Ports<'_>) {
        let App {
            browser,
            shell,
            engine,
            storage,
            ..
        } = self;
        (
            browser,
            Ports {
                shell,
                engine,
                clock: &SystemClock,
                storage,
            },
        )
    }

    fn dispatch(&mut self, msg: Msg) {
        match msg {
            Msg::Core(event) => {
                let (browser, mut ports) = self.ports();
                browser.handle(event, &mut ports);
            }
            Msg::Resized => self.engine.set_bounds(win::content_rect(&self.controls)),
        }
    }
}

/// The system clocks.
#[derive(Debug)]
struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn unix_ms(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
    }
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Drain the queue. A nested call made while a message is being handled (wry pumps messages
/// while it creates a web view) finds the state borrowed and returns; the outer call keeps
/// draining, so nothing is lost and the controller is never re-entered (design R5).
pub fn pump() {
    loop {
        let handled = APP.with(|cell| {
            let Ok(mut guard) = cell.try_borrow_mut() else {
                return false;
            };
            let Some(app) = guard.as_mut() else {
                return false;
            };
            match app.rx.try_recv() {
                Ok(msg) => {
                    app.dispatch(msg);
                    true
                }
                Err(_) => false,
            }
        });
        if !handled {
            break;
        }
    }
}

/// Run the browser until its window closes.
pub fn run() -> anyhow::Result<()> {
    // SAFETY: initializes COM (STA) and OLE for this thread, as WebView2 requires; balanced by
    // `OleUninitialize` below after every COM object has been dropped.
    unsafe { OleInitialize(None)? };
    let result = run_window();
    // SAFETY: matches the successful `OleInitialize` above; `run_window` has dropped everything.
    unsafe { OleUninitialize() };
    result
}

/// Load history, moving an unreadable file aside (DATA-02). Returns the message to show.
fn load_history(paths: &Paths) -> (History, Option<String>) {
    let unix_secs = SystemClock.unix_ms().max(0) as u64 / 1000;
    let Loaded { value, quarantined } =
        store::load_json::<HistoryFile>(&paths.data.join(HISTORY_FILE), unix_secs);
    let message = quarantined.map(|_| store::damaged_message(HISTORY_STORE));
    (History::from_file(value), message)
}

fn run_window() -> anyhow::Result<()> {
    let paths = Paths::discover()?;
    paths.ensure()?;
    let (history, damaged) = load_history(&paths);
    let (tx, rx) = mpsc::channel();
    let controls = win::create_main_window(tx.clone())?;
    win::set_wake_handler(pump);
    // SAFETY: showing our own freshly created top-level window.
    unsafe {
        let _ = ShowWindow(controls.main, SW_SHOWDEFAULT);
    }
    let environment = engine::create_environment(&paths.profile)?;
    let mut engine = WebEngine::new(
        environment,
        controls.main,
        EventSink::new(tx, controls.main),
    );
    let mut shell = Win32Shell::new(controls);
    if let Some(message) = damaged {
        shell.set_status(&message);
    }
    engine.set_bounds(win::content_rect(&controls));
    let mut browser = Browser::new();
    browser.set_history(history);
    let mut app = App {
        browser,
        shell,
        engine,
        storage: DiskStorage::new(paths.data.clone()),
        controls,
        rx,
    };
    {
        let (browser, mut ports) = app.ports();
        browser.start(&mut ports);
    }
    APP.set(Some(app));
    pump();

    let mut msg = MSG::default();
    // SAFETY: the standard message loop on the UI thread; `msg` is a valid out-pointer.
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if win::translate_shortcut(&msg) {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    // Save what is unsaved, then drop every web view before COM is torn down.
    if let Some(mut app) = APP.take() {
        let (browser, mut ports) = app.ports();
        browser.shutdown(&mut ports);
    }
    Ok(())
}
