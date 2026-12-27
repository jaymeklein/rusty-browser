//! Wires the controller to the native window and the engine, and runs the message loop.

use std::cell::RefCell;
use std::sync::mpsc::{self, Receiver};

use std::time::Instant;

use browser_core::{Browser, Clock, Ports};
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, SW_SHOWDEFAULT, ShowWindow, TranslateMessage,
};

use crate::engine::{self, WebEngine};
use crate::events::{EventSink, Msg};
use crate::paths::Paths;
use crate::win::{self, Controls, Win32Shell};

struct App {
    browser: Browser,
    shell: Win32Shell,
    engine: WebEngine,
    controls: Controls,
    rx: Receiver<Msg>,
}

impl App {
    fn dispatch(&mut self, msg: Msg) {
        let App {
            browser,
            shell,
            engine,
            controls,
            ..
        } = self;
        match msg {
            Msg::Core(event) => browser.handle(
                event,
                &mut Ports {
                    shell,
                    engine,
                    clock: &SystemClock,
                },
            ),
            Msg::Resized => engine.set_bounds(win::content_rect(controls)),
        }
    }
}

/// The monotonic clock.
#[derive(Debug)]
struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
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

fn run_window() -> anyhow::Result<()> {
    let paths = Paths::discover()?;
    paths.ensure()?;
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
    engine.set_bounds(win::content_rect(&controls));
    let mut shell = Win32Shell::new(controls);
    let mut browser = Browser::new();
    browser.start(&mut Ports {
        shell: &mut shell,
        engine: &mut engine,
        clock: &SystemClock,
    });
    APP.set(Some(App {
        browser,
        shell,
        engine,
        controls,
        rx,
    }));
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
    // Drop every web view before COM is torn down.
    APP.take();
    Ok(())
}
