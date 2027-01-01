//! Wires the controller to the native window and the engine, and runs the message loop.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use browser_core::adblock;
use browser_core::bookmarks::{Bookmarks, BookmarksFile};
use browser_core::browser::StoreId;
use browser_core::history::{History, HistoryFile};
use browser_core::settings::Settings;
use browser_core::store::{self, Loaded};
use browser_core::{Browser, Clock, Ports, Shell};
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows::Win32::System::Threading::{GetStartupInfoW, STARTF_USESHOWWINDOW, STARTUPINFOW};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SWP_SHOWWINDOW, SW_SHOWMINNOACTIVE, SetWindowPos, ShowWindow, TranslateMessage,
};

use crate::engine::profile::Profile;
use crate::engine::{self, WebEngine};
use crate::events::{EventSink, Msg};
use crate::jobs::WorkerJobs;
use crate::net::UreqDownloader;
use crate::paths::Paths;
use crate::storage::DiskStorage;
use crate::win::{self, Controls, Win32Shell};

struct App {
    browser: Browser,
    shell: Win32Shell,
    engine: WebEngine,
    storage: DiskStorage,
    profile: Profile,
    jobs: WorkerJobs,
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
            profile,
            jobs,
            ..
        } = self;
        (
            browser,
            Ports {
                shell,
                engine,
                clock: &SystemClock,
                storage,
                profile,
                jobs,
            },
        )
    }

    fn dispatch(&mut self, msg: Msg) {
        match msg {
            Msg::Core(event) => {
                // A filter-list job builds and drops whole engines on its thread; give the freed
                // heap back to the system once its result is in (Goals: the shell's 30 MB).
                let compact = matches!(
                    event,
                    browser_core::AppEvent::Job(
                        browser_core::JobResult::FilterEngine(_)
                            | browser_core::JobResult::Companion(_)
                    )
                );
                let (browser, mut ports) = self.ports();
                browser.handle(event, &mut ports);
                if compact {
                    win::compact_heap();
                }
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

    fn local_day(&self, unix_ms: i64) -> i64 {
        use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
        let mut tz = TIME_ZONE_INFORMATION::default();
        // SAFETY: a correctly sized out-struct. UTC = local + bias, in minutes; 2 is
        // TIME_ZONE_ID_DAYLIGHT, when the daylight bias applies.
        let id = unsafe { GetTimeZoneInformation(&mut tz) };
        let extra = if id == 2 {
            tz.DaylightBias
        } else {
            tz.StandardBias
        };
        browser_core::stats::local_day(unix_ms, -i64::from(tz.Bias + extra))
    }

    fn roll(&self) -> f64 {
        // 53 random bits make a uniform number in [0, 1).
        getrandom::u64().map_or(0.0, |r| (r >> 11) as f64 / (1u64 << 53) as f64)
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

/// The stores read at startup, and the DATA-02 messages for any that were reset.
struct Stores {
    history: History,
    bookmarks: Bookmarks,
    settings: Settings,
    vault: browser_core::noise::Vault,
    stats: browser_core::stats::Stats,
    damaged: Vec<String>,
}

/// Load every store, moving unreadable files aside (DATA-02).
fn load_stores(paths: &Paths) -> Stores {
    let unix_secs = SystemClock.unix_ms().max(0) as u64 / 1000;
    let mut damaged = Vec::new();
    let history: HistoryFile = load(paths, StoreId::History, unix_secs, &mut damaged);
    let bookmarks: BookmarksFile = load(paths, StoreId::Bookmarks, unix_secs, &mut damaged);
    let settings: Settings = load(paths, StoreId::Settings, unix_secs, &mut damaged);
    let vault = load(paths, StoreId::Vault, unix_secs, &mut damaged);
    let stats = load(paths, StoreId::Stats, unix_secs, &mut damaged);
    Stores {
        history: History::from_file(history),
        bookmarks: Bookmarks::from_file(bookmarks),
        settings: settings.sanitized(),
        vault,
        stats,
        damaged,
    }
}

/// One store's file. A file that is not this store's JSON is moved aside, never overwritten.
fn load<T: serde::de::DeserializeOwned + Default>(
    paths: &Paths,
    id: StoreId,
    unix_secs: u64,
    damaged: &mut Vec<String>,
) -> T {
    let Loaded { value, quarantined } =
        store::load_json::<T>(&paths.data.join(id.file()), unix_secs);
    if quarantined.is_some() {
        damaged.push(store::damaged_message(id.name()));
    }
    value
}

/// The engine's request handler consults the controller's ad blocker (ADB-01).
fn app_engine_blocker(engine: &mut WebEngine, browser: &Browser) {
    engine.set_blocker(browser.blocker());
}

fn run_window() -> anyhow::Result<()> {
    let paths = Paths::discover()?;
    paths.ensure()?;
    crate::log::init(&paths.logs);
    let stores = load_stores(&paths);
    let (tx, rx) = mpsc::channel();
    let controls = win::create_main_window(tx.clone())?;
    win::set_wake_handler(pump);
    // Show without activating so launching the browser does not steal focus from
    // the app the user is currently using (e.g. a fullscreen game). Honour a
    // launcher that asked for a minimized start (as the memory check does); for any
    // other launch a first ShowWindow call would follow STARTUPINFO (often
    // SW_SHOWNORMAL, which activates), so show with SetWindowPos and SWP_NOACTIVATE.
    // SAFETY: reads startup info and shows our own freshly created top-level window.
    unsafe {
        let mut si = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            ..Default::default()
        };
        GetStartupInfoW(&mut si);
        // 2 SW_SHOWMINIMIZED, 6 SW_MINIMIZE, 7 SW_SHOWMINNOACTIVE.
        let minimized = (si.dwFlags.0 & STARTF_USESHOWWINDOW.0) != 0
            && matches!(u32::from(si.wShowWindow), 2 | 6 | 7);
        if minimized {
            let _ = ShowWindow(controls.main, SW_SHOWMINNOACTIVE);
        } else {
            let _ = SetWindowPos(
                controls.main,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }
    let environment = engine::create_environment(&paths.profile)?;
    let sink = EventSink::new(tx, controls.main);
    let noise_sink = sink.clone();
    let mut engine = WebEngine::new(environment, controls.main, sink.clone());
    // Collected ads reach the controller through the loopback channel (NOISE-01, NOISE-04).
    let channel = crate::noise_server::start(&paths.data, noise_sink.clone())
        .inspect_err(|e| tracing::warn!("ad noise channel unavailable: {e}"))
        .ok();
    // Revisits run in their own profile behind the Rusty proxy, which refuses every local
    // address but the channel's own, so the companion's posts still arrive (NOISE-20, Q28).
    let mut policy = crate::proxy::Policy::public_only();
    if let Some(c) = &channel {
        policy = policy.allowing(std::net::SocketAddr::from(([127, 0, 0, 1], c.port)));
    }
    engine.set_revisit(engine::revisit::RevisitSetup {
        profile: paths.root.join("Profile-revisit"),
        adblock: paths.adblock.clone(),
        policy: Arc::new(policy),
        channel: channel
            .as_ref()
            .map(crate::noise_server::Channel::revisit_json),
    });
    let recovery = crx::unpack::recover(&paths.extensions);
    if !recovery.restored.is_empty() {
        tracing::warn!(
            "restored interrupted extension updates: {:?}",
            recovery.restored
        );
    }
    let profile = Profile::new(engine.shared_profile(), sink.clone());
    let jobs = WorkerJobs::new(
        sink,
        Arc::new(UreqDownloader::default()),
        paths.extensions.clone(),
        paths.adblock.clone(),
        engine.runtime_version(),
    );
    let mut shell = Win32Shell::new(controls);
    if !stores.damaged.is_empty() {
        shell.set_status(&stores.damaged.join(" · "));
    }
    engine.set_bounds(win::content_rect(&controls));
    let mut browser = Browser::new();
    browser.set_history(stores.history);
    browser.set_bookmarks(stores.bookmarks);
    browser.set_settings(stores.settings);
    browser.set_vault(stores.vault);
    browser.set_stats(stores.stats);
    browser.set_extensions_dir(paths.extensions.clone());
    app_engine_blocker(&mut engine, &browser);
    let mut app = App {
        browser,
        shell,
        engine,
        storage: DiskStorage::new(paths.data.clone()),
        profile,
        jobs,
        controls,
        rx,
    };
    {
        let (browser, mut ports) = app.ports();
        // Addresses on the command line open as tabs, as in other browsers.
        let args: Vec<String> = std::env::args().skip(1).collect();
        browser.start_with(&args, &mut ports);
        // The cached engine is loaded now; downloads and rebuilds run in the background
        // (ADB-03, ADB-04, ADB-05).
        let now = SystemClock.unix_ms();
        let lists = browser.settings().filter_lists();
        let cached = adblock::cached_engine(&paths.adblock, &lists);
        let due = adblock::due(&paths.adblock, now, &lists);
        let rows = adblock::statuses(&paths.adblock, &lists);
        let engine_bytes = cached.as_ref().map_or(0, |b| b.len() as u64);
        browser.set_filter_rows(rows, engine_bytes, adblock::fetched_at(&paths.adblock));
        browser.set_companion(browser_core::companion::current(&paths.adblock).map(|(_, dir)| dir));
        if let Some(channel) = &channel {
            browser.set_noise_channel(channel.json());
        }
        if let Some(resources) = adblock::cached_resources(&paths.adblock) {
            browser.use_resources(&resources);
        }
        browser.start_adblock(cached, due, &mut ports);
        if browser_core::companion::current(&paths.adblock)
            .is_some_and(|(_, dir)| !browser_core::companion::is_current_code(&dir))
        {
            browser.companion_outdated(&mut ports);
        }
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
