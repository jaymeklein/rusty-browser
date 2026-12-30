//! The traits through which the controller talks to the native window and the web engine.

/// Identifies one web view owned by the engine adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ViewId(pub u64);

/// What a web view is used for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewKind {
    /// The page of a browser tab.
    Tab,
    /// An extension's popup in a borderless window below the Extensions button (EXTP-02).
    Popup,
    /// A page reopened for ad noise: never shown, no tab, muted (NOISE-13).
    Revisit,
    /// The shield widget: an internal page in a borderless window under the shield (NOISE-23).
    Widget,
}

/// One entry of a native menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItem {
    pub text: String,
    /// A disabled entry is shown greyed and cannot be chosen (EXTP-04).
    pub enabled: bool,
}

impl MenuItem {
    pub fn new(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            enabled: true,
        }
    }
}

/// The toolbar button a menu opens under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuAt {
    /// The Extensions button (EXTP-01).
    Extensions,
    /// The ☰ button listing the internal pages.
    Pages,
}

/// What the native tab strip shows for one tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabView {
    pub label: String,
    /// The tab is kept awake (MEM-10): shown in the strip and in its right-click menu.
    pub kept_awake: bool,
}

/// The native browser window: tab strip, address bar and buttons.
pub trait Shell {
    /// Replace the tab strip with `tabs` and select the tab at `active`.
    fn set_tabs(&mut self, tabs: &[TabView], active: usize);
    /// Show `text` in the address bar.
    fn set_address(&mut self, text: &str);
    /// Give the address bar keyboard focus, optionally selecting its whole text.
    fn focus_address(&mut self, select_all: bool);
    /// Enable Back and Forward, and show the reload control as Stop while `loading` (NAV-07).
    fn set_nav(&mut self, can_back: bool, can_fwd: bool, loading: bool);
    /// Close the window and end the browser (TAB-04).
    fn close_window(&mut self);
    /// Show the star filled when the active page is bookmarked (BOOK-01, BOOK-02).
    fn set_star(&mut self, bookmarked: bool);
    /// Show a menu under the button `at` and return the chosen item's index (EXTP-01).
    fn show_menu(&mut self, at: MenuAt, items: &[MenuItem]) -> Option<usize>;
    /// Show the shield on (blocking), off (paused for this host), or disabled for pages that
    /// are not on the web (ADB-08, ADB-09).
    fn set_shield(&mut self, blocking: Option<bool>);
    /// Show `tip` when the pointer rests on the shield, or nothing (ADN-06).
    fn set_shield_tip(&mut self, tip: Option<&str>);
    /// Show `count` requests blocked on the active page on the shield, or no count (NOISE-22).
    fn set_shield_count(&mut self, count: Option<u32>);
    /// Deliver one `AppEvent::Tick` after `ms` milliseconds, besides the regular ticks (ADN-03).
    fn wake_in(&mut self, ms: u32);
    /// Milliseconds since the last keyboard or mouse input in Rusty; while Rusty is not the
    /// foreground app, since it stopped being so (NOISE-14).
    fn idle_ms(&self) -> u64;
    /// Ask a yes/no question in a modal dialog; true when the user confirms (EXTM-04).
    fn confirm(&mut self, text: &str) -> bool;
    /// Show `text` in the status bar; an empty text clears it (DATA-02, DATA-04).
    fn set_status(&mut self, text: &str);
    /// The shell process's private bytes (FLT-11).
    fn private_bytes(&self) -> u64;
}

/// The web engine: creates and drives web views.
pub trait Engine {
    /// Create a web view and start loading `url` in it.
    fn create(&mut self, view: ViewId, kind: ViewKind, url: &str);
    /// Load `url` in an existing web view.
    fn navigate(&mut self, view: ViewId, url: &str);
    /// Show or hide a web view.
    fn set_visible(&mut self, view: ViewId, visible: bool);
    /// Destroy a web view and free its page.
    fn destroy(&mut self, view: ViewId);
    /// Create a click's view: hidden, muted, no tab, in the revisit environment, navigating to
    /// `url` with `referrer` as a real navigation does (NOISE-05). Its `UrlChanged` and
    /// `NewWindowRequested` events arrive as a revisit view's do.
    fn create_click(&mut self, view: ViewId, url: &str, referrer: &str);
    /// Show the revisit `view` and press and release the left mouse button at the centre of
    /// the frame whose address has `frame`'s origin, or, with none, of the link to `link`
    /// (NOISE-28). The controller hides the view again.
    fn revisit_click(&mut self, view: ViewId, frame: Option<&str>, link: &str);
    /// Load `url` in a click's or revisit's `view` as a navigation from `referrer`: what an ad
    /// opens in a new window loads there instead, from the page or frame that opened it
    /// (NOISE-05, NOISE-28).
    fn navigate_from(&mut self, view: ViewId, url: &str, referrer: &str);
    fn back(&mut self, view: ViewId);
    fn forward(&mut self, view: ViewId);
    fn reload(&mut self, view: ViewId);
    fn stop(&mut self, view: ViewId);
    /// Run `js` in the view's current document.
    fn eval(&mut self, view: ViewId, js: &str);
    /// Suspend a hidden web view; its page stays intact (MEM-03).
    fn suspend(&mut self, view: ViewId);
    /// Resume a suspended web view (MEM-07).
    fn resume(&mut self, view: ViewId);
    /// Size the popup to its content, in CSS pixels, already clamped (EXTP-02).
    fn set_popup_size(&mut self, view: ViewId, width: u32, height: u32);
}

/// The time source. The app reads the monotonic clock; tests move a fake one.
pub trait Clock {
    fn now(&self) -> std::time::Instant;
    /// Wall-clock time in Unix milliseconds, for visit times.
    fn unix_ms(&self) -> i64;
    /// A random number in `[0, 1)`: which ads are clicked (NOISE-06).
    fn roll(&self) -> f64;
    /// Days since 1970-01-01 in local time, for the "Today" counters (NOISE-24).
    fn local_day(&self, unix_ms: i64) -> i64;
}

/// The engine profile's extensions. Each call completes later with an
/// [`AppEvent::Job`](crate::AppEvent::Job).
pub trait ProfileOps {
    /// Add the unpacked extension in `dir`; completes with `JobResult::Added`.
    fn add(&mut self, id: &crx::ExtensionId, dir: &std::path::Path);
    /// Enable or disable an extension; completes with `JobResult::Listed`.
    fn set_enabled(&mut self, id: &str, enabled: bool);
    /// Remove an extension; completes with `JobResult::Removed`.
    fn remove(&mut self, id: &str);
    /// List the profile's extensions; completes with `JobResult::Listed`.
    fn list(&mut self);
}

/// Work that runs on a worker thread so the window keeps responding (EXT-13).
pub trait Jobs {
    /// Download, verify and unpack `id`; completes with `JobResult::Prepared`.
    fn install(&mut self, id: &crx::ExtensionId);
    /// Download the pinned release, check its checksum and unpack it; completes with
    /// `JobResult::Prepared` (ADN-01, ADN-02).
    fn install_pinned(&mut self, pin: crate::adnauseam::Pin);
    /// Refresh `lists` and the engine; completes with `JobResult::FilterEngine`. `fetch` says
    /// which lists are downloaded; `rebuild` rebuilds the engine from the stored text.
    fn filter_lists(
        &mut self,
        lists: Vec<crate::filters::FilterList>,
        fetch: crate::adblock::Fetch,
        rebuild: bool,
        paused: std::collections::BTreeSet<String>,
    );
    /// Write a new companion generation for `lists` with `paused` left out, downloading
    /// nothing; completes with `JobResult::Companion` (FLT-20).
    fn companion(
        &mut self,
        lists: Vec<crate::filters::FilterList>,
        paused: std::collections::BTreeSet<String>,
    );
    /// Whether `url`'s host resolves only to public addresses; completes with
    /// `JobResult::Public` (design R8).
    fn check_public(&mut self, url: String);
}

/// Where stores are saved, one file per store (DATA-01).
pub trait Storage {
    /// Replace `file` with `bytes` atomically.
    fn save(&mut self, file: &str, bytes: &[u8]) -> Result<(), String>;
}

/// Everything the controller may call while it handles one event.
pub struct Ports<'a> {
    pub shell: &'a mut dyn Shell,
    pub engine: &'a mut dyn Engine,
    pub clock: &'a dyn Clock,
    pub storage: &'a mut dyn Storage,
    pub profile: &'a mut dyn ProfileOps,
    pub jobs: &'a mut dyn Jobs,
}

impl std::fmt::Debug for Ports<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ports").finish_non_exhaustive()
    }
}
