//! The browser controller: turns user actions and engine events into window and engine calls.

use std::collections::BTreeSet;

use std::cell::RefCell;
use std::rc::Rc;

use crate::adblock::{self, AdBlocker};
use crate::bookmarks::{self, Bookmarks};
use crate::extensions::{Extensions, Next, Opens, ProfileExtension};
use crate::history::History;
use crate::install;
use crate::internal::{self, Page};
use crate::ipc::{self, BookmarkRow, Command, HistoryRow, Reply};
use crate::memory::{MemAction, MemoryPolicy};
use crate::omnibox;
use crate::ports::{MenuAt, MenuItem, Ports, ViewId, ViewKind};
use crate::settings::Settings;
use crate::store;
use crate::tabs::{Closed, Tab, TabId, TabStrip, ViewState};

/// What a new tab loads (TAB-01, TAB-02).
pub const NEW_TAB_URL: &str = "https://duckduckgo.com/";

/// A file-backed store (DATA-01, DATA-02, DATA-04).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum StoreId {
    History,
    Bookmarks,
    Settings,
    Vault,
    Stats,
}

impl StoreId {
    pub const ALL: [StoreId; 5] = [
        StoreId::History,
        StoreId::Bookmarks,
        StoreId::Settings,
        StoreId::Vault,
        StoreId::Stats,
    ];

    pub fn file(self) -> &'static str {
        match self {
            StoreId::History => "history.json",
            StoreId::Bookmarks => "bookmarks.json",
            StoreId::Settings => "settings.json",
            StoreId::Vault => "vault.json",
            StoreId::Stats => "stats.json",
        }
    }

    /// The name the user sees in messages.
    pub fn name(self) -> &'static str {
        match self {
            StoreId::History => "History",
            StoreId::Bookmarks => "Bookmarks",
            StoreId::Settings => "Settings",
            StoreId::Vault => "Ad Vault",
            StoreId::Stats => "Counters",
        }
    }
}

pub const HISTORY_FILE: &str = "history.json";

/// Something the user did in the native window or with a shortcut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// The user pressed Enter in the address bar with this text.
    Submit(String),
    NewTab,
    CloseActive,
    /// Close the tab at this strip position (close control, middle click).
    CloseAt(usize),
    /// Select the tab at this strip position (click, Ctrl+1…Ctrl+8).
    SelectAt(usize),
    SelectLast,
    NextTab,
    PrevTab,
    Back,
    Forward,
    /// F5 or Ctrl+R.
    Reload,
    /// The reload button: Stop while loading (NAV-07).
    ReloadOrStop,
    FocusAddress,
    /// The address bar gained keyboard focus.
    AddressFocused,
    /// The address bar lost keyboard focus.
    AddressBlurred,
    /// The user changed the address-bar text.
    AddressEdited,
    /// "Keep this tab awake" / "Allow this tab to sleep" on the tab at this position (MEM-10).
    ToggleKeepAwake(usize),
    /// Open an internal page in a new tab (Ctrl+H for history, HIST-04).
    OpenPage(Page),
    /// The star button or Ctrl+D (BOOK-01, BOOK-02).
    ToggleBookmark,
    /// The Extensions toolbar button (EXT-01, EXTP-01).
    OpenExtensionsMenu,
    /// The shield button: pause or resume ad blocking on this host (ADB-08, ADB-09).
    ToggleShield,
    /// The ☰ toolbar button: a menu of the internal pages, so no `rusty://` link is typed.
    OpenPagesMenu,
}

/// A worker or engine-profile operation finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobResult {
    /// Download, verify and unpack finished (EXT-04…EXT-10).
    Prepared {
        id: crx::ExtensionId,
        result: Result<Box<crx::unpack::Unpacked>, String>,
    },
    /// The engine accepted or refused the extension (EXT-11, EXT-14).
    Added {
        id: crx::ExtensionId,
        result: Result<(), String>,
    },
    /// The profile's extensions.
    Listed(Vec<ProfileExtension>),
    /// An extension was removed from the profile.
    Removed {
        id: String,
        result: Result<(), String>,
    },
    /// A filter-list refresh finished: a new engine, no change, or why it failed (ADB-03…ADB-06).
    FilterEngine(Result<crate::adblock::Report, String>),
    /// A companion generation was written, or why not (FLT-20).
    Companion(Result<std::path::PathBuf, String>),
    /// The companion reported ads hidden on `page`, the tab's top-level page (NOISE-01).
    AdsFound {
        page: String,
        ads: Vec<crate::noise::Found>,
    },
    /// Whether a revisit page's host resolves only to public addresses (design R8).
    Public { url: String, ok: bool },
}

/// Extensions menu entries (EXTP-01).
pub const MENU_INSTALL: &str = "Install from Chrome Web Store…";
pub const MENU_MANAGE: &str = "Manage extensions";
pub const MENU_ADD_THIS: &str = "Add to Rusty Browser";
/// The ☰ menu: each internal page with the text it is listed under, in this order.
pub const PAGES_MENU: [(Page, &str); 5] = [
    (Page::History, "History\tCtrl+H"),
    (Page::Bookmarks, "Bookmarks"),
    (Page::Vault, "Ad Vault"),
    (Page::Extensions, "Extensions"),
    (Page::Settings, "Settings"),
];

/// Something a web view reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineEvent {
    TitleChanged(String),
    /// The view's top-level URL changed, including same-document navigations.
    UrlChanged(String),
    HistoryChanged {
        can_back: bool,
        can_fwd: bool,
    },
    LoadStarted,
    LoadFinished {
        ok: bool,
    },
    /// The page asked to open a new window (`target="_blank"`, `window.open`).
    NewWindowRequested(String),
    /// The page started or stopped playing audio (MEM-06).
    AudioChanged(bool),
    /// The popup lost focus or the user pressed Esc in it (EXTP-03).
    PopupClosed,
    /// Requests the ad blocker stopped on the page, by host, since the last report (NOISE-22),
    /// and how many of them were frames (NOISE-26).
    Blocked {
        counts: Vec<(String, u32)>,
        frames: u32,
    },
}

/// One input to the controller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppEvent {
    Action(Action),
    Engine(ViewId, EngineEvent),
    /// The periodic timer fired: apply the memory policy (MEM-03, MEM-04) and retry or flush
    /// unsaved stores (DATA-04).
    Tick,
    /// A page posted a message on the command channel. `source` is the sending document's URL.
    Ipc {
        view: ViewId,
        source: String,
        body: String,
    },
    /// A worker or profile operation finished.
    Job(JobResult),
}

/// The state machine behind one browser window.
#[derive(Debug, Default)]
pub struct Browser {
    /// The AdNauseam release to install; `None` installs none (NOISE-16; tests pin a local one).
    adnauseam_pin: Option<crate::adnauseam::Pin>,
    /// The latest profile listing shows AdNauseam installed and enabled (ADN-03).
    adnauseam_active: bool,
    /// Both blockers run until this time, after a start or an AdNauseam install (Q7).
    handover_at: i64,
    /// Rusty's blocker stands by for AdNauseam (ADN-03).
    standby: bool,
    tabs: TabStrip,
    next_id: u64,
    address_focused: bool,
    /// The user edited the address bar since it gained focus (NAV-09).
    address_dirty: bool,
    policy: MemoryPolicy,
    history: History,
    /// Ads collected from hidden elements (NOISE-01).
    vault: crate::noise::Vault,
    /// Requests blocked and ads clicked, today and since install (NOISE-24).
    stats: crate::stats::Stats,
    /// `noise.json` for each companion generation: the shell's port and secret (NOISE-04).
    noise_channel: Option<String>,
    /// AdNauseam was found and its removal asked for (NOISE-16).
    adnauseam_removing: bool,
    /// The ad whose click is in flight; one at a time (NOISE-05).
    /// The click whose view is open (NOISE-05, NOISE-29).
    click: Option<ClickRun>,
    /// No click starts before this Unix time in ms (NOISE-05).
    click_at: i64,
    /// The open revisit: its view, page and start time (NOISE-13).
    revisit: Option<(ViewId, String, i64)>,
    /// Whether an ad was filed for the open revisit's site (NOISE-27).
    revisit_found: bool,
    /// Ads filed for the open revisit's site, in order, and how many it has clicked (NOISE-28).
    revisit_ads: Vec<u64>,
    /// The ads of `revisit_ads` found in the revisit page's current load, new or seen
    /// before (NOISE-28).
    revisit_fresh: Vec<u64>,
    revisit_clicks: u8,
    /// The click in the open revisit's page (NOISE-28).
    revisit_click: Option<RevisitClick>,
    /// The page whose host is being checked before its revisit (design R8).
    checking: Option<String>,
    /// No revisit starts before this Unix time in ms (NOISE-13).
    revisit_at: i64,
    bookmarks: Bookmarks,
    settings: Settings,
    /// Stores changed since they were last saved.
    dirty: BTreeSet<StoreId>,
    /// Stores whose last save failed; each shows its message once until a save succeeds.
    failing: BTreeSet<StoreId>,
    extensions: Extensions,
    /// The open extension popup's view (EXTP-02).
    popup: Option<ViewId>,
    /// The open shield widget (NOISE-23).
    widget: Option<ViewId>,
    /// Shared with the engine's synchronous request handler; borrowed only for one call.
    blocker: Rc<RefCell<AdBlocker>>,
    filters: FilterState,
    companion: CompanionState,
}

/// The generated companion extension's folders (FLT-17, FLT-21).
#[derive(Debug, Default)]
struct CompanionState {
    /// The generation the profile has loaded.
    current: Option<std::path::PathBuf>,
    /// A generation being added; it replaces `current` once the profile takes it.
    pending: Option<std::path::PathBuf>,
    /// The tab to reload once the generation a shield toggle asked for is in (FLT-20).
    reload: Option<ViewId>,
}

/// The filter-list job and what the settings page shows (FLT-01, FLT-04).
#[derive(Debug, Default)]
struct FilterState {
    running: bool,
    /// A job asked for while one runs: the largest fetch and whether to rebuild.
    queued: Option<(adblock::Fetch, bool)>,
    /// A companion regeneration asked for while a job runs.
    companion_queued: bool,
    rows: Vec<adblock::ListStatus>,
    engine_bytes: u64,
    /// When every enabled list was last checked (FLT-10).
    fetched_at: i64,
    /// The ad blocker has started; until then the tick starts no job.
    started: bool,
    /// When the tick last started a weekly check, so a failing one runs at most hourly.
    tick_check_at: i64,
    /// The over-budget warning shown after the last engine load (FLT-11).
    warning: Option<String>,
}

/// The shell's memory budget (FLT-11, browser-mvp C1).
pub const SHELL_BUDGET_BYTES: u64 = 30 * 1024 * 1024;

fn mb(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1_048_576.0)
}

/// The FLT-11 warning, when the shell is over budget.
pub fn budget_warning(engine_bytes: u64, private_bytes: u64) -> Option<String> {
    (private_bytes > SHELL_BUDGET_BYTES).then(|| {
        format!(
            "Filter lists use {} MB; the browser now uses {} MB, over its 30 MB budget",
            mb(engine_bytes),
            mb(private_bytes)
        )
    })
}

/// How often the tick looks for a due weekly check (FLT-10).
const LIST_CHECK_EVERY_MS: i64 = 60 * 60 * 1000;

/// The ad-disclosure links an ad frame carries beside the ad ("Why this ad?", AdChoices, the
/// network's help and privacy pages): never an ad, so never recorded nor clicked (NOISE-25).
fn disclosure(link: &str) -> bool {
    // Consent managers' own pages, linked from hidden cookie banners, are never ads either.
    const HOSTS: [&str; 15] = [
        "adssettings.google.com",
        "support.google.com",
        "policies.google.com",
        "myadcenter.google.com",
        "optout.aboutads.info",
        "youradchoices.com",
        "youronlinechoices.com",
        "privacy.us.criteo.com",
        "onetrust.com",
        "cookielaw.org",
        "cookiebot.com",
        "trustarc.com",
        "didomi.io",
        "usercentrics.eu",
        "consensu.org",
    ];
    let host = link
        .split_once("://")
        .map(|(_, rest)| rest.split(['/', '?', '#', ':']).next().unwrap_or(""))
        .unwrap_or("")
        .to_ascii_lowercase();
    // Widgets' "What is this?" pages, on the network's own site.
    const PATHS: [(&str, &str); 3] = [
        ("outbrain.com", "/what-is"),
        ("taboola.com", "/policies"),
        ("taboola.com", "/what-is"),
    ];
    let path = link
        .split_once("://")
        .and_then(|(_, rest)| rest.find('/').map(|i| &rest[i..]))
        .unwrap_or("/");
    let on = |h: &str| host == h || host.ends_with(&format!(".{h}"));
    HOSTS.iter().any(|h| on(h)) || PATHS.iter().any(|(h, p)| on(h) && path.starts_with(p))
}

/// How long a click's view stays open before its landing is read (NOISE-05), and how long a
/// revisit's page is open before it clicks (NOISE-28).
const CLICK_MS: i64 = 10_000;
/// The most clicks in one revisit, and how long its page is shown for each (NOISE-28).
const REVISIT_CLICKS: u8 = 3;
const REVISIT_SHOWN_MS: i64 = 1_000;

/// A click in the open revisit's page: the ad, its link, the page's address now, when the page
/// is hidden again and when the click ends (NOISE-28).
#[derive(Debug, Clone)]
struct RevisitClick {
    id: u64,
    link: String,
    /// The frame the ad is in, or the page for an ad in it.
    from: String,
    at: String,
    hide_at: i64,
    ends: i64,
    hidden: bool,
}

/// A click whose view is open: the ad, its view, its link and page, the view's address now,
/// and when it closes (NOISE-05, NOISE-29).
#[derive(Debug, Clone)]
struct ClickRun {
    id: u64,
    view: ViewId,
    link: String,
    page: String,
    at: String,
    ends: i64,
}

impl Browser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Install another release than `adnauseam::PIN` (tests).
    pub fn set_adnauseam_pin(&mut self, pin: crate::adnauseam::Pin) {
        self.adnauseam_pin = Some(pin);
    }

    /// The AdNauseam release to install: none unless one was set (NOISE-16 retired the
    /// default install).
    fn adnauseam(&self) -> Option<crate::adnauseam::Pin> {
        self.adnauseam_pin
    }

    /// Keep both blockers on for `HANDOVER_MS`, then look again (Q7, ADN-03).
    fn hand_over_later(&mut self, out: &mut Ports<'_>) {
        let ms = crate::adnauseam::HANDOVER_MS;
        self.handover_at = out.clock.unix_ms() + i64::from(ms);
        out.shell.wake_in(ms);
    }

    /// Stand Rusty's blocker and its companion down while AdNauseam blocks, and bring them
    /// back when it stops (ADN-03, ADN-06).
    fn update_standby(&mut self, out: &mut Ports<'_>) {
        let standby = self.adnauseam_active && out.clock.unix_ms() >= self.handover_at;
        if standby == self.standby {
            return;
        }
        self.standby = standby;
        self.blocker.borrow_mut().set_standby(standby);
        let companion = crate::companion::id();
        if standby {
            out.profile.remove(companion.as_str());
        } else if let Some(dir) = &self.companion.current {
            self.add_companion(dir, out);
        }
        self.show_star(out);
        self.send_filters(None, out);
    }

    /// Load a new companion generation, or, while standing by, only keep it for later.
    fn route_companion(&mut self, dir: std::path::PathBuf, out: &mut Ports<'_>) {
        if !self.standby {
            self.companion.pending = Some(dir.clone());
            self.add_companion(&dir, out);
            return;
        }
        if let Some(old) = self.companion.current.replace(dir.clone()) {
            if old != dir {
                let _ = std::fs::remove_dir_all(old);
            }
        }
    }

    /// Install AdNauseam when its pinned release is missing (ADN-01, ADN-07).
    fn ensure_adnauseam(&mut self, out: &mut Ports<'_>) {
        let Some(pin) = self.adnauseam() else {
            return;
        };
        if pin.needs_install(self.extensions.dir()) && self.extensions.begin(&pin.extension_id()) {
            out.jobs.install_pinned(pin);
        }
    }

    pub fn tabs(&self) -> &TabStrip {
        &self.tabs
    }

    pub fn history(&self) -> &History {
        &self.history
    }

    pub fn vault(&self) -> &crate::noise::Vault {
        &self.vault
    }

    /// Use the vault loaded from disk.
    /// The open shield widget's view (NOISE-23).
    pub fn widget(&self) -> Option<ViewId> {
        self.widget
    }

    /// Pause or resume the active site the way the user does: the shield opens the widget, and
    /// its "Pause on this site" switch sends the command (ADB-08, NOISE-23).
    #[cfg(test)]
    pub(crate) fn pause_from_widget(&mut self, out: &mut Ports<'_>) {
        self.handle(AppEvent::Action(Action::ToggleShield), out);
        let view = self.widget.expect("the shield opens the widget");
        self.handle(
            AppEvent::Ipc {
                view,
                source: Page::Shield.serve_url(),
                body: r#"{"cmd":"togglePause"}"#.into(),
            },
            out,
        );
        assert_eq!(self.widget, None, "the switch closes the widget");
    }

    pub fn set_stats(&mut self, stats: crate::stats::Stats) {
        self.stats = stats;
        self.dirty.remove(&StoreId::Stats);
    }

    pub fn stats(&self) -> &crate::stats::Stats {
        &self.stats
    }

    pub fn set_vault(&mut self, vault: crate::noise::Vault) {
        self.vault = vault;
        self.dirty.remove(&StoreId::Vault);
    }

    /// Where the companion posts what it collects (NOISE-04). Written into the current
    /// generation now and into every generation before it is added.
    pub fn set_noise_channel(&mut self, json: String) {
        self.noise_channel = Some(json);
        if let Some(dir) = self.companion.current.clone() {
            self.write_channel(&dir);
        }
    }

    fn write_channel(&self, dir: &std::path::Path) {
        if let Some(json) = &self.noise_channel {
            if let Err(e) =
                crate::store::atomic_write(&dir.join(crate::noise::CHANNEL_FILE), json.as_bytes())
            {
                tracing::warn!("could not write the ad noise channel: {e}");
            }
        }
    }

    /// Add a companion generation, with the channel file written first (design R12).
    fn add_companion(&self, dir: &std::path::Path, out: &mut Ports<'_>) {
        self.write_channel(dir);
        out.profile.add(&crate::companion::id(), dir);
    }

    /// Use the history loaded from disk.
    pub fn set_history(&mut self, history: History) {
        self.history = history;
        self.dirty.remove(&StoreId::History);
    }

    pub fn bookmarks(&self) -> &Bookmarks {
        &self.bookmarks
    }

    /// Use the bookmarks loaded from disk.
    pub fn set_bookmarks(&mut self, bookmarks: Bookmarks) {
        self.bookmarks = bookmarks;
        self.dirty.remove(&StoreId::Bookmarks);
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Use the settings loaded from disk, before [`Browser::start`].
    pub fn set_settings(&mut self, settings: Settings) {
        self.policy = settings.policy();
        self.blocker.borrow_mut().set_paused(&settings.paused_hosts);
        self.settings = settings;
        self.dirty.remove(&StoreId::Settings);
    }

    /// Save every store with unsaved changes; the app calls this when the window closes
    /// (DATA-04).
    pub fn shutdown(&mut self, out: &mut Ports<'_>) {
        self.flush(out);
    }

    /// Open the window's first tab (TAB-01).
    pub fn start(&mut self, out: &mut Ports<'_>) {
        self.start_with(&[], out);
    }

    /// Start with one tab per command-line argument, each read as address-bar text, the last
    /// one active; with none (or none that resolves), the new-tab page.
    pub fn start_with(&mut self, args: &[String], out: &mut Ports<'_>) {
        let urls: Vec<String> = args.iter().filter_map(|a| omnibox::resolve(a)).collect();
        if urls.is_empty() {
            self.open_tab(None, NEW_TAB_URL, out);
            out.shell.focus_address(true);
        }
        for url in &urls {
            let after = (!self.tabs.is_empty()).then(|| self.tabs.active_index());
            self.open_tab(after, url, out);
        }
        self.hand_over_later(out);
        out.profile.list();
    }

    /// Where extensions are unpacked, `%LOCALAPPDATA%\RustyBrowser\Extensions`.
    pub fn set_extensions_dir(&mut self, dir: std::path::PathBuf) {
        self.extensions = Extensions::new(dir);
    }

    pub fn extensions(&self) -> &Extensions {
        &self.extensions
    }

    /// Start installing what `input` names (EXT-01, EXT-02, EXT-03, EXT-13).
    pub fn install(&mut self, input: &str, out: &mut Ports<'_>) {
        let id = match crx::store::parse_store_input(input) {
            Ok(id) => id,
            Err(e) => return self.notify(&e.to_string(), out),
        };
        if !self.extensions.begin(&id) {
            return self.notify(install::ALREADY_INSTALLING, out);
        }
        out.jobs.install(&id);
        self.notify(&format!("Installing {id}…"), out);
    }

    fn job(&mut self, result: JobResult, out: &mut Ports<'_>) {
        // AdNauseam's failures name it and say when it is tried again (ADN-02).
        let pinned = self.adnauseam().map(|p| p.id);
        let adnauseam = matches!(&result,
            JobResult::Prepared { id, .. } | JobResult::Added { id, .. } if Some(id.as_str()) == pinned);
        let next = match result {
            JobResult::Prepared { id, result } => self.extensions.prepared(&id, result),
            JobResult::Added { id, result } if id == crate::companion::id() => {
                self.companion_added(result, out);
                return;
            }
            JobResult::Added { id, result } => {
                if adnauseam && result.is_ok() {
                    self.hand_over_later(out);
                }
                let next = self.extensions.added(&id, result);
                out.profile.list();
                next
            }
            JobResult::Listed(list) => {
                // A profile that lost the companion gets the current generation back.
                let companion = crate::companion::id();
                let first = !self.extensions.listed_once();
                if first && !list.iter().any(|e| e.id == companion.as_str()) {
                    if let Some(dir) = &self.companion.current {
                        self.add_companion(dir, out);
                    }
                }
                for (id, dir) in self.extensions.listed(list) {
                    out.profile.add(&id, &dir);
                }
                if first {
                    self.ensure_adnauseam(out);
                }
                self.adnauseam_active = match self.adnauseam() {
                    Some(pin) => {
                        self.extensions.dir().join(pin.id).is_dir()
                            && self
                                .extensions
                                .profile()
                                .iter()
                                .any(|e| e.id == pin.id && e.enabled)
                    }
                    None => false,
                };
                // Rusty does AdNauseam's work itself now: the extension goes (NOISE-16).
                let retired = crate::adnauseam::PIN.id;
                if self.adnauseam().is_none()
                    && !self.adnauseam_removing
                    && self.extensions.profile().iter().any(|e| e.id == retired)
                {
                    self.adnauseam_removing = true;
                    out.profile.remove(retired);
                }
                self.update_standby(out);
                self.send_extensions(out);
                return;
            }
            JobResult::FilterEngine(result) => {
                self.filters.running = false;
                match result {
                    Ok(report) => {
                        if let Some(json) = &report.resources {
                            self.use_resources(json);
                        }
                        if let Some(dir) = report.companion.clone() {
                            self.route_companion(dir, out);
                        }
                        if let Some(bytes) = report.engine {
                            match self.blocker.borrow_mut().load(&bytes) {
                                Ok(()) => {
                                    let shown = self.filters.warning.take();
                                    self.filters.warning = budget_warning(
                                        report.engine_bytes,
                                        out.shell.private_bytes(),
                                    );
                                    match &self.filters.warning {
                                        Some(w) => out.shell.set_status(w),
                                        // Only a warning this showed is cleared.
                                        None if shown.is_some() => out.shell.set_status(""),
                                        None => {}
                                    }
                                }
                                Err(e) => tracing::error!(
                                    "a freshly built filter engine failed to load: {e}"
                                ),
                            }
                        }
                        self.filters.rows = report.rows;
                        self.filters.engine_bytes = report.engine_bytes;
                        self.filters.fetched_at = report.fetched_at;
                    }
                    Err(e) => tracing::warn!("filter lists: {e}"),
                }
                if !self.blocker.borrow().is_loaded() {
                    out.shell.set_status(adblock::UNAVAILABLE);
                }
                self.next_filter_job(out);
                self.reload_when_protected(out);
                self.send_filters(None, out);
                return;
            }
            JobResult::AdsFound { page, ads } => {
                // Only from a page a tab shows or the revisit's site: never from where a click
                // landed (NOISE-01, NOISE-05).
                let shown = |url: &str| {
                    let s = crate::noise::site(url);
                    !s.is_empty() && s == crate::noise::site(&page)
                };
                let revisit_page = self.revisit.as_ref().is_some_and(|(_, url, _)| shown(url));
                if !revisit_page && !self.tabs.iter().any(|t| shown(&t.url)) {
                    return;
                }
                let ads = self.ad_frames(&page, ads);
                // The same site as the revisit, as the ads themselves are judged (NOISE-27).
                let on_revisit = self.revisit.as_ref().is_some_and(|(_, url, _)| {
                    crate::noise::host_of(url).is_some()
                        && crate::noise::site(url) == crate::noise::site(&page)
                });
                // An ad on the revisit's site keeps it on the revisit list (NOISE-27).
                if !ads.is_empty() && on_revisit {
                    self.revisit_found = true;
                }
                let links: Vec<String> = ads.iter().map(|f| f.link.clone()).collect();
                let last = self.vault.ads().last().map_or(0, |a| a.id);
                let added = self.vault.record(
                    &page,
                    ads,
                    out.clock.unix_ms(),
                    &self.settings.noise,
                    &mut || out.clock.roll(),
                );
                if on_revisit {
                    // The revisit clicks these in its page (NOISE-28); an ad seen again in
                    // this load is fresh too.
                    let new: Vec<u64> = self
                        .vault
                        .ads()
                        .iter()
                        .filter(|a| a.id > last)
                        .map(|a| a.id)
                        .collect();
                    self.revisit_ads.extend(new.iter().copied());
                    let fresh: Vec<u64> = self
                        .vault
                        .ads()
                        .iter()
                        .filter(|a| {
                            a.page == page
                                && links.contains(&a.link)
                                && (a.id > last || self.revisit_ads.contains(&a.id))
                        })
                        .map(|a| a.id)
                        .collect();
                    for id in fresh {
                        if !self.revisit_fresh.contains(&id) {
                            self.revisit_fresh.push(id);
                        }
                    }
                }
                if added > 0 {
                    self.dirty.insert(StoreId::Vault);
                    if on_revisit {
                        self.revisit_next(out);
                    }
                    self.click_next(out);
                }
                return;
            }
            JobResult::Public { url, ok } => {
                if self.checking.as_deref() != Some(url.as_str()) {
                    return;
                }
                self.checking = None;
                if ok && self.settings.noise.revisit && self.revisit.is_none() {
                    let now = out.clock.unix_ms();
                    let secs = self.settings.noise.revisit_secs;
                    let view = ViewId(self.next_id());
                    out.engine.create(view, ViewKind::Revisit, &url);
                    self.revisit = Some((view, url, now));
                    self.revisit_found = false;
                    self.revisit_ads.clear();
                    self.revisit_fresh.clear();
                    self.revisit_clicks = 0;
                    self.revisit_click = None;
                    self.revisit_at = now + i64::from(secs) * 1000;
                    out.shell.wake_in(secs * 1000);
                } else if !ok {
                    // A page on a local address is not revisited now; its site is tried again
                    // after "Days before revisit", and the next one goes now.
                    self.stamp_revisit(&url, out.clock.unix_ms());
                    self.revisit_next(out);
                }
                return;
            }
            JobResult::Companion(result) => {
                self.filters.running = false;
                match result {
                    Ok(dir) => self.route_companion(dir, out),
                    Err(e) => tracing::warn!("page protection: {e}"),
                }
                self.next_filter_job(out);
                self.reload_when_protected(out);
                return;
            }
            JobResult::Removed { id, .. } if id == crate::companion::id().as_str() => {
                // Taken out for AdNauseam (ADN-03): its folder stays for when it comes back.
                out.profile.list();
                return;
            }
            JobResult::Removed { id, result } => {
                match result.and_then(|()| self.extensions.delete_folder(&id)) {
                    Ok(()) => out.shell.set_status(""),
                    Err(e) => self.notify(&e, out),
                }
                out.profile.list();
                return;
            }
        };
        let next = match next {
            Next::Done(message) if adnauseam && !message.is_empty() => {
                Next::Done(crate::adnauseam::failed(&message))
            }
            Next::Restore { id, dir, message } if adnauseam => Next::Restore {
                id,
                dir,
                message: crate::adnauseam::failed(&message),
            },
            other => other,
        };
        match next {
            Next::Add(id, dir) => out.profile.add(&id, &dir),
            Next::Done(message) if message.is_empty() => {}
            Next::Done(message) => self.notify(&message, out),
            Next::Restore { id, dir, message } => {
                out.profile.add(&id, &dir);
                self.notify(&message, out);
            }
            Next::Installed { message, disable } => {
                if let Some(id) = disable {
                    out.profile.set_enabled(&id, false);
                }
                if !message.is_empty() {
                    self.notify(&message, out);
                }
            }
        }
    }

    /// Show an install message in the status bar and on every open extensions page.
    fn notify(&mut self, text: &str, out: &mut Ports<'_>) {
        out.shell.set_status(text);
        self.to_extension_pages(
            &Reply::Notice {
                text: text.to_owned(),
            },
            out,
        );
    }

    fn to_extension_pages(&self, reply: &Reply, out: &mut Ports<'_>) {
        self.to_pages(Page::Extensions, reply, out);
    }

    /// Send `reply` to every open tab showing `page`.
    fn to_pages(&self, page: Page, reply: &Reply, out: &mut Ports<'_>) {
        let script = ipc::reply_script(reply);
        let pages: Vec<ViewId> = self
            .tabs
            .iter()
            .filter(|t| internal::page_of(&t.url) == Some(page))
            .filter_map(|t| t.view)
            .collect();
        for view in pages {
            out.engine.eval(view, &script);
        }
    }

    fn extensions_reply(&self) -> Reply {
        let rows: Vec<ipc::ExtensionRow> = self
            .extensions
            .installed()
            .into_iter()
            .map(|l| ipc::ExtensionRow {
                removable: Some(l.id.as_str()) != self.adnauseam().map(|p| p.id),
                id: l.id,
                name: l.name,
                version: l.version,
                enabled: l.enabled,
            })
            .collect();
        let message = rows
            .is_empty()
            .then(|| crate::extensions::NONE_INSTALLED.to_owned());
        Reply::Extensions { rows, message }
    }

    /// Refresh every open extensions page (EXTM-01, EXTM-03, EXTM-04).
    fn send_extensions(&self, out: &mut Ports<'_>) {
        self.to_extension_pages(&self.extensions_reply(), out);
    }

    /// Switch an extension on or off, or remove it after the user confirms (EXTM-03, EXTM-04).
    fn manage(&mut self, id: &str, change: Option<bool>, out: &mut Ports<'_>) {
        if self.extensions.is_installing(id) {
            return self.notify(install::ALREADY_INSTALLING, out);
        }
        let Some(listed) = self.extensions.installed().into_iter().find(|l| l.id == id) else {
            return self.send_extensions(out);
        };
        match change {
            Some(enabled) => out.profile.set_enabled(id, enabled),
            // AdNauseam is switched off, never removed (ADN-04).
            None if Some(id) == self.adnauseam().map(|p| p.id) => self.send_extensions(out),
            None => {
                if out.shell.confirm(&format!("Remove {}?", listed.name)) {
                    out.profile.remove(id);
                } else {
                    self.send_extensions(out);
                }
            }
        }
    }

    /// Open an extension's popup below the Extensions button, closing any other (EXTP-02).
    fn open_popup(&mut self, url: &str, out: &mut Ports<'_>) {
        self.close_popup(out);
        let view = ViewId(self.next_id());
        self.popup = Some(view);
        out.engine.create(view, ViewKind::Popup, url);
    }

    fn close_popup(&mut self, out: &mut Ports<'_>) {
        if let Some(view) = self.popup.take() {
            out.engine.destroy(view);
        }
    }

    /// The Extensions menu (EXT-01, EXTP-01).
    fn extensions_menu(&mut self, out: &mut Ports<'_>) {
        let store_id = self
            .tabs
            .active()
            .and_then(|t| url::Url::parse(&t.url).ok())
            .and_then(|u| crx::store::id_from_store_page(&u));
        let enabled: Vec<_> = self
            .extensions
            .installed()
            .into_iter()
            .filter(|l| l.enabled)
            .collect();
        let mut items: Vec<MenuItem> = enabled
            .iter()
            .map(|l| MenuItem {
                text: l.name.clone(),
                enabled: l.opens().is_some(),
            })
            .collect();
        items.push(MenuItem::new(MENU_INSTALL));
        items.push(MenuItem::new(MENU_MANAGE));
        if store_id.is_some() {
            items.push(MenuItem::new(MENU_ADD_THIS));
        }
        let Some(choice) = out.shell.show_menu(MenuAt::Extensions, &items) else {
            return;
        };
        if let Some(extension) = enabled.get(choice) {
            match extension.opens() {
                Some(Opens::Popup(url)) => self.open_popup(&url, out),
                Some(Opens::Tab(url)) => self.open_tab(Some(self.tabs.active_index()), &url, out),
                None => {}
            }
            return;
        }
        match items.get(choice).map(|i| i.text.as_str()) {
            Some(MENU_INSTALL) | Some(MENU_MANAGE) => self.open_page(Page::Extensions, out),
            Some(MENU_ADD_THIS) => {
                if let Some(id) = store_id {
                    self.install(id.as_str(), out);
                }
            }
            _ => {}
        }
    }

    /// Show an internal page: select a tab that already shows it, or open one.
    fn pages_menu(&mut self, out: &mut Ports<'_>) {
        let items: Vec<MenuItem> = PAGES_MENU.iter().map(|(_, t)| MenuItem::new(t)).collect();
        if let Some(&(page, _)) = out
            .shell
            .show_menu(MenuAt::Pages, &items)
            .and_then(|i| PAGES_MENU.get(i))
        {
            self.open_page(page, out);
        }
    }

    fn open_page(&mut self, page: Page, out: &mut Ports<'_>) {
        let open = self
            .tabs
            .iter()
            .position(|t| internal::page_of(&t.url) == Some(page));
        if let Some(index) = open {
            self.select(index, out);
        } else {
            self.open_tab(Some(self.tabs.active_index()), &page.serve_url(), out);
        }
    }

    pub fn handle(&mut self, event: AppEvent, out: &mut Ports<'_>) {
        match event {
            AppEvent::Action(action) => self.act(action, out),
            AppEvent::Engine(view, event) => self.engine_event(view, event, out),
            AppEvent::Tick => {
                self.update_standby(out);
                self.tick(out);
                self.click_next(out);
                self.revisit_next(out);
                self.check_lists_due(out);
                self.flush(out);
            }
            AppEvent::Ipc { view, source, body } => self.ipc(view, &source, &body, out),
            AppEvent::Job(result) => self.job(result, out),
        }
    }

    /// Start the next click when clicking is on, none is in flight and its time has come;
    /// otherwise arm a wake for that time (NOISE-05, NOISE-09). A link `click_url_ok` refuses is
    /// skipped without a request (NOISE-08).
    /// NOISE-25: a link read in a frame is kept only while a revisit is open, from a page on the
    /// revisit's site, and only when the lists would block the frame or the link in a tab.
    /// Links from the page itself (no frame) pass through unchanged (NOISE-01).
    fn ad_frames(&self, page: &str, ads: Vec<crate::noise::Found>) -> Vec<crate::noise::Found> {
        let revisit_site = self
            .revisit
            .as_ref()
            .map(|(_, url, _)| crate::noise::site(url));
        let on_revisit =
            revisit_site.is_some_and(|s| !s.is_empty() && s == crate::noise::site(page));
        let blocker = self.blocker.borrow();
        let blocked = |url: &str| {
            !matches!(
                blocker.check(url, adblock::Source::Document(page), "sub_frame"),
                adblock::Verdict::Allow
            )
        };
        // A disclosure link is never an ad, in a frame or not (NOISE-25).
        // Outside an ad frame a link is an ad only when the lists block it: ad networks'
        // click links are listed, a cookie banner's privacy pages are not (NOISE-01).
        ads.into_iter()
            .filter(|f| !disclosure(&f.link))
            .filter(|f| match &f.frame {
                None => blocked(&f.link),
                Some(frame) => on_revisit && (blocked(frame) || blocked(&f.link)),
            })
            .collect()
    }

    fn click_next(&mut self, out: &mut Ports<'_>) {
        if self.click_done(out) {
            return;
        }
        let noise = &self.settings.noise;
        // One page in the revisit environment at a time (design: real clicks).
        if !noise.click || self.revisit.is_some() || self.checking.is_some() {
            return;
        }
        let now = out.clock.unix_ms();
        let interval = i64::from(noise.interval_secs) * 1000;
        while let Some((id, url)) = self.vault.next_click() {
            if now < self.click_at {
                let wait = (self.click_at - now).clamp(1, interval);
                out.shell.wake_in(wait as u32);
                return;
            }
            if !crate::noise::click_url_ok(&url) {
                self.vault.skip(id);
                self.dirty.insert(StoreId::Vault);
                continue;
            }
            let page = self
                .vault
                .ads()
                .iter()
                .find(|a| a.id == id)
                .map(|a| a.page.clone())
                .unwrap_or_default();
            let view = ViewId(self.next_id());
            out.engine.create_click(view, &url, &page);
            self.click = Some(ClickRun {
                id,
                view,
                link: url.clone(),
                page,
                at: url,
                ends: now + CLICK_MS,
            });
            out.shell.wake_in(CLICK_MS as u32);
            return;
        }
    }

    /// Close the click's view once its time is up and decide where it landed (NOISE-29).
    /// Returns whether a click is still open.
    fn click_done(&mut self, out: &mut Ports<'_>) -> bool {
        let now = out.clock.unix_ms();
        match &self.click {
            None => return false,
            Some(run) if now < run.ends => {
                out.shell
                    .wake_in((run.ends - now).clamp(1, CLICK_MS) as u32);
                return true;
            }
            Some(_) => {}
        }
        let Some(run) = self.click.take() else {
            return false;
        };
        out.engine.destroy(run.view);
        self.click_outcome(run.id, &run.link, &run.page, &run.at, now, out);
        self.click_at = now + i64::from(self.settings.noise.interval_secs) * 1000;
        // The revisit environment is free again.
        self.revisit_next(out);
        false
    }

    /// Where a click's view was at its end decides its outcome (NOISE-29): clicked, with the
    /// landing site, when that is neither the ad link's site nor the page's; else a failed
    /// attempt (NOISE-18), or skipped when it went to a local address (NOISE-08).
    fn click_outcome(
        &mut self,
        id: u64,
        link: &str,
        page: &str,
        at: &str,
        now: i64,
        out: &mut Ports<'_>,
    ) {
        let landing = crate::noise::host_of(at).filter(|host| {
            let landed = crate::noise::site(&format!("https://{host}/"));
            !landed.is_empty()
                && landed != crate::noise::site(link)
                && landed != crate::noise::site(page)
        });
        // The proxy refuses a local hop, so a click that went local stops there (NOISE-08).
        let result = if crate::noise::click_url_ok(at) {
            landing.ok_or_else(|| {
                crate::noise::ClickError::Failed("did not reach the advertiser".into())
            })
        } else {
            Err(crate::noise::ClickError::Local)
        };
        if result.is_ok() {
            self.stats.clicked(out.clock.local_day(now));
            self.dirty.insert(StoreId::Stats);
        }
        self.vault.clicked(id, result, now);
        self.dirty.insert(StoreId::Vault);
    }

    /// Close the click's view now, counting nothing; a click in a revisit's page ends and the
    /// page loads again (NOISE-09).
    fn stop_click(&mut self, out: &mut Ports<'_>) {
        if let Some(run) = self.click.take() {
            out.engine.destroy(run.view);
        }
        if self.revisit_click.take().is_some()
            && let Some((view, page, started)) = self.revisit.as_mut()
        {
            out.engine.set_visible(*view, false);
            out.engine.navigate(*view, page);
            *started = out.clock.unix_ms();
        }
    }

    /// Clicks in the open revisit's page (NOISE-28): 10 s after each load, the next ad filed
    /// for it, at most 3 per revisit; each shown about a second, open 10 s, then the page
    /// loads again. Returns whether the revisit is held open for a click.
    fn revisit_clicking(&mut self, out: &mut Ports<'_>) -> bool {
        let Some((view, page, started)) = self.revisit.clone() else {
            return false;
        };
        let now = out.clock.unix_ms();
        if let Some(run) = self.revisit_click.as_mut() {
            if !run.hidden && now >= run.hide_at {
                out.engine.set_visible(view, false);
                run.hidden = true;
            }
            if now < run.ends {
                let next = if run.hidden { run.ends } else { run.hide_at };
                out.shell.wake_in((next - now).clamp(1, CLICK_MS) as u32);
                return true;
            }
            let Some(run) = self.revisit_click.take() else {
                return false;
            };
            self.click_outcome(run.id, &run.link, &page, &run.at, now, out);
            out.engine.navigate(view, &page);
            self.revisit_fresh.clear();
            if let Some((_, _, started)) = self.revisit.as_mut() {
                *started = now;
            }
            out.shell.wake_in(CLICK_MS as u32);
            return true;
        }
        let noise = &self.settings.noise;
        if !noise.click || !noise.revisit || self.revisit_clicks >= REVISIT_CLICKS {
            return false;
        }
        let waiting = |id: &u64| {
            self.vault.ads().iter().find(|a| a.id == *id).filter(|a| {
                a.state == crate::noise::State::Waiting && crate::noise::click_url_ok(&a.link)
            })
        };
        // The page reloads after each click with new ads, so an ad found in the current load
        // goes first: one from an earlier load is likely gone (NOISE-28).
        let Some(ad) = self
            .revisit_fresh
            .iter()
            .chain(self.revisit_ads.iter())
            .find_map(waiting)
            .cloned()
        else {
            return false;
        };
        let ready = started + CLICK_MS;
        let end = started + i64::from(noise.revisit_secs) * 1000;
        if now < ready {
            // Held only when the click still fits before the revisit ends.
            if ready < end {
                out.shell.wake_in((ready - now).clamp(1, CLICK_MS) as u32);
                return true;
            }
            return false;
        }
        out.engine
            .revisit_click(view, ad.frame.as_deref(), &ad.link);
        self.revisit_clicks += 1;
        self.revisit_ads.retain(|id| *id != ad.id);
        self.revisit_fresh.retain(|id| *id != ad.id);
        self.revisit_click = Some(RevisitClick {
            id: ad.id,
            link: ad.link,
            from: ad.frame.unwrap_or_else(|| page.clone()),
            at: page,
            hide_at: now + REVISIT_SHOWN_MS,
            ends: now + CLICK_MS,
            hidden: false,
        });
        out.shell.wake_in(REVISIT_SHOWN_MS as u32);
        true
    }

    /// Close the open revisit when its time is up, else start the next due one: one at a time,
    /// at most one start per "Seconds per revisit", only while revisits are on, and when "Only
    /// when idle" is checked only after 2 minutes without input (NOISE-13, NOISE-14). A page is
    /// stamped only when its revisit completes, so one cut short stays due (NOISE-15).
    fn revisit_next(&mut self, out: &mut Ports<'_>) {
        let noise = self.settings.noise.clone();
        let now = out.clock.unix_ms();
        if self.revisit_clicking(out) {
            return;
        }
        if let Some((view, page, started)) = self.revisit.clone() {
            let end = started + i64::from(noise.revisit_secs) * 1000;
            if noise.revisit && now < end {
                out.shell
                    .wake_in((end - now).clamp(1, i64::from(u32::MAX)) as u32);
                return;
            }
            out.engine.destroy(view);
            self.revisit = None;
            if noise.revisit {
                if let Some(host) = crate::noise::host_of(&page) {
                    self.vault
                        .revisit_done(&host, std::mem::take(&mut self.revisit_found));
                }
                self.stamp_revisit(&page, now);
            }
            // The revisit environment is free again: a waiting click may go.
            self.click_next(out);
        }
        // One page in the revisit environment at a time (design: real clicks).
        if !noise.revisit || self.checking.is_some() || self.click.is_some() {
            return;
        }
        if now < self.revisit_at {
            out.shell
                .wake_in((self.revisit_at - now).clamp(1, i64::from(u32::MAX)) as u32);
            return;
        }
        if noise.idle_only && out.shell.idle_ms() < crate::noise::IDLE_MS {
            return;
        }
        if let Some(due) = self.due_revisits().into_iter().find(|d| d.due_at <= now) {
            self.checking = Some(due.page.clone());
            out.jobs.check_public(due.page);
        }
    }

    /// Every site of history with its page to revisit and when, soonest first (NOISE-13).
    /// Paused hosts, sites never clicked and local addresses are left out (design R11).
    fn due_revisits(&self) -> Vec<crate::noise::DueRevisit> {
        let entries = self.history.query("");
        let history: Vec<(&str, i64)> = entries
            .iter()
            .map(|e| (e.url.as_str(), e.last_visit))
            .collect();
        let noise = &self.settings.noise;
        self.vault.due_revisits(
            &history,
            noise.revisit_every_days,
            noise.revisit_page,
            &|host| self.revisit_skip(host),
        )
    }

    /// Sites never revisited: paused with the shield, in "Sites never clicked", or local
    /// (NOISE-13, NOISE-26).
    fn revisit_skip(&self, host: &str) -> bool {
        self.settings.paused_hosts.contains(host)
            || self.settings.noise.never(host)
            || !crate::noise::click_url_ok(&format!("https://{host}/"))
    }

    /// Stamp the site of `page` as revisited at `now` (NOISE-13, NOISE-15).
    fn stamp_revisit(&mut self, page: &str, now: i64) {
        let Some(host) = crate::noise::host_of(page) else {
            return;
        };
        let known: std::collections::BTreeSet<String> = self
            .history
            .query("")
            .iter()
            .filter_map(|e| crate::noise::host_of(&e.url))
            .collect();
        self.vault.revisited(&host, now, &|h| known.contains(h));
        self.dirty.insert(StoreId::Vault);
    }

    pub fn policy(&self) -> MemoryPolicy {
        self.policy
    }

    /// Apply new suspend and discard times to every tab at once (MEM-08).
    pub fn set_policy(&mut self, policy: MemoryPolicy, out: &mut Ports<'_>) {
        self.policy = policy;
        self.tick(out);
    }

    /// Suspend or discard every hidden tab whose time has come (MEM-03, MEM-04).
    fn tick(&mut self, out: &mut Ports<'_>) {
        let now = out.clock.now();
        let active = self.tabs.active_index();
        let policy = self.policy;
        let mut changed = false;
        for (index, tab) in self.tabs.iter_mut().enumerate() {
            if index == active {
                continue;
            }
            let (Some(step), Some(view)) = (policy.decide(tab, now), tab.view) else {
                continue;
            };
            match step {
                MemAction::Suspend => {
                    out.engine.suspend(view);
                    tab.state = ViewState::Suspended;
                }
                MemAction::Discard => {
                    out.engine.destroy(view);
                    tab.view = None;
                    tab.state = ViewState::Discarded;
                    tab.loading = false;
                    changed = true;
                }
            }
        }
        if changed {
            self.show_tabs(out);
        }
    }

    fn act(&mut self, action: Action, out: &mut Ports<'_>) {
        match action {
            Action::Submit(text) => self.submit(&text, out),
            Action::NewTab => {
                self.open_tab(Some(self.tabs.active_index()), NEW_TAB_URL, out);
                out.shell.focus_address(true);
            }
            Action::CloseActive => self.close(self.tabs.active_index(), out),
            Action::CloseAt(index) => self.close(index, out),
            Action::SelectAt(index) => self.select(index, out),
            Action::SelectLast => self.select(self.tabs.len().saturating_sub(1), out),
            Action::NextTab => {
                let n = self.tabs.len().max(1);
                self.select((self.tabs.active_index() + 1) % n, out);
            }
            Action::PrevTab => {
                let n = self.tabs.len().max(1);
                self.select((self.tabs.active_index() + n - 1) % n, out);
            }
            Action::Back => self.with_active_view(out, |out, v| out.engine.back(v)),
            Action::Forward => self.with_active_view(out, |out, v| out.engine.forward(v)),
            Action::Reload => self.with_active_view(out, |out, v| out.engine.reload(v)),
            Action::ReloadOrStop => {
                let loading = self.tabs.active().is_some_and(|t| t.loading);
                self.with_active_view(out, |out, v| {
                    if loading {
                        out.engine.stop(v)
                    } else {
                        out.engine.reload(v)
                    }
                });
            }
            Action::FocusAddress => out.shell.focus_address(true),
            Action::AddressFocused => {
                self.address_focused = true;
                self.address_dirty = false;
            }
            Action::AddressBlurred => {
                self.address_focused = false;
                self.address_dirty = false;
            }
            Action::AddressEdited => self.address_dirty = self.address_focused,
            Action::ToggleKeepAwake(index) => {
                let now = out.clock.now();
                let active = self.tabs.active_index();
                if let Some(tab) = self.tabs.get_mut(index) {
                    tab.keep_awake = !tab.keep_awake;
                    if !tab.keep_awake && index != active {
                        // Its hidden time starts when it is allowed to sleep again.
                        tab.hidden_since = Some(now);
                    }
                }
                self.show_tabs(out);
            }
            Action::ToggleBookmark => self.toggle_bookmark(out),
            Action::OpenExtensionsMenu => self.extensions_menu(out),
            Action::ToggleShield => self.toggle_shield(out),
            Action::OpenPagesMenu => self.pages_menu(out),
            Action::OpenPage(page) => {
                self.open_tab(Some(self.tabs.active_index()), &page.serve_url(), out);
            }
        }
    }

    /// Run a command from an internal page, after checking where it came from (SEC-01).
    fn ipc(&mut self, view: ViewId, source: &str, body: &str, out: &mut Ports<'_>) {
        // A popup may only report its size, never send a command (design N1).
        if Some(view) == self.popup {
            if let Ok(message) = serde_json::from_str::<ipc::PopupMessage>(body) {
                let (w, h) = message.popup_size.clamped();
                out.engine.set_popup_size(view, w, h);
            }
            return;
        }
        // The widget sizes itself to its content like a popup, and is an internal page.
        if Some(view) == self.widget
            && let Ok(message) = serde_json::from_str::<ipc::PopupMessage>(body)
        {
            let (w, h) = message.popup_size.clamped();
            out.engine.set_popup_size(view, w, h);
            return;
        }
        if !ipc::authorize(source) {
            let origin = url::Url::parse(source)
                .map(|u| u.origin().ascii_serialization())
                .unwrap_or_else(|_| source.to_owned());
            // Page addresses are logged at debug level only (OBS-01).
            tracing::warn!("ignored a privileged command from a web page");
            tracing::debug!("the refused command came from {origin}");
            return;
        }
        let command = match serde_json::from_str::<Command>(body) {
            Ok(command) => command,
            Err(e) => {
                tracing::warn!("ignored a malformed command: {e}");
                return;
            }
        };
        // The widget's own commands close it; they answer nothing (NOISE-23).
        let from_widget = Some(view) == self.widget;
        match &command {
            Command::TogglePause | Command::CloseWidget | Command::OpenFromWidget { .. }
                if !from_widget =>
            {
                return;
            }
            Command::TogglePause => {
                self.close_widget(out);
                return self.toggle_pause(out);
            }
            Command::CloseWidget => return self.close_widget(out),
            Command::OpenFromWidget { page } => {
                self.close_widget(out);
                match page.as_str() {
                    "vault" => self.open_page(Page::Vault, out),
                    "settings" => self.open_page(Page::Settings, out),
                    _ => tracing::warn!("the widget asked for an unknown page"),
                }
                return;
            }
            _ => {}
        }
        let reply = match command {
            Command::TogglePause | Command::CloseWidget | Command::OpenFromWidget { .. } => return,
            Command::GetShield => {
                let now = out.clock.unix_ms();
                self.shield_reply(now, out.clock.local_day(now))
            }
            Command::QueryHistory { text } => self.history_reply(text),
            Command::ClearHistory => {
                self.history.clear();
                self.dirty.insert(StoreId::History);
                self.flush(out);
                self.history_reply(String::new())
            }
            Command::ListBookmarks => self.bookmarks_reply(),
            Command::GetVault => self.vault_reply(out.clock.unix_ms()),
            Command::ClearVault => {
                if out
                    .shell
                    .confirm("Remove every collected ad from the vault? Revisits keep their dates.")
                {
                    self.vault.clear();
                    self.dirty.insert(StoreId::Vault);
                    self.flush(out);
                }
                self.vault_reply(out.clock.unix_ms())
            }
            Command::RemoveBookmark { url } => {
                if self.bookmarks.remove(&url) {
                    self.dirty.insert(StoreId::Bookmarks);
                    self.flush(out);
                }
                self.bookmarks_reply()
            }
            Command::ListFilters => self.filters_reply(None),
            Command::AddFilterList { url } => match self.settings.add_list(&url) {
                Ok(_) => {
                    self.list_set_changed(out);
                    self.filters_reply(None)
                }
                Err(e) => self.filters_reply(Some(e)),
            },
            Command::SetFilterListEnabled { url, enabled } => {
                if self.settings.set_list_enabled(&url, enabled) {
                    self.list_set_changed(out);
                }
                self.filters_reply(None)
            }
            Command::UpdateFilterLists => {
                self.filter_job(adblock::Fetch::All, false, out);
                self.filters_reply(None)
            }
            Command::RemoveFilterList { url } => {
                if self.settings.remove_list(&url) {
                    self.filters.rows.retain(|r| r.url != url);
                    self.list_set_changed(out);
                }
                self.filters_reply(None)
            }
            Command::InstallExtension { input } => {
                self.install(&input, out);
                return;
            }
            Command::ListExtensions => self.extensions_reply(),
            Command::SetExtensionEnabled { id, enabled } => {
                self.manage(&id, Some(enabled), out);
                return;
            }
            Command::RemoveExtension { id } => {
                self.manage(&id, None, out);
                return;
            }
            Command::GetSettings => self.settings_reply(None, false),
            Command::GetNoise => Reply::Noise {
                settings: self.settings.noise.clone(),
                error: None,
            },
            Command::SetNoise { key, value } => {
                let was_clicking = self.settings.noise.click;
                let error = self.settings.noise.set(&key, &value).err();
                if error.is_none() {
                    self.dirty.insert(StoreId::Settings);
                    self.flush(out);
                    if was_clicking && !self.settings.noise.click {
                        // Nothing more is sent once clicking is off (NOISE-09).
                        self.stop_click(out);
                    }
                    self.click_next(out);
                    // Revisits switched on or off, or new times, apply at once.
                    self.revisit_next(out);
                }
                Reply::Noise {
                    settings: self.settings.noise.clone(),
                    error,
                }
            }
            Command::SaveSettings { suspend, discard } => {
                let result = self.settings.apply_minutes(&suspend, &discard);
                self.dirty.insert(StoreId::Settings);
                self.flush(out);
                // New times apply to every tab at once (MEM-08).
                self.set_policy(self.settings.policy(), out);
                self.settings_reply(result.err(), result.is_ok())
            }
        };
        out.engine.eval(view, &ipc::reply_script(&reply));
    }

    fn history_reply(&self, text: String) -> Reply {
        let found = self.history.query(&text);
        let message = self
            .history
            .empty_message(&text, found.len())
            .map(str::to_owned);
        let rows = found
            .into_iter()
            .map(|e| HistoryRow {
                url: e.url.clone(),
                title: e.title.clone(),
                last_visit: e.last_visit,
            })
            .collect();
        Reply::History {
            text,
            rows,
            message,
        }
    }

    fn bookmarks_reply(&self) -> Reply {
        let rows = self
            .bookmarks
            .list()
            .into_iter()
            .map(|b| BookmarkRow {
                url: b.url.clone(),
                title: b.title.clone(),
            })
            .collect();
        let message = self
            .bookmarks
            .is_empty()
            .then(|| bookmarks::EMPTY_MESSAGE.to_owned());
        Reply::Bookmarks { rows, message }
    }

    fn filters_reply(&self, error: Option<&str>) -> Reply {
        let lists = self.settings.filter_lists();
        // Lists the last job has not reported on yet (a list just added) show as pending.
        let rows = lists
            .iter()
            .map(|l| {
                self.filters
                    .rows
                    .iter()
                    .find(|r| r.url == l.url)
                    .cloned()
                    .map(|mut r| {
                        r.enabled = l.enabled;
                        r
                    })
                    .unwrap_or_else(|| adblock::ListStatus {
                        url: l.url.clone(),
                        title: crate::filters::title("", &l.url),
                        enabled: l.enabled,
                        default: crate::filters::is_default(&l.url),
                        rules: None,
                        updated_at: 0,
                        error: None,
                    })
            })
            .collect();
        Reply::FilterLists {
            rows,
            engine_mb: mb(self.filters.engine_bytes),
            error: error.map(str::to_owned),
            warning: self.filters.warning.clone(),
            updating: self.filters.running,
            adnauseam: self
                .standby
                .then(|| crate::adnauseam::SETTINGS_NOTE.to_owned()),
        }
    }

    fn send_filters(&self, error: Option<&str>, out: &mut Ports<'_>) {
        self.to_pages(Page::Settings, &self.filters_reply(error), out);
    }

    /// Save the changed list set and rebuild the engine for it (FLT-06, FLT-07, FLT-12).
    fn list_set_changed(&mut self, out: &mut Ports<'_>) {
        self.dirty.insert(StoreId::Settings);
        self.flush(out);
        self.filter_job(adblock::Fetch::MissingOnly, false, out);
    }

    /// Start a filter-list job, or queue it behind the running one (FLT-04).
    /// Start what was queued behind the job that just ended. A list job also regenerates the
    /// companion for the current paused hosts, so it covers a queued regeneration.
    fn next_filter_job(&mut self, out: &mut Ports<'_>) {
        if let Some((fetch, rebuild)) = self.filters.queued.take() {
            self.filters.companion_queued = false;
            self.filter_job(fetch, rebuild, out);
        } else if std::mem::take(&mut self.filters.companion_queued) {
            self.companion_job(out);
        }
    }

    /// The current companion generation runs an earlier build's scripts: write a new one, so
    /// the pages get this build's code (FLT-17).
    pub fn companion_outdated(&mut self, out: &mut Ports<'_>) {
        self.companion_job(out);
    }

    /// Regenerate the companion, or queue it behind the running job (FLT-20).
    fn companion_job(&mut self, out: &mut Ports<'_>) {
        if self.filters.running {
            self.filters.companion_queued = true;
            return;
        }
        self.filters.running = true;
        out.jobs.companion(
            self.settings.filter_lists(),
            self.settings.paused_hosts.clone(),
        );
    }

    fn filter_job(&mut self, fetch: adblock::Fetch, rebuild: bool, out: &mut Ports<'_>) {
        if self.filters.running {
            let (f, r) = self.filters.queued.unwrap_or((fetch, rebuild));
            self.filters.queued = Some((f.max(fetch), r || rebuild));
            return;
        }
        self.filters.running = true;
        out.jobs.filter_lists(
            self.settings.filter_lists(),
            fetch,
            rebuild,
            self.settings.paused_hosts.clone(),
        );
    }

    /// The rows saved by the last refresh, shown until the first job reports (FLT-01), and
    /// when the lists were last checked (FLT-10).
    pub fn set_filter_rows(
        &mut self,
        rows: Vec<adblock::ListStatus>,
        engine_bytes: u64,
        fetched_at: i64,
    ) {
        self.filters.rows = rows;
        self.filters.engine_bytes = engine_bytes;
        self.filters.fetched_at = fetched_at;
    }

    /// Start the weekly check when it falls due while the browser stays open (FLT-10).
    fn check_lists_due(&mut self, out: &mut Ports<'_>) {
        let now = out.clock.unix_ms();
        if !self.filters.started
            || self.filters.running
            || now - self.filters.tick_check_at < LIST_CHECK_EVERY_MS
            || now - self.filters.fetched_at <= adblock::REFRESH_AFTER_MS
        {
            return;
        }
        self.filters.tick_check_at = now;
        self.filter_job(adblock::Fetch::Due, false, out);
    }

    /// The Ad Vault page: newest first, with the maps and totals (NOISE-10, NOISE-11).
    fn vault_reply(&self, now: i64) -> Reply {
        use crate::noise::State;
        let row = |a: &crate::noise::Ad| ipc::VaultRow {
            site: a.site.clone(),
            text: a.text.clone(),
            image: a.image.clone(),
            link: a.link.clone(),
            found_at: a.found_at,
            state: match a.state {
                State::Clicked(_) => "clicked",
                State::Waiting => "waiting",
                State::NotSelected | State::Excluded => "not clicked",
                State::Failed => "failed",
                State::Skipped => "skipped: local address",
            }
            .to_owned(),
            clicked_at: match a.state {
                State::Clicked(at) => Some(at),
                _ => None,
            },
            landing: a.landing.clone(),
        };
        let rows = self.vault.ads().iter().rev().map(row).collect();
        let waiting = self.vault.waiting().into_iter().map(row).collect();
        let noise = &self.settings.noise;
        let next_click_at = noise.click.then(|| self.click_at.max(now));
        let due = self
            .due_revisits()
            .into_iter()
            .map(|d| ipc::DueRow {
                site: d.host,
                page: d.page,
                due_at: d.due_at,
            })
            .collect();
        let (clicked, sites) = self.vault.totals();
        Reply::Vault {
            rows,
            maps: self.vault.maps(now).to_vec(),
            clicked,
            sites,
            waiting,
            next_click_at,
            due,
            revisits_on: noise.revisit,
        }
    }

    fn settings_reply(&self, error: Option<&str>, saved: bool) -> Reply {
        Reply::Settings {
            suspend: self.settings.suspend_minutes,
            discard: self.settings.discard_minutes,
            error: error.map(str::to_owned),
            saved,
        }
    }

    /// Save every store that changed. A failed save keeps the change, retries on the next tick
    /// and on close, and tells the user once per store (DATA-04).
    fn flush(&mut self, out: &mut Ports<'_>) {
        for id in StoreId::ALL {
            if !self.dirty.contains(&id) {
                continue;
            }
            let encoded = match id {
                StoreId::History => serde_json::to_vec(&self.history.to_file()),
                StoreId::Bookmarks => serde_json::to_vec(&self.bookmarks.to_file()),
                StoreId::Settings => serde_json::to_vec(&self.settings),
                StoreId::Vault => serde_json::to_vec(&self.vault),
                StoreId::Stats => serde_json::to_vec(&self.stats),
            };
            let bytes = match encoded {
                Ok(bytes) => bytes,
                Err(e) => {
                    tracing::error!("encoding {} failed: {e}", id.file());
                    continue;
                }
            };
            match out.storage.save(id.file(), &bytes) {
                Ok(()) => {
                    self.dirty.remove(&id);
                    if self.failing.remove(&id) {
                        let next = self.failing.iter().next().map(|f| f.name());
                        out.shell
                            .set_status(&next.map(store::save_failed_message).unwrap_or_default());
                    }
                }
                Err(e) => {
                    tracing::error!("saving {} failed: {e}", id.file());
                    if self.failing.insert(id) {
                        out.shell.set_status(&store::save_failed_message(id.name()));
                    }
                }
            }
        }
    }

    /// Bookmark the active page, or remove its bookmark (BOOK-01, BOOK-02).
    fn toggle_bookmark(&mut self, out: &mut Ports<'_>) {
        let at = out.clock.unix_ms();
        let Some(tab) = self.tabs.active() else {
            return;
        };
        if self.bookmarks.toggle(&tab.url, &tab.title, at).is_some() {
            self.dirty.insert(StoreId::Bookmarks);
            self.flush(out);
        }
        self.show_star(out);
    }

    fn show_star(&self, out: &mut Ports<'_>) {
        let bookmarked = self
            .tabs
            .active()
            .is_some_and(|t| self.bookmarks.contains(&t.url));
        out.shell.set_star(bookmarked);
        // The shield follows the active page too (ADB-08, ADB-09).
        self.show_shield_count(out);
        if self.standby {
            out.shell.set_shield(None);
            out.shell.set_shield_tip(Some(crate::adnauseam::SHIELD_TIP));
            return;
        }
        out.shell.set_shield_tip(None);
        let host = self.tabs.active().and_then(|t| adblock::host_of(&t.url));
        out.shell
            .set_shield(host.map(|h| !self.settings.paused_hosts.contains(&h)));
    }

    /// The active page's blocked count on the shield: none on a page that is not http(s), on
    /// a paused site, or while AdNauseam blocks (NOISE-22).
    fn show_shield_count(&self, out: &mut Ports<'_>) {
        let count = self.tabs.active().and_then(|t| {
            let host = adblock::host_of(&t.url)?;
            let web = t.url.starts_with("http://") || t.url.starts_with("https://");
            (web && !self.standby && !self.settings.paused_hosts.contains(&host))
                .then(|| t.blocked.values().sum())
        });
        out.shell.set_shield_count(count);
    }

    /// The ad blocker the engine's request handler consults (ADB-01).
    /// Whether an install of `id` is still under way.
    pub fn extensions_installing(&self, id: &str) -> bool {
        self.extensions.is_installing(id)
    }

    pub fn blocker(&self) -> Rc<RefCell<AdBlocker>> {
        Rc::clone(&self.blocker)
    }

    /// Load the cached filter engine and start the background refresh it needs (ADB-03,
    /// ADB-04, ADB-05). `due` says whether the lists should be downloaded.
    /// The companion generation the profile loaded at the last run (FLT-17).
    pub fn set_companion(&mut self, current: Option<std::path::PathBuf>) {
        self.companion.current = current;
    }

    /// The profile took or refused a companion generation. A refused one is deleted and the
    /// previous generation is put back; a taken one replaces the previous, which is deleted.
    fn companion_added(&mut self, result: Result<(), String>, out: &mut Ports<'_>) {
        let Some(new) = self.companion.pending.take() else {
            if let Err(e) = result {
                tracing::error!("the previous page protection was refused too: {e}");
            }
            self.reload_when_protected(out);
            return;
        };
        match result {
            Ok(()) => {
                if let Some(old) = self.companion.current.replace(new.clone()) {
                    if old != new {
                        let _ = std::fs::remove_dir_all(old);
                    }
                }
            }
            Err(e) => {
                tracing::error!("page protection was refused: {e}");
                let _ = std::fs::remove_dir_all(&new);
                out.shell.set_status(crate::companion::NOT_UPDATED);
                if let Some(old) = &self.companion.current {
                    self.add_companion(old, out);
                }
            }
        }
        self.reload_when_protected(out);
    }

    /// Use the uBlock Origin resources saved by the last refresh, so stand-ins work from the
    /// first page after a restart (FLT-15, FLT-16). Call before `start_adblock`.
    pub fn use_resources(&mut self, json: &[u8]) {
        if let Err(e) = self.blocker.borrow_mut().set_resources(json) {
            tracing::warn!("the saved uBlock Origin resources failed to load: {e}");
        }
    }

    pub fn start_adblock(&mut self, cached: Option<Vec<u8>>, due: bool, out: &mut Ports<'_>) {
        let loaded = match cached {
            Some(bytes) => match self.blocker.borrow_mut().load(&bytes) {
                Ok(()) => true,
                Err(e) => {
                    tracing::warn!("the cached filter engine failed to load: {e}");
                    false
                }
            },
            None => false,
        };
        self.filters.started = true;
        self.filters.tick_check_at = out.clock.unix_ms();
        if due || !loaded {
            let fetch = if due {
                adblock::Fetch::Due
            } else {
                adblock::Fetch::MissingOnly
            };
            self.filter_job(fetch, !loaded, out);
        }
    }

    /// Pause or resume blocking on the active page's host, then reload it (ADB-08, ADB-09,
    /// ADB-10).
    /// The shield opens the widget, or closes it when open (NOISE-23). It does nothing while
    /// AdNauseam blocks or on a page off the web, where the shield is disabled (ADN-06, ADB-08).
    fn toggle_shield(&mut self, out: &mut Ports<'_>) {
        if self.widget.is_some() {
            return self.close_widget(out);
        }
        if self.standby
            || self
                .tabs
                .active()
                .and_then(|t| adblock::host_of(&t.url))
                .is_none()
        {
            return;
        }
        self.close_popup(out);
        let view = ViewId(self.next_id());
        self.widget = Some(view);
        out.engine
            .create(view, ViewKind::Widget, &Page::Shield.serve_url());
    }

    fn close_widget(&mut self, out: &mut Ports<'_>) {
        if let Some(view) = self.widget.take() {
            out.engine.destroy(view);
        }
    }

    /// The widget's counters, domains, noise status and lists (NOISE-23, NOISE-24).
    fn shield_reply(&self, now: i64, day: i64) -> Reply {
        use crate::noise::State;
        let tab = self.tabs.active();
        let url = tab.map(|t| t.url.as_str()).unwrap_or_default();
        let site = adblock::host_of(url).unwrap_or_default();
        let page_clicked = self
            .vault
            .ads()
            .iter()
            .filter(|a| a.page == url && matches!(a.state, State::Clicked(_)))
            .count() as u64;
        let mut top: Vec<ipc::TopRow> = tab
            .map(|t| {
                t.blocked
                    .iter()
                    .map(|(host, count)| ipc::TopRow {
                        host: host.clone(),
                        count: *count,
                    })
                    .collect()
            })
            .unwrap_or_default();
        top.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.host.cmp(&b.host)));
        top.truncate(5);
        let stats = self.stats.on(day);
        let lists = self
            .settings
            .filter_lists()
            .iter()
            .filter(|l| l.enabled)
            .map(|l| {
                let status = self.filters.rows.iter().find(|r| r.url == l.url);
                ipc::ListRow {
                    title: status
                        .map_or_else(|| crate::filters::title("", &l.url), |r| r.title.clone()),
                    updated_at: status.map_or(0, |r| r.updated_at),
                }
            })
            .collect();
        let noise = &self.settings.noise;
        let sites_due = if noise.revisit {
            self.due_revisits()
                .iter()
                .filter(|d| d.due_at <= now)
                .count()
        } else {
            0
        };
        Reply::Shield {
            paused: self.settings.paused_hosts.contains(&site),
            site,
            page: ipc::Counts {
                blocked: tab.map_or(0, |t| t.blocked.values().map(|n| u64::from(*n)).sum()),
                clicked: page_clicked,
            },
            today: ipc::Counts {
                blocked: stats.blocked_today,
                clicked: stats.clicked_today,
            },
            all: ipc::Counts {
                blocked: stats.blocked_all,
                clicked: stats.clicked_all,
            },
            top,
            clicking: noise.click,
            waiting: self.vault.waiting().len(),
            next_click_at: noise.click.then(|| self.click_at.max(now)),
            sites_due,
            lists,
        }
    }

    /// Pause or resume blocking on the active tab's site (ADB-08, ADB-09), from the widget.
    fn toggle_pause(&mut self, out: &mut Ports<'_>) {
        if self.standby {
            return;
        }
        let Some(host) = self.tabs.active().and_then(|t| adblock::host_of(&t.url)) else {
            return;
        };
        if !self.settings.paused_hosts.remove(&host) {
            self.settings.paused_hosts.insert(host);
        }
        self.blocker
            .borrow_mut()
            .set_paused(&self.settings.paused_hosts);
        self.dirty.insert(StoreId::Settings);
        self.flush(out);
        self.show_star(out);
        // Network blocking follows at once; hiding, scriptlets and stand-ins in the page follow
        // once the companion is regenerated, so the tab reloads then (FLT-20).
        if self.filters.started {
            self.companion.reload = self.tabs.active().and_then(|t| t.view);
            self.companion_job(out);
        } else {
            self.with_active_view(out, |out, v| out.engine.reload(v));
        }
    }

    /// Reload the tab a shield toggle left waiting, once no companion work is left: the new
    /// generation is in, refused, or was never needed.
    fn reload_when_protected(&mut self, out: &mut Ports<'_>) {
        let busy = self.companion.pending.is_some()
            || self.filters.running
            || self.filters.companion_queued
            || self.filters.queued.is_some();
        if busy {
            return;
        }
        if let Some(view) = self.companion.reload.take() {
            out.engine.reload(view);
        }
    }

    fn engine_event(&mut self, view: ViewId, event: EngineEvent, out: &mut Ports<'_>) {
        // A click's view: follow where it goes, a new window included (NOISE-05, NOISE-29).
        if let Some(run) = self.click.as_mut().filter(|r| r.view == view) {
            match event {
                EngineEvent::UrlChanged(url) => run.at = url,
                EngineEvent::NewWindowRequested(url) => {
                    out.engine.navigate_from(view, &url, &run.at)
                }
                _ => {}
            }
            return;
        }
        // The same for a click in a revisit's page (NOISE-28).
        if self.revisit.as_ref().is_some_and(|(v, _, _)| *v == view) {
            if let Some(run) = self.revisit_click.as_mut() {
                match event {
                    EngineEvent::UrlChanged(url) => run.at = url,
                    // Opened by the ad's frame, or by the page for an ad in it.
                    EngineEvent::NewWindowRequested(url) => {
                        out.engine.navigate_from(view, &url, &run.from);
                    }
                    _ => {}
                }
            }
            return;
        }
        if Some(view) == self.popup {
            if event == EngineEvent::PopupClosed {
                self.close_popup(out);
            }
            return;
        }
        // The widget closes on Esc and when it loses activation (NOISE-23).
        if Some(view) == self.widget {
            if event == EngineEvent::PopupClosed {
                self.close_widget(out);
            }
            return;
        }
        let Some(index) = self.tabs.index_of_view(view) else {
            return;
        };
        let is_active = index == self.tabs.active_index();
        match event {
            // Only popups close themselves.
            EngineEvent::PopupClosed => return,
            EngineEvent::Blocked { counts, frames } => {
                let day = out.clock.local_day(out.clock.unix_ms());
                let total: u64 = counts.iter().map(|(_, n)| u64::from(*n)).sum();
                let mut page = None;
                if let Some(tab) = self.tabs.by_view_mut(view) {
                    for (host, n) in counts {
                        *tab.blocked.entry(host).or_insert(0) += n;
                    }
                    page = Some(tab.url.clone());
                }
                // A blocked ad frame puts the tab's site on the revisit list (NOISE-26).
                if frames > 0
                    && let Some(host) = page.as_deref().and_then(crate::noise::host_of)
                    && !self.revisit_skip(&host)
                    && self.vault.ad_seen(&host)
                {
                    self.dirty.insert(StoreId::Vault);
                }
                self.stats.blocked(day, total);
                self.dirty.insert(StoreId::Stats);
                if is_active {
                    self.show_shield_count(out);
                }
                return;
            }
            EngineEvent::NewWindowRequested(url) => {
                self.open_tab(Some(index), &url, out);
                return;
            }
            EngineEvent::TitleChanged(title) => {
                if let Some(tab) = self.tabs.by_view_mut(view) {
                    if self.history.retitle(&tab.url, &title) {
                        self.dirty.insert(StoreId::History);
                    }
                    tab.title = title;
                }
                self.show_tabs(out);
            }
            EngineEvent::UrlChanged(url) => {
                if let Some(tab) = self.tabs.by_view_mut(view) {
                    tab.url = url.clone();
                }
                if is_active && !(self.address_focused && self.address_dirty) {
                    out.shell.set_address(&internal::display(&url));
                }
                if is_active {
                    self.show_star(out);
                }
                self.show_tabs(out);
            }
            EngineEvent::HistoryChanged { can_back, can_fwd } => {
                if let Some(tab) = self.tabs.by_view_mut(view) {
                    tab.can_back = can_back;
                    tab.can_fwd = can_fwd;
                }
            }
            EngineEvent::LoadStarted | EngineEvent::LoadFinished { .. } => {
                let at = out.clock.unix_ms();
                if let Some(tab) = self.tabs.by_view_mut(view) {
                    tab.loading = matches!(event, EngineEvent::LoadStarted);
                    // Each navigation counts from zero (NOISE-22).
                    if event == EngineEvent::LoadStarted {
                        tab.blocked.clear();
                    }
                    // HIST-01, HIST-02; failed loads and non-web pages are skipped (HIST-07).
                    if event == (EngineEvent::LoadFinished { ok: true })
                        && self.history.record(&tab.url, &tab.title, at)
                    {
                        self.dirty.insert(StoreId::History);
                    }
                }
                if is_active && event == EngineEvent::LoadStarted {
                    self.show_shield_count(out);
                }
            }
            EngineEvent::AudioChanged(playing) => {
                let now = out.clock.now();
                if let Some(tab) = self.tabs.by_view_mut(view) {
                    tab.playing_audio = playing;
                    if !playing && !is_active {
                        // The hidden time starts again when the audio stops (MEM-06).
                        tab.hidden_since = Some(now);
                    }
                }
            }
        }
        if is_active {
            self.show_nav(out);
        }
    }

    fn submit(&mut self, text: &str, out: &mut Ports<'_>) {
        let Some(url) = omnibox::resolve(text) else {
            return;
        };
        let Some(tab) = self.tabs.active_mut() else {
            return;
        };
        tab.url = url.clone();
        if let Some(view) = tab.view {
            out.engine.navigate(view, &url);
        }
        self.address_dirty = false;
        out.shell.set_address(&internal::display(&url));
        self.show_star(out);
    }

    /// Open `url` in a new tab directly after the tab at `after`, and make it active.
    fn open_tab(&mut self, after: Option<usize>, url: &str, out: &mut Ports<'_>) {
        self.hide_active(out);
        let id = self.next_id();
        let view = ViewId(id);
        out.engine.create(view, ViewKind::Tab, url);
        self.tabs
            .insert_after(after, Tab::new(TabId(id), Some(view), url));
        self.show_active(out);
    }

    fn close(&mut self, index: usize, out: &mut Ports<'_>) {
        let was_active = index == self.tabs.active_index();
        match self.tabs.remove(index) {
            None => {}
            Some(Closed::Empty(tab)) => {
                if let Some(view) = tab.view {
                    out.engine.destroy(view);
                }
                out.shell.close_window();
            }
            Some(Closed::Remaining(tab)) => {
                if let Some(view) = tab.view {
                    out.engine.destroy(view);
                }
                if was_active {
                    self.show_active(out);
                } else {
                    self.show_tabs(out);
                }
            }
        }
    }

    fn select(&mut self, index: usize, out: &mut Ports<'_>) {
        if index >= self.tabs.len() || index == self.tabs.active_index() {
            return;
        }
        self.hide_active(out);
        self.tabs.set_active(index);
        self.show_active(out);
    }

    fn hide_active(&mut self, out: &mut Ports<'_>) {
        let now = out.clock.now();
        if let Some(tab) = self.tabs.active_mut() {
            tab.hidden_since = Some(now);
            if let Some(view) = tab.view {
                out.engine.set_visible(view, false);
            }
        }
    }

    /// Show the active tab's page, URL, navigation state and the strip (TAB-05). A suspended
    /// page is resumed (MEM-07); a discarded one gets a new web view at its URL (MEM-05).
    fn show_active(&mut self, out: &mut Ports<'_>) {
        self.address_dirty = false;
        let fresh = ViewId(self.next_id + 1);
        let Some(tab) = self.tabs.active_mut() else {
            return;
        };
        tab.hidden_since = None;
        match (tab.state, tab.view) {
            (ViewState::Discarded, _) | (_, None) => {
                out.engine.create(fresh, ViewKind::Tab, &tab.url);
                tab.view = Some(fresh);
                tab.can_back = false;
                tab.can_fwd = false;
                self.next_id += 1;
            }
            (ViewState::Suspended, Some(view)) => {
                out.engine.resume(view);
                out.engine.set_visible(view, true);
            }
            (ViewState::Live, Some(view)) => out.engine.set_visible(view, true),
        }
        tab.state = ViewState::Live;
        let url = internal::display(&tab.url);
        out.shell.set_address(&url);
        self.show_star(out);
        self.show_nav(out);
        self.show_tabs(out);
    }

    fn show_nav(&self, out: &mut Ports<'_>) {
        if let Some(tab) = self.tabs.active() {
            out.shell.set_nav(tab.can_back, tab.can_fwd, tab.loading);
        }
    }

    fn show_tabs(&self, out: &mut Ports<'_>) {
        out.shell
            .set_tabs(&self.tabs.views(), self.tabs.active_index());
    }

    fn with_active_view(&self, out: &mut Ports<'_>, f: impl FnOnce(&mut Ports<'_>, ViewId)) {
        if let Some(view) = self.tabs.active().and_then(|t| t.view) {
            f(out, view);
        }
    }

    fn next_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fakes::Rig;

    fn started() -> (Browser, Rig) {
        let mut rig = Rig::default();
        let mut browser = Browser::new();
        browser.start(&mut rig.ports());
        // The ad networks the tests' ad links go to are on the lists, as real ones are
        // (NOISE-01).
        *browser.blocker().borrow_mut() = AdBlocker::from_rules(TEST_AD_RULES);
        (browser, rig)
    }

    const TEST_AD_RULES: &str = "||ads.example^\n||adclick.example^\n||192.168.0.1^\n||192.168.1.1^\n||printer.local^\n|http://[::1]/\n||onetrust.com^";

    fn act(browser: &mut Browser, rig: &mut Rig, action: Action) {
        browser.handle(AppEvent::Action(action), &mut rig.ports());
    }

    fn engine(browser: &mut Browser, rig: &mut Rig, view: ViewId, event: EngineEvent) {
        browser.handle(AppEvent::Engine(view, event), &mut rig.ports());
    }

    fn submit(browser: &mut Browser, rig: &mut Rig, text: &str) {
        act(browser, rig, Action::Submit(text.to_owned()));
    }

    fn active_view(browser: &Browser) -> ViewId {
        browser
            .tabs()
            .active()
            .and_then(|t| t.view)
            .expect("active view")
    }

    /// A browser with three tabs loaded at site1..site3, the last one active.
    fn three_tabs() -> (Browser, Rig, [ViewId; 3]) {
        let (mut b, mut rig) = started();
        let v1 = active_view(&b);
        submit(&mut b, &mut rig, "site1.example");
        act(&mut b, &mut rig, Action::NewTab);
        let v2 = active_view(&b);
        submit(&mut b, &mut rig, "site2.example");
        act(&mut b, &mut rig, Action::NewTab);
        let v3 = active_view(&b);
        submit(&mut b, &mut rig, "site3.example");
        (b, rig, [v1, v2, v3])
    }

    fn urls(b: &Browser) -> Vec<String> {
        b.tabs().iter().map(|t| t.url.clone()).collect()
    }

    #[test]
    fn tab_01_starts_with_one_active_tab_loading_duckduckgo_and_focused_address_bar() {
        let (browser, rig) = started();
        assert_eq!(rig.shell.tabs.len(), 1);
        assert_eq!(rig.shell.active, 0);
        assert_eq!(browser.tabs().len(), 1);
        let (_, view) = rig.engine.views.iter().next().expect("one view");
        assert_eq!(view.loads, vec!["https://duckduckgo.com/".to_owned()]);
        assert!(view.visible);
        assert_eq!(rig.shell.address, "https://duckduckgo.com/");
        assert!(rig.shell.address_focused);
        assert!(rig.shell.address_selected_all);
    }

    #[test]
    fn tab_02_new_tab_goes_after_the_active_tab_loads_duckduckgo_and_focuses_address() {
        let (mut b, mut rig, [v1, ..]) = three_tabs();
        act(&mut b, &mut rig, Action::SelectAt(0));
        rig.shell.address_focused = false;
        act(&mut b, &mut rig, Action::NewTab);
        assert_eq!(
            urls(&b),
            vec![
                "https://site1.example",
                NEW_TAB_URL,
                "https://site2.example",
                "https://site3.example"
            ]
        );
        assert_eq!(b.tabs().active_index(), 1);
        assert_eq!(rig.shell.active, 1);
        let new_view = active_view(&b);
        assert_eq!(
            rig.engine.view(new_view).loads,
            vec![NEW_TAB_URL.to_owned()]
        );
        assert_eq!(rig.engine.visible(), Some(new_view));
        assert!(!rig.engine.view(v1).visible);
        assert_eq!(rig.shell.address, NEW_TAB_URL);
        assert!(rig.shell.address_focused && rig.shell.address_selected_all);
    }

    #[test]
    fn tab_03_closing_the_active_tab_activates_the_right_one_and_frees_its_view() {
        let (mut b, mut rig, [_, v2, v3]) = three_tabs();
        act(&mut b, &mut rig, Action::SelectAt(1));
        act(&mut b, &mut rig, Action::CloseActive);
        assert!(!rig.engine.views.contains_key(&v2));
        assert_eq!(
            urls(&b),
            vec!["https://site1.example", "https://site3.example"]
        );
        assert_eq!(active_view(&b), v3);
        assert_eq!(rig.engine.visible(), Some(v3));
        assert_eq!(rig.shell.address, "https://site3.example");
        assert_eq!(rig.shell.tabs.len(), 2);
    }

    #[test]
    fn tab_03_closing_the_last_active_tab_activates_the_left_one() {
        let (mut b, mut rig, [_, v2, v3]) = three_tabs();
        act(&mut b, &mut rig, Action::CloseAt(2));
        assert!(!rig.engine.views.contains_key(&v3));
        assert_eq!(active_view(&b), v2);
        assert_eq!(rig.engine.visible(), Some(v2));
    }

    #[test]
    fn tab_03_closing_an_inactive_tab_by_middle_click_keeps_the_active_tab() {
        let (mut b, mut rig, [v1, _, v3]) = three_tabs();
        act(&mut b, &mut rig, Action::CloseAt(0));
        assert!(!rig.engine.views.contains_key(&v1));
        assert_eq!(active_view(&b), v3);
        assert_eq!(rig.shell.active, 1);
        assert_eq!(rig.engine.visible(), Some(v3));
    }

    #[test]
    fn tab_04_closing_the_only_tab_closes_the_window() {
        let (mut b, mut rig) = started();
        act(&mut b, &mut rig, Action::CloseActive);
        assert!(rig.shell.closed);
        assert!(rig.engine.views.is_empty());
    }

    #[test]
    fn tab_05_selecting_a_tab_shows_its_page_url_and_history_state() {
        let (mut b, mut rig, [v1, _, v3]) = three_tabs();
        engine(
            &mut b,
            &mut rig,
            v1,
            EngineEvent::HistoryChanged {
                can_back: true,
                can_fwd: false,
            },
        );
        engine(
            &mut b,
            &mut rig,
            v3,
            EngineEvent::HistoryChanged {
                can_back: false,
                can_fwd: true,
            },
        );
        assert!(!rig.shell.can_back && rig.shell.can_fwd);
        act(&mut b, &mut rig, Action::SelectAt(0));
        assert_eq!(rig.engine.visible(), Some(v1));
        assert_eq!(rig.shell.address, "https://site1.example");
        assert!(rig.shell.can_back && !rig.shell.can_fwd);
        assert_eq!(rig.shell.active, 0);
    }

    #[test]
    fn tab_05_next_previous_and_last_tab_selection_wrap_around() {
        let (mut b, mut rig, [v1, v2, v3]) = three_tabs();
        act(&mut b, &mut rig, Action::NextTab);
        assert_eq!(rig.engine.visible(), Some(v1));
        act(&mut b, &mut rig, Action::PrevTab);
        assert_eq!(rig.engine.visible(), Some(v3));
        act(&mut b, &mut rig, Action::SelectAt(1));
        assert_eq!(rig.engine.visible(), Some(v2));
        act(&mut b, &mut rig, Action::SelectLast);
        assert_eq!(rig.engine.visible(), Some(v3));
        act(&mut b, &mut rig, Action::SelectAt(7));
        assert_eq!(rig.engine.visible(), Some(v3));
    }

    #[test]
    fn tab_06_tab_labels_follow_title_changes() {
        let (mut b, mut rig) = started();
        let v = active_view(&b);
        assert_eq!(rig.shell.tabs[0].label, "duckduckgo.com");
        engine(
            &mut b,
            &mut rig,
            v,
            EngineEvent::TitleChanged("The Rust Programming Language Book".into()),
        );
        assert_eq!(rig.shell.tabs[0].label, "The Rust Programming Language …");
    }

    #[test]
    fn tab_07_new_window_requests_open_a_tab_after_the_opener_and_activate_it() {
        let (mut b, mut rig, [v1, ..]) = three_tabs();
        engine(
            &mut b,
            &mut rig,
            v1,
            EngineEvent::NewWindowRequested("https://popup.example/".into()),
        );
        assert_eq!(urls(&b)[1], "https://popup.example/");
        assert_eq!(b.tabs().active_index(), 1);
        let popup = active_view(&b);
        assert_eq!(
            rig.engine.view(popup).loads,
            vec!["https://popup.example/".to_owned()]
        );
        assert_eq!(rig.engine.visible(), Some(popup));
        assert_eq!(rig.shell.address, "https://popup.example/");
    }

    #[test]
    fn nav_01_navigates_active_tab_to_typed_url_unchanged() {
        let (mut browser, mut rig) = started();
        submit(&mut browser, &mut rig, "https://example.com/a?b=c");
        let view = active_view(&browser);
        assert_eq!(rig.engine.view(view).current(), "https://example.com/a?b=c");
        assert_eq!(rig.shell.address, "https://example.com/a?b=c");
    }

    #[test]
    fn nav_02_navigates_host_like_text_over_https() {
        let (mut browser, mut rig) = started();
        submit(&mut browser, &mut rig, "localhost:8080/app");
        assert_eq!(
            rig.engine.view(active_view(&browser)).current(),
            "https://localhost:8080/app"
        );
    }

    #[test]
    fn nav_03_navigates_other_text_to_a_duckduckgo_search() {
        let (mut browser, mut rig) = started();
        submit(&mut browser, &mut rig, "rust lang");
        assert_eq!(
            rig.engine.view(active_view(&browser)).current(),
            "https://duckduckgo.com/?q=rust%20lang"
        );
    }

    #[test]
    fn nav_04_leaves_the_page_unchanged_for_blank_input() {
        let (mut browser, mut rig) = started();
        submit(&mut browser, &mut rig, "   ");
        assert_eq!(
            rig.engine.view(active_view(&browser)).loads,
            vec![NEW_TAB_URL.to_owned()]
        );
        assert_eq!(rig.shell.address, NEW_TAB_URL);
    }

    #[test]
    fn nav_05_never_loads_typed_javascript() {
        let (mut browser, mut rig) = started();
        submit(&mut browser, &mut rig, "javascript:alert(1)");
        assert_eq!(
            rig.engine.view(active_view(&browser)).current(),
            "https://duckduckgo.com/?q=javascript%3Aalert%281%29"
        );
    }

    #[test]
    fn nav_06_back_forward_and_reload_act_on_the_active_tab_only() {
        let (mut b, mut rig, [v1, v2, v3]) = three_tabs();
        act(&mut b, &mut rig, Action::Back);
        act(&mut b, &mut rig, Action::Back);
        act(&mut b, &mut rig, Action::Forward);
        assert_eq!(rig.engine.view(v3).history_offset, 1);
        act(&mut b, &mut rig, Action::Reload);
        assert_eq!(
            rig.engine.view(v3).loads,
            vec![
                NEW_TAB_URL,
                "https://site3.example",
                "https://site3.example"
            ]
        );
        assert_eq!(rig.engine.view(v1).history_offset, 0);
        assert_eq!(rig.engine.view(v2).loads.len(), 2);
    }

    #[test]
    fn nav_07_reload_control_shows_stop_while_loading_and_stops_the_load() {
        let (mut b, mut rig) = started();
        let v = active_view(&b);
        engine(&mut b, &mut rig, v, EngineEvent::LoadStarted);
        assert!(rig.shell.shows_stop);
        act(&mut b, &mut rig, Action::ReloadOrStop);
        assert!(rig.engine.view(v).stopped);
        assert_eq!(rig.engine.view(v).loads.len(), 1, "stop must not reload");
        engine(&mut b, &mut rig, v, EngineEvent::LoadFinished { ok: false });
        assert!(!rig.shell.shows_stop);
        act(&mut b, &mut rig, Action::ReloadOrStop);
        assert_eq!(
            rig.engine.view(v).loads.len(),
            2,
            "after loading, the control reloads"
        );
    }

    #[test]
    fn nav_07_a_background_tab_loading_does_not_change_the_reload_control() {
        let (mut b, mut rig, [v1, ..]) = three_tabs();
        engine(&mut b, &mut rig, v1, EngineEvent::LoadStarted);
        assert!(!rig.shell.shows_stop);
    }

    #[test]
    fn nav_08_focus_address_focuses_and_selects_the_address_bar() {
        let (mut b, mut rig) = started();
        rig.shell.address_focused = false;
        rig.shell.address_selected_all = false;
        act(&mut b, &mut rig, Action::FocusAddress);
        assert!(rig.shell.address_focused && rig.shell.address_selected_all);
    }

    #[test]
    fn nav_09_url_changes_of_the_active_tab_update_the_address_bar() {
        let (mut b, mut rig) = started();
        let v = active_view(&b);
        engine(
            &mut b,
            &mut rig,
            v,
            EngineEvent::UrlChanged("https://duckduckgo.com/?q=x#top".into()),
        );
        assert_eq!(rig.shell.address, "https://duckduckgo.com/?q=x#top");
    }

    #[test]
    fn nav_09_url_changes_do_not_overwrite_text_the_user_is_editing() {
        let (mut b, mut rig) = started();
        let v = active_view(&b);
        act(&mut b, &mut rig, Action::AddressFocused);
        act(&mut b, &mut rig, Action::AddressEdited);
        rig.shell.address = "half-typed".into();
        engine(
            &mut b,
            &mut rig,
            v,
            EngineEvent::UrlChanged("https://duckduckgo.com/next".into()),
        );
        assert_eq!(rig.shell.address, "half-typed");
        assert_eq!(
            b.tabs().active().map(|t| t.url.as_str()),
            Some("https://duckduckgo.com/next")
        );
    }

    #[test]
    fn nav_09_focused_but_unedited_address_bar_still_follows_the_url() {
        let (mut b, mut rig) = started();
        let v = active_view(&b);
        act(&mut b, &mut rig, Action::AddressFocused);
        engine(
            &mut b,
            &mut rig,
            v,
            EngineEvent::UrlChanged("https://duckduckgo.com/a".into()),
        );
        assert_eq!(rig.shell.address, "https://duckduckgo.com/a");
        act(&mut b, &mut rig, Action::AddressEdited);
        act(&mut b, &mut rig, Action::AddressBlurred);
        engine(
            &mut b,
            &mut rig,
            v,
            EngineEvent::UrlChanged("https://duckduckgo.com/b".into()),
        );
        assert_eq!(rig.shell.address, "https://duckduckgo.com/b");
    }

    #[test]
    fn nav_09_url_changes_of_background_tabs_leave_the_address_bar_alone() {
        let (mut b, mut rig, [v1, ..]) = three_tabs();
        engine(
            &mut b,
            &mut rig,
            v1,
            EngineEvent::UrlChanged("https://site1.example/moved".into()),
        );
        assert_eq!(rig.shell.address, "https://site3.example");
        act(&mut b, &mut rig, Action::SelectAt(0));
        assert_eq!(rig.shell.address, "https://site1.example/moved");
    }

    #[test]
    fn mem_02_creates_web_views_only_for_tabs_never_for_browser_ui() {
        let (mut browser, mut rig, _) = three_tabs();
        submit(&mut browser, &mut rig, "example.com");
        assert_eq!(rig.engine.views.len(), browser.tabs().len());
        assert!(rig.engine.views.values().all(|v| v.kind == ViewKind::Tab));
    }

    use std::time::Duration;

    const MIN: Duration = Duration::from_secs(60);

    fn tick(b: &mut Browser, rig: &mut Rig) {
        b.handle(AppEvent::Tick, &mut rig.ports());
    }

    /// Two tabs: the first loaded at site1 and hidden, the second active.
    fn hidden_first_tab() -> (Browser, Rig, ViewId) {
        let (mut b, mut rig) = started();
        let v1 = active_view(&b);
        submit(&mut b, &mut rig, "site1.example");
        act(&mut b, &mut rig, Action::NewTab);
        (b, rig, v1)
    }

    fn first_state(b: &Browser) -> ViewState {
        b.tabs().get(0).map(|t| t.state).expect("first tab")
    }

    #[test]
    fn mem_03_a_tab_hidden_for_five_minutes_is_suspended_on_the_next_tick() {
        let (mut b, mut rig, v1) = hidden_first_tab();
        rig.clock.advance(5 * MIN - Duration::from_secs(1));
        tick(&mut b, &mut rig);
        assert!(!rig.engine.view(v1).suspended);
        rig.clock.advance(Duration::from_secs(1));
        tick(&mut b, &mut rig);
        assert!(rig.engine.view(v1).suspended);
        assert_eq!(first_state(&b), ViewState::Suspended);
        let active = active_view(&b);
        assert!(
            !rig.engine.view(active).suspended,
            "the active tab is never suspended"
        );
    }

    #[test]
    fn mem_03_the_active_tab_is_never_suspended_however_long_it_is_shown() {
        let (mut b, mut rig) = started();
        let v = active_view(&b);
        rig.clock.advance(120 * MIN);
        tick(&mut b, &mut rig);
        assert!(!rig.engine.view(v).suspended);
        assert!(rig.engine.views.contains_key(&v));
    }

    #[test]
    fn mem_04_a_tab_hidden_for_fifteen_minutes_is_discarded_keeping_url_title_and_position() {
        let (mut b, mut rig, v1) = hidden_first_tab();
        engine(
            &mut b,
            &mut rig,
            v1,
            EngineEvent::TitleChanged("Site one".into()),
        );
        rig.clock.advance(5 * MIN);
        tick(&mut b, &mut rig);
        rig.clock.advance(10 * MIN);
        tick(&mut b, &mut rig);
        assert!(
            !rig.engine.views.contains_key(&v1),
            "the web view is destroyed"
        );
        let tab = b.tabs().get(0).expect("tab keeps its position");
        assert_eq!(tab.state, ViewState::Discarded);
        assert_eq!(tab.view, None);
        assert_eq!(tab.url, "https://site1.example");
        assert_eq!(rig.shell.tabs[0].label, "Site one");
        assert_eq!(rig.shell.tabs.len(), 2);
    }

    #[test]
    fn mem_05_selecting_a_discarded_tab_creates_a_new_view_at_its_last_url() {
        let (mut b, mut rig, v1) = hidden_first_tab();
        rig.clock.advance(15 * MIN);
        tick(&mut b, &mut rig);
        assert!(!rig.engine.views.contains_key(&v1));
        act(&mut b, &mut rig, Action::SelectAt(0));
        let fresh = active_view(&b);
        assert_ne!(fresh, v1);
        assert_eq!(
            rig.engine.view(fresh).loads,
            vec!["https://site1.example".to_owned()]
        );
        assert_eq!(rig.engine.visible(), Some(fresh));
        assert_eq!(first_state(&b), ViewState::Live);
        assert_eq!(rig.shell.address, "https://site1.example");
        engine(
            &mut b,
            &mut rig,
            fresh,
            EngineEvent::TitleChanged("Back again".into()),
        );
        assert_eq!(rig.shell.tabs[0].label, "Back again");
    }

    #[test]
    fn mem_06_a_tab_playing_audio_is_neither_suspended_nor_discarded() {
        let (mut b, mut rig, v1) = hidden_first_tab();
        engine(&mut b, &mut rig, v1, EngineEvent::AudioChanged(true));
        rig.clock.advance(60 * MIN);
        tick(&mut b, &mut rig);
        assert!(rig.engine.views.contains_key(&v1));
        assert!(!rig.engine.view(v1).suspended);
    }

    #[test]
    fn mem_06_the_hidden_time_starts_again_when_the_audio_stops() {
        let (mut b, mut rig, v1) = hidden_first_tab();
        engine(&mut b, &mut rig, v1, EngineEvent::AudioChanged(true));
        rig.clock.advance(60 * MIN);
        engine(&mut b, &mut rig, v1, EngineEvent::AudioChanged(false));
        rig.clock.advance(4 * MIN);
        tick(&mut b, &mut rig);
        assert!(
            !rig.engine.view(v1).suspended,
            "only 4 minutes since the audio stopped"
        );
        rig.clock.advance(MIN);
        tick(&mut b, &mut rig);
        assert!(rig.engine.view(v1).suspended);
    }

    #[test]
    fn mem_07_selecting_a_suspended_tab_resumes_the_same_view() {
        let (mut b, mut rig, v1) = hidden_first_tab();
        rig.clock.advance(5 * MIN);
        tick(&mut b, &mut rig);
        assert!(rig.engine.view(v1).suspended);
        act(&mut b, &mut rig, Action::SelectAt(0));
        assert_eq!(active_view(&b), v1, "the page is kept, not reloaded");
        assert!(!rig.engine.view(v1).suspended);
        assert_eq!(rig.engine.visible(), Some(v1));
        assert_eq!(rig.engine.view(v1).loads.len(), 2, "no extra load");
        assert_eq!(first_state(&b), ViewState::Live);
    }

    #[test]
    fn mem_07_a_resumed_tab_hidden_again_waits_a_full_suspend_time() {
        let (mut b, mut rig, v1) = hidden_first_tab();
        rig.clock.advance(5 * MIN);
        tick(&mut b, &mut rig);
        act(&mut b, &mut rig, Action::SelectAt(0));
        act(&mut b, &mut rig, Action::SelectAt(1));
        rig.clock.advance(4 * MIN);
        tick(&mut b, &mut rig);
        assert!(!rig.engine.view(v1).suspended);
    }

    #[test]
    fn mem_10_a_tab_kept_awake_is_never_suspended_or_discarded_and_shows_as_kept_awake() {
        let (mut b, mut rig, v1) = hidden_first_tab();
        act(&mut b, &mut rig, Action::ToggleKeepAwake(0));
        assert!(rig.shell.tabs[0].kept_awake);
        assert!(!rig.shell.tabs[1].kept_awake);
        rig.clock.advance(60 * MIN);
        tick(&mut b, &mut rig);
        assert!(rig.engine.views.contains_key(&v1));
        assert!(!rig.engine.view(v1).suspended);
    }

    #[test]
    fn mem_10_allowing_the_tab_to_sleep_again_restarts_its_hidden_time() {
        let (mut b, mut rig, v1) = hidden_first_tab();
        act(&mut b, &mut rig, Action::ToggleKeepAwake(0));
        rig.clock.advance(60 * MIN);
        act(&mut b, &mut rig, Action::ToggleKeepAwake(0));
        assert!(!rig.shell.tabs[0].kept_awake);
        tick(&mut b, &mut rig);
        assert!(!rig.engine.view(v1).suspended);
        rig.clock.advance(5 * MIN);
        tick(&mut b, &mut rig);
        assert!(rig.engine.view(v1).suspended);
    }

    #[test]
    fn mem_08_new_times_apply_to_every_tab_at_once() {
        let (mut b, mut rig, v1) = hidden_first_tab();
        rig.clock.advance(2 * MIN);
        tick(&mut b, &mut rig);
        assert!(!rig.engine.view(v1).suspended);
        b.set_policy(MemoryPolicy::from_minutes(1, 2), &mut rig.ports());
        assert!(
            !rig.engine.views.contains_key(&v1),
            "2 minutes hidden reaches the new discard time"
        );
    }

    const INTERNAL_HISTORY: &str = "https://rusty-internal.localhost/history";

    /// Load `url` in the active tab the way the engine reports it.
    fn visit(b: &mut Browser, rig: &mut Rig, url: &str, title: &str, ok: bool) {
        let v = active_view(b);
        submit(b, rig, url);
        engine(b, rig, v, EngineEvent::LoadStarted);
        engine(b, rig, v, EngineEvent::UrlChanged(url.to_owned()));
        engine(b, rig, v, EngineEvent::TitleChanged(title.to_owned()));
        engine(b, rig, v, EngineEvent::LoadFinished { ok });
    }

    fn ipc(b: &mut Browser, rig: &mut Rig, source: &str, body: &str) -> ViewId {
        let view = active_view(b);
        b.handle(
            AppEvent::Ipc {
                view,
                source: source.into(),
                body: body.into(),
            },
            &mut rig.ports(),
        );
        view
    }

    /// The JSON payload of the last reply script sent to `view`.
    fn last_reply(rig: &Rig, view: ViewId) -> serde_json::Value {
        let script = rig.engine.view(view).evals.last().expect("a reply");
        let start = script.find("receive(").expect("call") + "receive(".len();
        let end = script.rfind("); }").expect("end");
        let literal: String = serde_json::from_str(&script[start..end]).expect("literal");
        serde_json::from_str(&literal).expect("json")
    }

    #[test]
    fn hist_01_a_finished_top_level_load_is_recorded_with_title_and_time() {
        let (mut b, mut rig) = started();
        rig.clock.advance(Duration::from_secs(10));
        visit(&mut b, &mut rig, "https://example.com/a", "Example A", true);
        let e = b.history().get("https://example.com/a").expect("recorded");
        assert_eq!(e.title, "Example A");
        assert_eq!(e.last_visit, crate::fakes::FAKE_EPOCH_MS + 10_000);
        assert_eq!(e.visits, 1);
    }

    #[test]
    fn hist_02_revisits_update_one_entry() {
        let (mut b, mut rig) = started();
        visit(&mut b, &mut rig, "https://example.com/", "Old", true);
        rig.clock.advance(MIN);
        visit(&mut b, &mut rig, "https://example.com/", "New", true);
        let e = b.history().get("https://example.com/").expect("entry");
        assert_eq!((e.title.as_str(), e.visits), ("New", 2));
        assert_eq!(e.last_visit, crate::fakes::FAKE_EPOCH_MS + 60_000);
    }

    #[test]
    fn hist_07_failed_loads_and_internal_pages_are_not_recorded() {
        let (mut b, mut rig) = started();
        visit(&mut b, &mut rig, "https://down.example/", "", false);
        visit(&mut b, &mut rig, "rusty://history", "History", true);
        visit(&mut b, &mut rig, "about:blank", "", true);
        assert!(b.history().get("https://down.example/").is_none());
        assert!(b.history().get(INTERNAL_HISTORY).is_none());
        assert!(b.history().is_empty());
    }

    fn with_extensions(dir: &std::path::Path) -> (Browser, Rig) {
        let mut rig = Rig::default();
        let mut b = Browser::new();
        b.set_adnauseam_pin(crate::adnauseam::PIN);
        b.set_extensions_dir(dir.to_path_buf());
        b.start(&mut rig.ports());
        (b, rig)
    }

    fn listed(b: &mut Browser, rig: &mut Rig) {
        b.handle(
            AppEvent::Job(JobResult::Listed(Vec::new())),
            &mut rig.ports(),
        );
    }

    fn adnauseam_folder(dir: &std::path::Path, version: &str) {
        let folder = dir.join(crate::adnauseam::PIN.id);
        std::fs::create_dir_all(&folder).expect("folder");
        let manifest =
            format!(r#"{{"manifest_version":2,"name":"AdNauseam","version":"{version}"}}"#);
        std::fs::write(folder.join("manifest.json"), manifest).expect("manifest");
    }

    #[test]
    fn adn_01_the_first_listing_without_adnauseam_starts_its_pinned_install_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut b, mut rig) = with_extensions(dir.path());
        assert!(
            rig.jobs.pinned.is_empty(),
            "nothing before the profile is listed"
        );
        listed(&mut b, &mut rig);
        assert_eq!(rig.jobs.pinned, vec![crate::adnauseam::PIN]);
        listed(&mut b, &mut rig);
        assert_eq!(rig.jobs.pinned.len(), 1, "later listings start nothing");
    }

    #[test]
    fn adn_01_adn_07_the_pinned_version_installed_is_kept_another_is_replaced() {
        let dir = tempfile::tempdir().expect("tempdir");
        adnauseam_folder(dir.path(), "3.29.6");
        let (mut b, mut rig) = with_extensions(dir.path());
        listed(&mut b, &mut rig);
        assert!(
            rig.jobs.pinned.is_empty(),
            "the pinned release is installed"
        );
        adnauseam_folder(dir.path(), "3.29.5");
        let (mut b, mut rig) = with_extensions(dir.path());
        listed(&mut b, &mut rig);
        assert_eq!(rig.jobs.pinned, vec![crate::adnauseam::PIN]);
    }

    #[test]
    fn adn_02_a_failed_install_says_so_adds_nothing_and_retries_at_the_next_start() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut b, mut rig) = with_extensions(dir.path());
        listed(&mut b, &mut rig);
        let calls = rig.profile.calls.len();
        b.handle(
            AppEvent::Job(JobResult::Prepared {
                id: crate::adnauseam::PIN.extension_id(),
                result: Err("Download failed: HTTP 404".into()),
            }),
            &mut rig.ports(),
        );
        assert_eq!(
            rig.shell.status,
            "AdNauseam could not be installed: Download failed: HTTP 404. Trying again at the next start."
        );
        assert_eq!(rig.profile.calls.len(), calls, "nothing added");
        let (mut b, mut rig) = with_extensions(dir.path());
        listed(&mut b, &mut rig);
        assert_eq!(rig.jobs.pinned.len(), 1, "tried again");
    }

    fn adnauseam_listed(b: &mut Browser, rig: &mut Rig, enabled: bool) {
        let list = vec![crate::extensions::ProfileExtension {
            id: crate::adnauseam::PIN.id.to_owned(),
            name: "AdNauseam".into(),
            enabled,
        }];
        b.handle(AppEvent::Job(JobResult::Listed(list)), &mut rig.ports());
    }

    fn blocks_ad(b: &Browser) -> bool {
        b.blocker().borrow().should_block(
            "https://ads.example/x.js",
            crate::adblock::Source::Document("https://news.example/"),
            "script",
        )
    }

    fn note(b: &Browser) -> Option<String> {
        match b.filters_reply(None) {
            Reply::FilterLists { adnauseam, .. } => adnauseam,
            other => panic!("{other:?}"),
        }
    }

    fn standby_rig() -> (tempfile::TempDir, Browser, Rig) {
        let dir = tempfile::tempdir().expect("tempdir");
        adnauseam_folder(dir.path(), crate::adnauseam::PIN.version);
        let (mut b, rig) = with_extensions(dir.path());
        *b.blocker().borrow_mut() = AdBlocker::from_rules("||ads.example^");
        b.set_companion(Some(dir.path().join("companion-1")));
        (dir, b, rig)
    }

    #[test]
    fn adn_03_adnauseam_takes_over_5_s_after_start_and_hands_back_when_disabled() {
        let (_dir, mut b, mut rig) = standby_rig();
        let companion = crate::companion::id();
        assert_eq!(
            rig.shell.wakes,
            vec![5_000],
            "a wake when the handover is due"
        );
        adnauseam_listed(&mut b, &mut rig, true);
        assert!(blocks_ad(&b), "both block in the first 5 s (Q7)");
        rig.clock.advance(Duration::from_millis(4_999));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert!(blocks_ad(&b));
        rig.clock.advance(Duration::from_millis(1));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert!(!blocks_ad(&b), "AdNauseam alone blocks after 5 s");
        assert!(rig.profile.calls.contains(&format!("remove {companion}")));
        // Switched off in rusty://extensions: Rusty's blocker and its companion come back.
        adnauseam_listed(&mut b, &mut rig, false);
        assert!(blocks_ad(&b));
        assert!(
            rig.profile
                .calls
                .iter()
                .any(|c| c.starts_with(&format!("add {companion} ")))
        );
        // Switched on again later: it takes over at once, the start's 5 s having passed.
        adnauseam_listed(&mut b, &mut rig, true);
        assert!(!blocks_ad(&b));
    }

    #[test]
    fn adn_03_without_an_enabled_adnauseam_rusty_keeps_blocking() {
        let (dir, mut b, mut rig) = standby_rig();
        rig.clock.advance(Duration::from_secs(10));
        adnauseam_listed(&mut b, &mut rig, false);
        assert!(blocks_ad(&b), "disabled");
        std::fs::remove_dir_all(dir.path().join(crate::adnauseam::PIN.id)).expect("rm");
        adnauseam_listed(&mut b, &mut rig, true);
        assert!(blocks_ad(&b), "listed but its folder is gone: not ours");
        let companion = crate::companion::id();
        assert!(!rig.profile.calls.contains(&format!("remove {companion}")));
    }

    #[test]
    fn adn_03_a_fresh_install_gets_its_own_5_s_and_companion_updates_wait() {
        let (dir, mut b, mut rig) = standby_rig();
        rig.clock.advance(Duration::from_secs(60));
        b.handle(
            AppEvent::Job(JobResult::Added {
                id: crate::adnauseam::PIN.extension_id(),
                result: Ok(()),
            }),
            &mut rig.ports(),
        );
        assert_eq!(rig.shell.wakes, vec![5_000, 5_000]);
        adnauseam_listed(&mut b, &mut rig, true);
        assert!(blocks_ad(&b), "both block while the new install starts");
        rig.clock.advance(Duration::from_secs(5));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert!(!blocks_ad(&b));
        // A list refresh while AdNauseam blocks keeps the new generation off the profile.
        let old = dir.path().join("companion-1");
        std::fs::create_dir_all(&old).expect("old");
        let new = dir.path().join("companion-2");
        let companion = crate::companion::id();
        let adds = |rig: &Rig| {
            rig.profile
                .calls
                .iter()
                .filter(|c| c.starts_with(&format!("add {companion} ")))
                .count()
        };
        let before = adds(&rig);
        b.handle(
            AppEvent::Job(JobResult::Companion(Ok(new.clone()))),
            &mut rig.ports(),
        );
        assert_eq!(adds(&rig), before, "not added while AdNauseam blocks");
        assert!(!old.exists(), "the replaced generation is deleted");
        adnauseam_listed(&mut b, &mut rig, false);
        assert_eq!(
            rig.profile.calls.last().map(String::as_str),
            Some(format!("add {companion} {}", new.display()).as_str())
        );
    }

    #[test]
    fn adn_06_while_adnauseam_blocks_the_shield_is_greyed_with_a_tip_and_settings_say_so() {
        let (_dir, mut b, mut rig) = standby_rig();
        submit(&mut b, &mut rig, "https://news.example/");
        assert_eq!(rig.shell.shield, Some(true));
        assert_eq!(note(&b), None);
        adnauseam_listed(&mut b, &mut rig, true);
        rig.clock.advance(Duration::from_secs(5));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(rig.shell.shield, None);
        assert_eq!(
            rig.shell.shield_tip.as_deref(),
            Some("AdNauseam is blocking ads. Use its menu (🧩) to pause it on a site.")
        );
        assert_eq!(
            note(&b).as_deref(),
            Some("AdNauseam is blocking ads; these lists apply while it is switched off.")
        );
        act(&mut b, &mut rig, Action::ToggleShield);
        assert!(
            b.settings.paused_hosts.is_empty(),
            "the shield does nothing"
        );
        adnauseam_listed(&mut b, &mut rig, false);
        assert_eq!(rig.shell.shield, Some(true));
        assert_eq!(rig.shell.shield_tip, None);
        assert_eq!(note(&b), None);
    }

    struct ServeZip(Vec<u8>);

    impl crate::install::Downloader for ServeZip {
        fn fetch(
            &self,
            _: &str,
            _: Option<&str>,
            _: u64,
        ) -> Result<crate::install::Fetched, crate::install::NetError> {
            Ok(crate::install::Fetched::Body {
                bytes: self.0.clone(),
                etag: None,
            })
        }
    }

    fn release_pin(zip: &[u8], version: &'static str) -> crate::adnauseam::Pin {
        use sha2::Digest as _;
        let sha: String = sha2::Sha256::digest(zip)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        crate::adnauseam::Pin {
            id: Box::leak(crx::testing::developer_id().to_string().into_boxed_str()),
            version,
            url: "https://example.test/ext.zip",
            sha256: Box::leak(sha.into_boxed_str()),
            root: "ext.chromium",
        }
    }

    #[test]
    fn adn_04_adn_05_adn_07_a_disabled_adnauseam_stays_off_through_an_upgrade_and_is_never_removed()
    {
        let dir = tempfile::tempdir().expect("tempdir");
        let old = crx::testing::release_zip("ext.chromium", "3.29.5", true);
        let new = crx::testing::release_zip("ext.chromium", "3.29.6", true);
        release_pin(&old, "3.29.5")
            .prepare(&ServeZip(old.clone()), dir.path())
            .expect("old installed");
        let pin = release_pin(&new, "3.29.6");
        let id = pin.extension_id();
        let mut rig = Rig::default();
        let mut b = Browser::new();
        b.set_extensions_dir(dir.path().to_path_buf());
        b.set_adnauseam_pin(pin);
        b.start(&mut rig.ports());
        let disabled = vec![crate::extensions::ProfileExtension {
            id: id.to_string(),
            name: "AdNauseam".into(),
            enabled: false,
        }];
        b.handle(
            AppEvent::Job(JobResult::Listed(disabled.clone())),
            &mut rig.ports(),
        );
        assert_eq!(rig.jobs.pinned, vec![pin], "3.29.5 is replaced by the pin");
        let unpacked = pin.prepare(&ServeZip(new), dir.path()).expect("new");
        b.handle(
            AppEvent::Job(JobResult::Prepared {
                id: id.clone(),
                result: Ok(Box::new(unpacked)),
            }),
            &mut rig.ports(),
        );
        assert!(
            rig.profile
                .calls
                .iter()
                .any(|c| c.starts_with(&format!("add {id} ")))
        );
        b.handle(
            AppEvent::Job(JobResult::Added {
                id: id.clone(),
                result: Ok(()),
            }),
            &mut rig.ports(),
        );
        assert!(
            rig.profile.calls.contains(&format!("enable {id} false")),
            "kept off: {:?}",
            rig.profile.calls
        );
        assert!(
            !rig.profile
                .calls
                .iter()
                .any(|c| c == &format!("enable {id} true"))
        );
        // ADN-04: Remove does nothing; the page offers none.
        b.handle(AppEvent::Job(JobResult::Listed(disabled)), &mut rig.ports());
        rig.shell.confirm_answer = true;
        b.manage(id.as_str(), None, &mut rig.ports());
        assert!(rig.shell.confirms.is_empty(), "not even asked");
        assert!(
            !rig.profile
                .calls
                .iter()
                .any(|c| c.starts_with("remove ") && c.ends_with(id.as_str()))
        );
        match b.extensions_reply() {
            Reply::Extensions { rows, .. } => {
                assert_eq!(rows.len(), 1);
                assert!(!rows[0].removable);
                assert_eq!(rows[0].version, "3.29.6");
            }
            other => panic!("{other:?}"),
        }
    }

    fn found(link: &str) -> crate::noise::Found {
        crate::noise::Found {
            link: link.into(),
            text: Some("ad".into()),
            image: None,
            frame: None,
        }
    }

    /// The companion reports `links` hidden on `page`, which a tab shows (or the revisit).
    fn ads_on(b: &mut Browser, rig: &mut Rig, page: &str, links: &[&str]) {
        let site = crate::noise::site(page);
        let shown = b.tabs.iter().any(|t| crate::noise::site(&t.url) == site)
            || b.revisit
                .as_ref()
                .is_some_and(|(_, url, _)| crate::noise::site(url) == site);
        if !shown && let Some(tab) = b.tabs.by_view_mut(active_view(b)) {
            tab.url = page.to_owned();
        }
        b.handle(
            AppEvent::Job(JobResult::AdsFound {
                page: page.into(),
                ads: links.iter().map(|l| found(l)).collect(),
            }),
            &mut rig.ports(),
        );
    }

    /// Clicks started, as (ad id, link): the click views the engine was asked for (NOISE-05).
    fn clicks(b: &Browser, rig: &Rig) -> Vec<(u64, String)> {
        rig.engine
            .clicks
            .iter()
            .map(|(_, link, _)| {
                let id = b.vault().ads().iter().find(|a| &a.link == link);
                (id.map_or(0, |a| a.id), link.clone())
            })
            .collect()
    }

    /// The open click runs its 10 s: `Ok` lands on an advertiser, any failure stays on the
    /// ad's own link, and `Stopped` does nothing more (its view closed when clicking went off).
    fn clicked(
        b: &mut Browser,
        rig: &mut Rig,
        id: u64,
        result: Result<(), crate::noise::ClickError>,
    ) {
        let Some(view) = b.click.as_ref().filter(|r| r.id == id).map(|r| r.view) else {
            return;
        };
        match result {
            Ok(()) => engine(
                b,
                rig,
                view,
                EngineEvent::UrlChanged("https://shop.example/landing".into()),
            ),
            Err(crate::noise::ClickError::Stopped) => return,
            Err(crate::noise::ClickError::Local) => engine(
                b,
                rig,
                view,
                EngineEvent::UrlChanged("http://192.168.1.1/".into()),
            ),
            Err(_) => {}
        }
        rig.clock.advance(Duration::from_millis(CLICK_MS as u64));
        b.handle(AppEvent::Tick, &mut rig.ports());
    }

    fn state_of(b: &Browser, link: &str) -> crate::noise::State {
        b.vault()
            .ads()
            .iter()
            .find(|a| a.link == link)
            .map(|a| a.state)
            .expect("recorded")
    }

    #[test]
    fn noise_05_one_click_every_30_seconds_oldest_first() {
        let mut rig = Rig::default();
        let mut b = Browser::new();
        b.start(&mut rig.ports());
        *b.blocker().borrow_mut() = AdBlocker::from_rules(TEST_AD_RULES);
        ads_on(
            &mut b,
            &mut rig,
            "https://news.example/",
            &["https://ads.example/1", "https://ads.example/2"],
        );
        let id1 = b.vault().ads()[0].id;
        assert_eq!(
            clicks(&b, &rig),
            vec![(id1, "https://ads.example/1".to_owned())],
            "the oldest at once"
        );
        // One in flight: nothing else starts, even on a tick.
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(clicks(&b, &rig).len(), 1);
        clicked(&mut b, &mut rig, id1, Ok(()));
        assert_eq!(
            state_of(&b, "https://ads.example/1"),
            crate::noise::State::Clicked(crate::fakes::FAKE_EPOCH_MS + CLICK_MS),
            "closed after its 10 s"
        );
        assert_eq!(clicks(&b, &rig).len(), 1, "the next waits 30 s");
        assert_eq!(
            rig.shell.wakes.last(),
            Some(&30_000),
            "a wake is armed for it"
        );
        rig.clock.advance(Duration::from_secs(29));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(clicks(&b, &rig).len(), 1);
        rig.clock.advance(Duration::from_secs(1));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(clicks(&b, &rig)[1].1, "https://ads.example/2");
    }

    #[test]
    fn noise_06_the_share_decides_once_which_ads_are_clicked() {
        let mut rig = Rig::default();
        let mut b = Browser::new();
        b.start(&mut rig.ports());
        *b.blocker().borrow_mut() = AdBlocker::from_rules(TEST_AD_RULES);
        let mut settings = b.settings().clone();
        settings.noise.share_percent = 40;
        b.set_settings(settings);
        rig.clock.roll.set(0.39);
        ads_on(
            &mut b,
            &mut rig,
            "https://news.example/",
            &["https://ads.example/in"],
        );
        rig.clock.roll.set(0.40);
        ads_on(
            &mut b,
            &mut rig,
            "https://news.example/",
            &["https://ads.example/out"],
        );
        assert_eq!(
            state_of(&b, "https://ads.example/in"),
            crate::noise::State::Waiting
        );
        assert_eq!(
            state_of(&b, "https://ads.example/out"),
            crate::noise::State::NotSelected
        );
        assert_eq!(clicks(&b, &rig).len(), 1);
        assert_eq!(clicks(&b, &rig)[0].1, "https://ads.example/in");
    }

    #[test]
    fn noise_07_ads_on_a_never_clicked_site_or_its_subdomains_are_never_clicked() {
        let mut rig = Rig::default();
        let mut b = Browser::new();
        b.start(&mut rig.ports());
        *b.blocker().borrow_mut() = AdBlocker::from_rules(TEST_AD_RULES);
        let mut settings = b.settings().clone();
        settings.noise.never_click = vec!["news.example".into()];
        b.set_settings(settings);
        ads_on(
            &mut b,
            &mut rig,
            "https://news.example/",
            &["https://ads.example/1"],
        );
        ads_on(
            &mut b,
            &mut rig,
            "https://www.news.example/",
            &["https://ads.example/2"],
        );
        ads_on(
            &mut b,
            &mut rig,
            "https://othernews.example/",
            &["https://ads.example/3"],
        );
        assert_eq!(
            state_of(&b, "https://ads.example/1"),
            crate::noise::State::Excluded
        );
        assert_eq!(
            state_of(&b, "https://ads.example/2"),
            crate::noise::State::Excluded
        );
        assert_eq!(
            clicks(&b, &rig)
                .iter()
                .map(|c| c.1.as_str())
                .collect::<Vec<_>>(),
            ["https://ads.example/3"]
        );
    }

    #[test]
    fn noise_08_a_link_to_a_local_address_is_skipped_without_a_request() {
        let mut rig = Rig::default();
        let mut b = Browser::new();
        b.start(&mut rig.ports());
        *b.blocker().borrow_mut() = AdBlocker::from_rules(TEST_AD_RULES);
        ads_on(
            &mut b,
            &mut rig,
            "https://news.example/",
            &[
                "http://192.168.1.1/admin",
                "http://printer.local/",
                "http://[::1]/",
                "https://ads.example/ok",
            ],
        );
        for l in [
            "http://192.168.1.1/admin",
            "http://printer.local/",
            "http://[::1]/",
        ] {
            assert_eq!(state_of(&b, l), crate::noise::State::Skipped, "{l}");
        }
        assert_eq!(
            clicks(&b, &rig)
                .iter()
                .map(|c| c.1.as_str())
                .collect::<Vec<_>>(),
            ["https://ads.example/ok"]
        );
        // A redirect or a lookup the shell refuses ends the click as skipped.
        let id = clicks(&b, &rig)[0].0;
        clicked(&mut b, &mut rig, id, Err(crate::noise::ClickError::Local));
        assert_eq!(
            state_of(&b, "https://ads.example/ok"),
            crate::noise::State::Skipped
        );
    }

    #[test]
    fn noise_09_while_clicking_is_off_nothing_is_clicked_but_ads_are_collected() {
        let mut rig = Rig::default();
        let mut b = Browser::new();
        b.start(&mut rig.ports());
        *b.blocker().borrow_mut() = AdBlocker::from_rules(TEST_AD_RULES);
        let mut settings = b.settings().clone();
        settings.noise.click = false;
        b.set_settings(settings);
        ads_on(
            &mut b,
            &mut rig,
            "https://news.example/",
            &["https://ads.example/1"],
        );
        rig.clock.advance(Duration::from_secs(3600));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert!(clicks(&b, &rig).is_empty());
        assert_eq!(
            state_of(&b, "https://ads.example/1"),
            crate::noise::State::Waiting
        );
        // A click stopped mid-way counts no attempt and stays waiting.
        let id = b.vault().ads()[0].id;
        clicked(&mut b, &mut rig, id, Err(crate::noise::ClickError::Stopped));
        assert_eq!(b.vault().ads()[0].attempts, 0);
        assert_eq!(
            state_of(&b, "https://ads.example/1"),
            crate::noise::State::Waiting
        );
    }

    #[test]
    fn noise_05_a_click_opens_the_ad_link_in_a_hidden_view_with_its_page_as_referrer() {
        let (mut b, mut rig) = started();
        ads_on(
            &mut b,
            &mut rig,
            "https://news.example/story",
            &["https://ads.example/1"],
        );
        let (view, link, referrer) = rig.engine.clicks[0].clone();
        assert_eq!(
            (link.as_str(), referrer.as_str()),
            ("https://ads.example/1", "https://news.example/story")
        );
        assert_eq!(rig.engine.views[&view].kind, ViewKind::Revisit);
        assert!(b.tabs().iter().all(|t| t.view != Some(view)), "no tab");
        // Whatever the click opens, a new window included, loads in the same view.
        engine(
            &mut b,
            &mut rig,
            view,
            EngineEvent::NewWindowRequested("https://shop.example/offer".into()),
        );
        assert_eq!(
            rig.engine.views[&view].loads.last().map(String::as_str),
            Some("https://shop.example/offer")
        );
        assert_eq!(
            rig.engine.referrers.last().map(String::as_str),
            Some("https://ads.example/1"),
            "from the page that opened it"
        );
        assert_eq!(b.tabs().len(), 1, "no tab opened for it");
        rig.clock.advance(Duration::from_millis(9_999));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert!(rig.engine.views.contains_key(&view), "open for 10 s");
        rig.clock.advance(Duration::from_millis(1));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert!(!rig.engine.views.contains_key(&view), "then closed");
    }

    #[test]
    fn noise_05_no_click_opens_while_a_revisit_is_open_and_no_revisit_while_a_click_is() {
        let (mut b, mut rig) = revisiting();
        visited(&mut b, &rig, "https://a.example/");
        visited(&mut b, &rig, "https://b.example/");
        rig.clock.advance(DAY);
        b.handle(AppEvent::Tick, &mut rig.ports());
        public(&mut b, &mut rig, "https://a.example/", true);
        assert_eq!(revisit_views(&rig).len(), 1);
        let mut settings = b.settings().clone();
        settings.noise.click = true;
        b.set_settings(settings);
        // Filed from a tab on another site: an on-time click, not one in the revisit's page.
        ads_on(
            &mut b,
            &mut rig,
            "https://other.example/",
            &["https://ads.example/1"],
        );
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert!(rig.engine.clicks.is_empty(), "waits for the revisit");
        rig.clock.advance(Duration::from_secs(60));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(rig.engine.clicks.len(), 1, "goes once the revisit closed");
        assert_eq!(
            rig.jobs.public_checks,
            ["https://a.example/"],
            "b.example is due, but waits while the click is open"
        );
        rig.clock.advance(Duration::from_millis(CLICK_MS as u64));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(
            rig.jobs.public_checks.last().map(String::as_str),
            Some("https://b.example/"),
            "and starts once it closed"
        );
    }

    #[test]
    fn noise_27_noise_28_a_revisit_that_lands_on_another_host_of_its_site_is_still_on_it() {
        let (mut b, mut rig) = revisiting();
        visited(&mut b, &rig, "https://news.example/");
        rig.clock.advance(DAY);
        b.handle(AppEvent::Tick, &mut rig.ports());
        public(&mut b, &mut rig, "https://news.example/", true);
        let mut settings = b.settings().clone();
        settings.noise.click = true;
        b.set_settings(settings);
        *b.blocker().borrow_mut() =
            AdBlocker::from_rules(&format!("||frames.example^\n{TEST_AD_RULES}"));
        // The site redirected the revisit to www.
        b.handle(
            AppEvent::Job(JobResult::AdsFound {
                page: "https://www.news.example/".into(),
                ads: vec![crate::noise::Found {
                    link: "https://ads.example/1".into(),
                    text: None,
                    image: None,
                    frame: Some("https://frames.example/slot".into()),
                }],
            }),
            &mut rig.ports(),
        );
        rig.clock.advance(Duration::from_secs(10));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(rig.engine.revisit_clicks.len(), 1, "clicked in the page");
        // The revisit ends; it found an ad, so the site keeps its 3 tries.
        rig.clock.advance(Duration::from_secs(120));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(b.vault().ad_sites().get("news.example"), Some(&3));
    }

    #[test]
    fn noise_28_after_a_reload_an_ad_of_the_new_load_is_clicked_before_an_older_one() {
        let (mut b, mut rig) = revisiting();
        visited(&mut b, &rig, "https://news.example/");
        b.handle(AppEvent::Tick, &mut rig.ports());
        public(&mut b, &mut rig, "https://news.example/", true);
        let view = revisit_views(&rig)[0];
        let mut settings = b.settings().clone();
        settings.noise.click = true;
        b.set_settings(settings);
        ads_on(
            &mut b,
            &mut rig,
            "https://news.example/",
            &["https://ads.example/1", "https://ads.example/2"],
        );
        rig.clock.advance(Duration::from_secs(10));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(
            rig.engine.revisit_clicks.last().map(|c| c.2.as_str()),
            Some("https://ads.example/1")
        );
        rig.clock.advance(Duration::from_secs(10));
        b.handle(AppEvent::Tick, &mut rig.ports());
        // The page loaded again: ad 2 is gone, ad 3 is new and ad 1's link is seen again.
        ads_on(
            &mut b,
            &mut rig,
            "https://news.example/",
            &["https://ads.example/3"],
        );
        rig.clock.advance(Duration::from_secs(10));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(
            rig.engine
                .revisit_clicks
                .last()
                .map(|c| (c.0, c.2.as_str())),
            Some((view, "https://ads.example/3")),
            "the ad on the page now, not ad 2 from the load before"
        );
    }

    #[test]
    fn noise_01_outside_an_ad_frame_only_a_link_the_lists_block_is_an_ad() {
        let (mut b, mut rig) = started();
        ads_on(
            &mut b,
            &mut rig,
            "https://news.example/",
            &[
                // A hidden cookie banner's privacy page: not on the lists.
                "https://www.example-privacy.example/policy",
                "https://ads.example/1",
            ],
        );
        let links: Vec<&str> = b.vault().ads().iter().map(|a| a.link.as_str()).collect();
        assert_eq!(links, ["https://ads.example/1"]);
    }

    #[test]
    fn noise_05_a_page_no_tab_shows_such_as_a_click_landing_files_no_ad() {
        let (mut b, mut rig) = started();
        b.handle(
            AppEvent::Job(JobResult::AdsFound {
                page: "https://shop.example/landing".into(),
                ads: vec![found("https://ads.example/2")],
            }),
            &mut rig.ports(),
        );
        assert!(b.vault().ads().is_empty());
    }

    #[test]
    fn noise_25_a_disclosure_link_outside_an_ad_frame_is_not_an_ad() {
        let (mut b, mut rig) = started();
        ads_on(
            &mut b,
            &mut rig,
            "https://news.example/",
            &[
                "https://adssettings.google.com/whythisad?source=display",
                "https://www.outbrain.com/what-is/default/en",
                "https://popup.taboola.com/policies/en",
                // A consent manager's page, which some lists do block.
                "https://www.onetrust.com/solutions/consent-and-preferences/",
                "https://ads.example/1",
            ],
        );
        let links: Vec<&str> = b.vault().ads().iter().map(|a| a.link.as_str()).collect();
        assert_eq!(links, ["https://ads.example/1"]);
    }

    #[test]
    fn noise_28_a_revisit_clicks_up_to_3_of_its_ads_in_the_page_10_s_after_each_load() {
        let (mut b, mut rig) = revisiting();
        visited(&mut b, &rig, "https://news.example/");
        rig.clock.advance(DAY);
        b.handle(AppEvent::Tick, &mut rig.ports());
        public(&mut b, &mut rig, "https://news.example/", true);
        let view = revisit_views(&rig)[0];
        let mut settings = b.settings().clone();
        settings.noise.click = true;
        b.set_settings(settings);
        // The lists block the ad frames, so the links read in them are ads (NOISE-25).
        *b.blocker().borrow_mut() =
            AdBlocker::from_rules(&format!("||frames.example^\n{TEST_AD_RULES}"));
        let ad = |link: &str, frame: Option<&str>| crate::noise::Found {
            link: link.into(),
            text: None,
            image: None,
            frame: frame.map(str::to_owned),
        };
        b.handle(
            AppEvent::Job(JobResult::AdsFound {
                page: "https://news.example/".into(),
                ads: vec![
                    ad("https://ads.example/1", Some("https://frames.example/slot")),
                    ad("https://ads.example/2", None),
                    ad("https://ads.example/3", Some("https://frames.example/b")),
                    ad("https://ads.example/4", None),
                ],
            }),
            &mut rig.ports(),
        );
        rig.clock.advance(Duration::from_millis(9_999));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert!(
            rig.engine.revisit_clicks.is_empty(),
            "the page is open 10 s first"
        );
        rig.clock.advance(Duration::from_millis(1));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(
            rig.engine.revisit_clicks,
            [(
                view,
                Some("https://frames.example/slot".to_owned()),
                "https://ads.example/1".to_owned()
            )],
            "at the frame the ad was found in"
        );
        assert!(rig.engine.views[&view].visible, "shown for the click");
        rig.clock.advance(Duration::from_secs(1));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert!(
            !rig.engine.views[&view].visible,
            "and hidden a second later"
        );
        // What the click opens, a new window included, loads in the same view.
        engine(
            &mut b,
            &mut rig,
            view,
            EngineEvent::NewWindowRequested("https://click.ads.example/r".into()),
        );
        assert_eq!(
            rig.engine.views[&view].loads.last().map(String::as_str),
            Some("https://click.ads.example/r")
        );
        assert_eq!(
            rig.engine.referrers.last().map(String::as_str),
            Some("https://frames.example/slot"),
            "from the frame that opened it"
        );
        engine(
            &mut b,
            &mut rig,
            view,
            EngineEvent::UrlChanged("https://shop.example/sale".into()),
        );
        rig.clock.advance(Duration::from_secs(9));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(state_of(&b, "https://ads.example/1").clone(), {
            crate::noise::State::Clicked(crate::ports::Clock::unix_ms(&rig.clock))
        });
        assert_eq!(b.vault().ads()[0].landing.as_deref(), Some("shop.example"));
        assert_eq!(
            rig.engine.views[&view].loads.last().map(String::as_str),
            Some("https://news.example/"),
            "then the page loads again for the next ad"
        );
        // The next two, 10 s after each load; one that went nowhere is a failed attempt.
        for (link, frame) in [
            ("https://ads.example/2", None),
            ("https://ads.example/3", Some("https://frames.example/b")),
        ] {
            rig.clock.advance(Duration::from_secs(10));
            b.handle(AppEvent::Tick, &mut rig.ports());
            assert_eq!(
                rig.engine.revisit_clicks.last(),
                Some(&(view, frame.map(str::to_owned), link.to_owned()))
            );
            rig.clock.advance(Duration::from_secs(10));
            b.handle(AppEvent::Tick, &mut rig.ports());
            assert_eq!(state_of(&b, link), crate::noise::State::Waiting, "{link}");
        }
        assert!(
            rig.engine.clicks.is_empty(),
            "no click view while the revisit is open"
        );
        // Three at most: the fourth waits for an on-time click once the revisit closed.
        rig.clock.advance(Duration::from_secs(60));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(rig.engine.revisit_clicks.len(), 3);
        assert!(
            revisit_views(&rig).iter().all(|v| *v != view),
            "the revisit closed"
        );
        assert_eq!(
            rig.engine.clicks.first().map(|c| c.1.as_str()),
            Some("https://ads.example/4"),
            "on-time clicks go on, the failed ones behind it (NOISE-18)"
        );
    }

    #[test]
    fn noise_29_a_click_counts_only_where_it_reached_the_advertiser() {
        let (mut b, mut rig) = started();
        ads_on(
            &mut b,
            &mut rig,
            "https://news.example/",
            &["https://click.ads.example/1"],
        );
        let id = b.vault().ads()[0].id;
        let view = rig.engine.clicks[0].0;
        // Still on the ad network's site after 10 s: not a click.
        engine(
            &mut b,
            &mut rig,
            view,
            EngineEvent::UrlChanged("https://www.ads.example/track".into()),
        );
        rig.clock.advance(Duration::from_millis(CLICK_MS as u64));
        b.handle(AppEvent::Tick, &mut rig.ports());
        let ad = &b.vault().ads()[0];
        assert_eq!(ad.state, crate::noise::State::Waiting, "tried again later");
        assert_eq!((ad.attempts, ad.landing.as_deref()), (1, None));
        assert_eq!(b.stats().clicked_all, 0, "not counted");
        // Back on the ad's own page: not a click either.
        rig.clock.advance(Duration::from_secs(30));
        b.handle(AppEvent::Tick, &mut rig.ports());
        let view = rig.engine.clicks[1].0;
        engine(
            &mut b,
            &mut rig,
            view,
            EngineEvent::UrlChanged("https://news.example/next".into()),
        );
        rig.clock.advance(Duration::from_millis(CLICK_MS as u64));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(b.vault().ads()[0].attempts, 2);
        // Through the redirects to the advertiser: clicked, with where it landed.
        rig.clock.advance(Duration::from_secs(30));
        b.handle(AppEvent::Tick, &mut rig.ports());
        let view = rig.engine.clicks[2].0;
        for hop in [
            "https://click.ads.example/1?r=2",
            "https://track.other.example/r",
            "https://www.shop.example/sale",
        ] {
            engine(&mut b, &mut rig, view, EngineEvent::UrlChanged(hop.into()));
        }
        rig.clock.advance(Duration::from_millis(CLICK_MS as u64));
        b.handle(AppEvent::Tick, &mut rig.ports());
        let ad = &b.vault().ads()[0];
        assert!(matches!(ad.state, crate::noise::State::Clicked(_)));
        assert_eq!(ad.landing.as_deref(), Some("www.shop.example"));
        assert_eq!(b.stats().clicked_all, 1);
        let vault = ipc(
            &mut b,
            &mut rig,
            &Page::Vault.serve_url(),
            r#"{"cmd":"getVault"}"#,
        );
        let row = &last_reply(&rig, vault)["rows"][0];
        assert_eq!(row["landing"], "www.shop.example");
        assert_eq!(row["state"], "clicked");
        let _ = id;
    }

    #[test]
    fn noise_18_a_failed_click_is_retried_later_and_failed_after_3_attempts() {
        let mut rig = Rig::default();
        let mut b = Browser::new();
        b.start(&mut rig.ports());
        *b.blocker().borrow_mut() = AdBlocker::from_rules(TEST_AD_RULES);
        ads_on(
            &mut b,
            &mut rig,
            "https://news.example/",
            &["https://ads.example/bad", "https://ads.example/good"],
        );
        let bad = b.vault().ads()[0].id;
        let fail = || Err(crate::noise::ClickError::Failed("HTTP 503".into()));
        clicked(&mut b, &mut rig, bad, fail());
        rig.clock.advance(Duration::from_secs(30));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(
            clicks(&b, &rig)[1].1,
            "https://ads.example/good",
            "a later turn, behind the others"
        );
        let good = clicks(&b, &rig)[1].0;
        clicked(&mut b, &mut rig, good, Ok(()));
        for _ in 0..2 {
            rig.clock.advance(Duration::from_secs(30));
            b.handle(AppEvent::Tick, &mut rig.ports());
            assert_eq!(clicks(&b, &rig).last().map(|c| c.0), Some(bad));
            clicked(&mut b, &mut rig, bad, fail());
        }
        assert_eq!(
            state_of(&b, "https://ads.example/bad"),
            crate::noise::State::Failed
        );
        rig.clock.advance(Duration::from_secs(60));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(clicks(&b, &rig).len(), 4, "no fourth attempt");
    }

    #[test]
    fn noise_01_ads_the_companion_reports_go_into_the_vault_and_are_saved() {
        let mut rig = Rig::default();
        let mut b = Browser::new();
        b.start(&mut rig.ports());
        *b.blocker().borrow_mut() = AdBlocker::from_rules(TEST_AD_RULES);
        // A tab shows the page the companion reports from.
        let view = active_view(&b);
        if let Some(tab) = b.tabs.by_view_mut(view) {
            tab.url = "https://news.example/story".into();
        }
        b.handle(
            AppEvent::Job(JobResult::AdsFound {
                page: "https://news.example/story".into(),
                ads: vec![crate::noise::Found {
                    link: "https://ads.example/click?id=1".into(),
                    text: Some("Buy".into()),
                    image: None,
                    frame: None,
                }],
            }),
            &mut rig.ports(),
        );
        assert_eq!(b.vault().ads().len(), 1);
        assert_eq!(b.vault().ads()[0].site, "news.example");
        b.handle(AppEvent::Tick, &mut rig.ports());
        let saved = rig
            .storage
            .files
            .get("vault.json")
            .expect("saved on the tick");
        let back: crate::noise::Vault = serde_json::from_slice(saved).expect("vault json");
        assert_eq!(back, *b.vault());
    }

    #[test]
    fn noise_04_the_channel_file_is_written_into_each_companion_generation_before_it_is_added() {
        let dir = tempfile::tempdir().expect("tempdir");
        let current = dir.path().join("companion-1");
        let next = dir.path().join("companion-2");
        std::fs::create_dir_all(&current).expect("current");
        std::fs::create_dir_all(&next).expect("next");
        let mut rig = Rig::default();
        let mut b = Browser::new();
        b.set_companion(Some(current.clone()));
        b.set_noise_channel(crate::noise::channel_json(4242, "secret"));
        let read = |d: &std::path::Path| std::fs::read_to_string(d.join("noise.json")).ok();
        assert_eq!(
            read(&current).as_deref(),
            Some(r#"{"port":4242,"token":"secret"}"#)
        );
        b.start(&mut rig.ports());
        b.handle(
            AppEvent::Job(JobResult::Companion(Ok(next.clone()))),
            &mut rig.ports(),
        );
        assert_eq!(read(&next), read(&current), "written before the add");
        assert!(
            rig.profile
                .calls
                .iter()
                .any(|c| c.starts_with("add ") && c.contains("companion-2"))
        );
    }

    #[test]
    fn noise_16_an_installed_adnauseam_is_removed_with_its_folder_and_never_downloaded() {
        let dir = tempfile::tempdir().expect("tempdir");
        let folder = dir.path().join(crate::adnauseam::PIN.id);
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(
            folder.join("manifest.json"),
            r#"{"manifest_version":2,"name":"AdNauseam","version":"3.29.6"}"#,
        )
        .expect("manifest");
        let mut rig = Rig::default();
        let mut b = Browser::new();
        *b.blocker().borrow_mut() = AdBlocker::from_rules("||ads.example^");
        b.set_extensions_dir(dir.path().to_path_buf());
        b.start(&mut rig.ports());
        let listing = vec![crate::extensions::ProfileExtension {
            id: crate::adnauseam::PIN.id.to_owned(),
            name: "AdNauseam".into(),
            enabled: true,
        }];
        b.handle(
            AppEvent::Job(JobResult::Listed(listing.clone())),
            &mut rig.ports(),
        );
        b.handle(AppEvent::Job(JobResult::Listed(listing)), &mut rig.ports());
        let removes: Vec<_> = rig
            .profile
            .calls
            .iter()
            .filter(|c| c.starts_with("remove "))
            .collect();
        assert_eq!(
            removes,
            vec![&format!("remove {}", crate::adnauseam::PIN.id)],
            "asked once"
        );
        assert!(rig.jobs.pinned.is_empty(), "nothing downloads AdNauseam");
        b.handle(
            AppEvent::Job(JobResult::Removed {
                id: crate::adnauseam::PIN.id.to_owned(),
                result: Ok(()),
            }),
            &mut rig.ports(),
        );
        assert!(!folder.exists(), "its folder is deleted");
        rig.clock.advance(std::time::Duration::from_secs(10));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert!(blocks_ad(&b), "Rusty's blocker never stands by");
        assert_eq!(rig.shell.shield_tip, None);
        assert_eq!(note(&b), None);
    }

    #[test]
    fn cli_01_addresses_on_the_command_line_open_one_tab_each_the_last_active() {
        let mut rig = Rig::default();
        let mut b = Browser::new();
        let args = ["example.com", "  ", "rust lang"].map(str::to_owned);
        b.start_with(&args, &mut rig.ports());
        assert_eq!(rig.shell.tabs.len(), 2, "a blank argument opens nothing");
        let loads: Vec<_> = rig
            .engine
            .views
            .values()
            .map(|v| v.loads.first().cloned().unwrap_or_default())
            .collect();
        assert!(
            loads.contains(&"https://example.com".to_owned()),
            "{loads:?}"
        );
        assert!(
            loads
                .iter()
                .any(|u| u.starts_with("https://duckduckgo.com/?q=rust"))
        );
        assert!(
            rig.shell
                .address
                .starts_with("https://duckduckgo.com/?q=rust")
        );
        let (_, rig) = started();
        assert_eq!(rig.shell.tabs.len(), 1, "no arguments: the new-tab page");
    }

    #[test]
    fn menu_01_the_pages_button_lists_every_internal_page_and_opens_the_one_chosen() {
        let (mut b, mut rig) = started();
        act(&mut b, &mut rig, Action::OpenPagesMenu);
        assert_eq!(rig.shell.menu_at, Some(MenuAt::Pages));
        let shown: Vec<_> = rig.shell.menu.iter().map(|i| i.text.clone()).collect();
        assert_eq!(
            shown,
            vec![
                "History\tCtrl+H",
                "Bookmarks",
                "Ad Vault",
                "Extensions",
                "Settings"
            ]
        );
        assert_eq!(rig.shell.tabs.len(), 1, "closing the menu opens nothing");
        let pages: Vec<_> = PAGES_MENU.iter().map(|(p, _)| *p).collect();
        assert_eq!(
            pages.len(),
            Page::ALL.len(),
            "every internal page is listed"
        );
        for (n, (page, text)) in PAGES_MENU.iter().enumerate() {
            rig.shell.menu_pick = Some((*text).to_owned());
            act(&mut b, &mut rig, Action::OpenPagesMenu);
            assert_eq!(rig.shell.address, page.display_url());
            assert_eq!(rig.shell.tabs.len(), n + 2, "{text} opens in a new tab");
        }
        rig.shell.menu_pick = Some("Bookmarks".to_owned());
        act(&mut b, &mut rig, Action::OpenPagesMenu);
        assert_eq!(rig.shell.address, "rusty://bookmarks");
        assert_eq!(
            rig.shell.tabs.len(),
            PAGES_MENU.len() + 1,
            "an open page is selected, not opened twice"
        );
        act(&mut b, &mut rig, Action::OpenExtensionsMenu);
        assert_eq!(rig.shell.menu_at, Some(MenuAt::Extensions));
    }

    #[test]
    fn hist_04_the_history_page_lists_newest_first_and_searches() {
        let (mut b, mut rig) = started();
        visit(&mut b, &mut rig, "https://rust-lang.org/", "Rust", true);
        rig.clock.advance(MIN);
        visit(&mut b, &mut rig, "https://news.example/", "News", true);
        act(&mut b, &mut rig, Action::OpenPage(Page::History));
        assert_eq!(rig.shell.address, "rusty://history");
        let view = ipc(
            &mut b,
            &mut rig,
            INTERNAL_HISTORY,
            r#"{"cmd":"queryHistory","text":""}"#,
        );
        let reply = last_reply(&rig, view);
        let urls: Vec<_> = reply["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|r| r["url"].clone())
            .collect();
        assert_eq!(
            urls,
            vec!["https://news.example/", "https://rust-lang.org/"]
        );
        ipc(
            &mut b,
            &mut rig,
            INTERNAL_HISTORY,
            r#"{"cmd":"queryHistory","text":"RUST"}"#,
        );
        let reply = last_reply(&rig, view);
        assert_eq!(reply["rows"].as_array().map(Vec::len), Some(1));
        assert_eq!(reply["rows"][0]["title"], "Rust");
    }

    #[test]
    fn hist_05_clear_history_deletes_everything_and_saves() {
        let (mut b, mut rig) = started();
        visit(&mut b, &mut rig, "https://a.example/", "A", true);
        act(&mut b, &mut rig, Action::OpenPage(Page::History));
        let view = ipc(
            &mut b,
            &mut rig,
            INTERNAL_HISTORY,
            r#"{"cmd":"clearHistory"}"#,
        );
        assert!(b.history().is_empty());
        assert_eq!(
            rig.storage.json(HISTORY_FILE)["entries"],
            serde_json::json!([])
        );
        assert_eq!(last_reply(&rig, view)["message"], "No history yet");
    }

    #[test]
    fn hist_06_the_page_gets_the_empty_and_no_match_messages() {
        let (mut b, mut rig) = started();
        act(&mut b, &mut rig, Action::OpenPage(Page::History));
        let view = ipc(
            &mut b,
            &mut rig,
            INTERNAL_HISTORY,
            r#"{"cmd":"queryHistory","text":""}"#,
        );
        assert_eq!(last_reply(&rig, view)["message"], "No history yet");
        b.history.record("https://a.example/", "A", 1);
        ipc(
            &mut b,
            &mut rig,
            INTERNAL_HISTORY,
            r#"{"cmd":"queryHistory","text":"zzz"}"#,
        );
        assert_eq!(last_reply(&rig, view)["message"], "No matches");
    }

    #[test]
    fn sec_01_commands_from_other_origins_are_ignored() {
        let (mut b, mut rig) = started();
        visit(&mut b, &mut rig, "https://a.example/", "A", true);
        for source in [
            "https://evil.example/",
            "http://rusty-internal.localhost/history",
            "https://rusty-internal.localhost:8080/history",
            "https://rusty-internal.localhost.evil.example/",
        ] {
            let view = ipc(&mut b, &mut rig, source, r#"{"cmd":"clearHistory"}"#);
            assert!(
                rig.engine.view(view).evals.is_empty(),
                "no reply to {source}"
            );
        }
        assert!(
            b.history().get("https://a.example/").is_some(),
            "history untouched"
        );
    }

    #[test]
    fn sec_01_malformed_commands_from_the_internal_origin_are_ignored() {
        let (mut b, mut rig) = started();
        visit(&mut b, &mut rig, "https://a.example/", "A", true);
        let view = ipc(
            &mut b,
            &mut rig,
            INTERNAL_HISTORY,
            r#"{"cmd":"deleteEverything"}"#,
        );
        assert!(rig.engine.view(view).evals.is_empty());
        assert!(!b.history().is_empty());
    }

    #[test]
    fn nav_10_internal_pages_show_and_open_as_rusty_urls() {
        let (mut b, mut rig) = started();
        submit(&mut b, &mut rig, "rusty://history");
        let v = active_view(&b);
        assert_eq!(rig.engine.view(v).current(), INTERNAL_HISTORY);
        assert_eq!(rig.shell.address, "rusty://history");
        engine(
            &mut b,
            &mut rig,
            v,
            EngineEvent::UrlChanged(INTERNAL_HISTORY.into()),
        );
        assert_eq!(rig.shell.address, "rusty://history");
    }

    #[test]
    fn data_01_history_is_saved_on_the_tick_and_on_shutdown() {
        let (mut b, mut rig) = started();
        visit(&mut b, &mut rig, "https://a.example/", "A", true);
        assert!(rig.storage.files.is_empty(), "visits are batched");
        tick(&mut b, &mut rig);
        assert_eq!(
            rig.storage.json(HISTORY_FILE)["entries"]
                .as_array()
                .map(Vec::len),
            Some(1)
        );
        visit(&mut b, &mut rig, "https://b.example/", "B", true);
        b.shutdown(&mut rig.ports());
        assert_eq!(
            rig.storage.json(HISTORY_FILE)["entries"]
                .as_array()
                .map(Vec::len),
            Some(2)
        );
        let attempts = rig.storage.attempts;
        tick(&mut b, &mut rig);
        assert_eq!(
            rig.storage.attempts, attempts,
            "nothing to save, nothing written"
        );
    }

    #[test]
    fn data_04_a_failed_save_keeps_the_change_retries_and_tells_the_user_once() {
        let (mut b, mut rig) = started();
        rig.storage.fail = true;
        visit(&mut b, &mut rig, "https://a.example/", "A", true);
        tick(&mut b, &mut rig);
        assert_eq!(rig.shell.status, "History could not be saved; retrying");
        rig.shell.status.clear();
        tick(&mut b, &mut rig);
        assert_eq!(rig.storage.attempts, 2, "retried on the next tick");
        assert_eq!(rig.shell.status, "", "the message is shown once");
        assert!(
            b.history().get("https://a.example/").is_some(),
            "kept in memory"
        );
        rig.storage.fail = false;
        rig.shell.status = "History could not be saved; retrying".into();
        b.shutdown(&mut rig.ports());
        assert!(
            rig.storage.files.contains_key(HISTORY_FILE),
            "saved on close"
        );
        assert_eq!(rig.shell.status, "", "cleared once the save succeeds");
    }

    const INTERNAL_BOOKMARKS: &str = "https://rusty-internal.localhost/bookmarks";
    const INTERNAL_SETTINGS: &str = "https://rusty-internal.localhost/settings";

    #[test]
    fn book_01_the_star_bookmarks_the_page_and_fills() {
        let (mut b, mut rig) = started();
        visit(&mut b, &mut rig, "https://a.example/", "Page A", true);
        assert!(!rig.shell.star);
        act(&mut b, &mut rig, Action::ToggleBookmark);
        assert!(rig.shell.star);
        let saved = rig.storage.json("bookmarks.json");
        assert_eq!(saved["items"][0]["url"], "https://a.example/");
        assert_eq!(saved["items"][0]["title"], "Page A");
        assert_eq!(saved["items"][0]["added"], crate::fakes::FAKE_EPOCH_MS);
    }

    #[test]
    fn book_02_the_star_on_a_bookmarked_page_removes_it_and_empties() {
        let (mut b, mut rig) = started();
        visit(&mut b, &mut rig, "https://a.example/", "A", true);
        act(&mut b, &mut rig, Action::ToggleBookmark);
        act(&mut b, &mut rig, Action::ToggleBookmark);
        assert!(!rig.shell.star);
        assert!(b.bookmarks().is_empty());
        assert_eq!(
            rig.storage.json("bookmarks.json")["items"],
            serde_json::json!([])
        );
    }

    #[test]
    fn book_02_the_star_follows_the_active_tab_and_its_url() {
        let (mut b, mut rig) = started();
        visit(&mut b, &mut rig, "https://a.example/", "A", true);
        act(&mut b, &mut rig, Action::ToggleBookmark);
        act(&mut b, &mut rig, Action::NewTab);
        assert!(!rig.shell.star, "the new tab's page is not bookmarked");
        act(&mut b, &mut rig, Action::SelectAt(0));
        assert!(rig.shell.star);
        visit(&mut b, &mut rig, "https://b.example/", "B", true);
        assert!(!rig.shell.star);
    }

    #[test]
    fn book_03_keeps_one_bookmark_per_url_across_tabs() {
        let (mut b, mut rig) = started();
        visit(&mut b, &mut rig, "https://a.example/", "A", true);
        act(&mut b, &mut rig, Action::ToggleBookmark);
        act(&mut b, &mut rig, Action::NewTab);
        visit(&mut b, &mut rig, "https://a.example/", "A", true);
        assert!(rig.shell.star, "already bookmarked from the other tab");
        assert_eq!(b.bookmarks().len(), 1);
    }

    #[test]
    fn book_04_the_bookmarks_page_lists_newest_first_and_deletes() {
        let (mut b, mut rig) = started();
        visit(&mut b, &mut rig, "https://old.example/", "Old", true);
        act(&mut b, &mut rig, Action::ToggleBookmark);
        rig.clock.advance(MIN);
        visit(&mut b, &mut rig, "https://new.example/", "New", true);
        act(&mut b, &mut rig, Action::ToggleBookmark);
        act(&mut b, &mut rig, Action::OpenPage(Page::Bookmarks));
        assert_eq!(rig.shell.address, "rusty://bookmarks");
        let view = ipc(
            &mut b,
            &mut rig,
            INTERNAL_BOOKMARKS,
            r#"{"cmd":"listBookmarks"}"#,
        );
        let reply = last_reply(&rig, view);
        assert_eq!(reply["rows"][0]["title"], "New");
        assert_eq!(reply["rows"][1]["title"], "Old");
        ipc(
            &mut b,
            &mut rig,
            INTERNAL_BOOKMARKS,
            r#"{"cmd":"removeBookmark","url":"https://new.example/"}"#,
        );
        let reply = last_reply(&rig, view);
        assert_eq!(reply["rows"].as_array().map(Vec::len), Some(1));
        assert!(!b.bookmarks().contains("https://new.example/"));
        assert_eq!(
            rig.storage.json("bookmarks.json")["items"]
                .as_array()
                .map(Vec::len),
            Some(1)
        );
    }

    #[test]
    fn book_05_the_empty_bookmarks_page_explains_the_star() {
        let (mut b, mut rig) = started();
        act(&mut b, &mut rig, Action::OpenPage(Page::Bookmarks));
        let view = ipc(
            &mut b,
            &mut rig,
            INTERNAL_BOOKMARKS,
            r#"{"cmd":"listBookmarks"}"#,
        );
        assert_eq!(
            last_reply(&rig, view)["message"],
            "No bookmarks yet - use the star in the toolbar"
        );
    }

    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    fn public(b: &mut Browser, rig: &mut Rig, url: &str, ok: bool) {
        b.handle(
            AppEvent::Job(JobResult::Public {
                url: url.into(),
                ok,
            }),
            &mut rig.ports(),
        );
    }

    fn revisit_views(rig: &Rig) -> Vec<ViewId> {
        rig.engine
            .views
            .iter()
            .filter(|(_, v)| v.kind == ViewKind::Revisit)
            .map(|(id, _)| *id)
            .collect()
    }

    /// Clicking off, so only revisits act.
    fn revisiting() -> (Browser, Rig) {
        let (mut b, rig) = started();
        let mut settings = b.settings().clone();
        settings.noise.click = false;
        b.set_settings(settings);
        (b, rig)
    }

    /// The user visited `url` now (a tab's load put it in history), and a tab blocked an ad
    /// frame there, so its site is on the revisit list (NOISE-26).
    fn visited(b: &mut Browser, rig: &Rig, url: &str) {
        let at = crate::ports::Clock::unix_ms(&rig.clock);
        b.history.record(url, "page", at);
        if let Some(host) = crate::noise::host_of(url) {
            b.vault.ad_seen(&host);
        }
    }

    #[test]
    fn noise_26_a_tab_that_blocks_an_ad_frame_puts_its_site_on_the_revisit_list() {
        let (mut b, mut rig) = revisiting();
        visit(&mut b, &mut rig, "https://plain.example/a", "Plain", true);
        let tab = active_view(&b);
        let report = |frames| EngineEvent::Blocked {
            counts: vec![("ads.example".to_owned(), 2)],
            frames,
        };
        engine(&mut b, &mut rig, tab, report(0));
        assert!(
            b.vault().ad_sites().is_empty(),
            "blocks that are not frames add nothing"
        );
        visit(&mut b, &mut rig, "https://news.example/story", "News", true);
        engine(&mut b, &mut rig, tab, report(1));
        assert_eq!(
            b.vault().ad_sites().keys().collect::<Vec<_>>(),
            ["news.example"],
            "the tab's site, not the ad's"
        );
        // A paused site is never put on the list.
        let mut settings = b.settings().clone();
        settings.paused_hosts.insert("paused.example".into());
        b.set_settings(settings);
        visit(&mut b, &mut rig, "https://paused.example/", "Paused", true);
        engine(&mut b, &mut rig, tab, report(1));
        assert_eq!(b.vault().ad_sites().len(), 1);
        // Only listed sites are due: plain.example is in history but not on the list.
        rig.clock.advance(DAY);
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(rig.jobs.public_checks, ["https://news.example/story"]);
    }

    #[test]
    fn noise_27_a_full_revisit_with_no_ad_takes_a_try_and_one_with_an_ad_gives_them_back() {
        let (mut b, mut rig) = revisiting();
        visited(&mut b, &rig, "https://news.example/story");
        let run = |b: &mut Browser, rig: &mut Rig, ad: bool| {
            rig.clock.advance(DAY);
            b.handle(AppEvent::Tick, &mut rig.ports());
            public(b, rig, "https://news.example/story", true);
            if ad {
                b.handle(
                    AppEvent::Job(JobResult::AdsFound {
                        page: "https://news.example/story".into(),
                        ads: vec![crate::noise::Found {
                            link: format!(
                                "https://ads.example/c?{}",
                                crate::ports::Clock::unix_ms(&rig.clock)
                            ),
                            text: Some("Buy".into()),
                            image: None,
                            frame: None,
                        }],
                    }),
                    &mut rig.ports(),
                );
            }
            rig.clock.advance(Duration::from_secs(60));
            b.handle(AppEvent::Tick, &mut rig.ports());
            assert!(revisit_views(rig).is_empty(), "closed");
        };
        run(&mut b, &mut rig, false);
        run(&mut b, &mut rig, false);
        assert_eq!(b.vault().ad_sites()["news.example"], 1);
        run(&mut b, &mut rig, true);
        assert_eq!(b.vault().ad_sites()["news.example"], 3);
        for _ in 0..3 {
            run(&mut b, &mut rig, false);
        }
        assert!(
            b.vault().ad_sites().is_empty(),
            "three in a row without an ad"
        );
        let checks = rig.jobs.public_checks.len();
        rig.clock.advance(DAY * 2);
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(rig.jobs.public_checks.len(), checks, "no longer revisited");
    }

    #[test]
    fn noise_25_links_in_ad_frames_are_filed_only_during_a_revisit_of_that_site() {
        let (mut b, mut rig) = revisiting();
        *b.blocker().borrow_mut() = AdBlocker::from_rules("||adframe.example^\n||adclick.example^");
        let framed = |link: &str, frame: &str| crate::noise::Found {
            link: link.into(),
            text: Some("Buy".into()),
            image: None,
            frame: Some(frame.into()),
        };
        let post = |b: &mut Browser, rig: &mut Rig, page: &str| {
            b.handle(
                AppEvent::Job(JobResult::AdsFound {
                    page: page.into(),
                    ads: vec![
                        // An ad frame (the lists block its address) with a link to an advertiser.
                        framed(
                            "https://shop.example/offer",
                            "https://adframe.example/f.html",
                        ),
                        // A frame the lists allow, whose link the lists block: an ad link.
                        framed("https://adclick.example/c?id=7", "https://embed.example/w"),
                        // A frame and a link the lists allow: a widget, not an ad.
                        framed("https://social.example/p", "https://embed.example/w"),
                        // The ad's "Why this ad?" and help links: disclosures, not ads.
                        framed(
                            "https://adssettings.google.com/whythisad?source=display",
                            "https://adframe.example/f.html",
                        ),
                        framed(
                            "https://support.google.com/adsense/troubleshooter/1631343",
                            "https://adframe.example/f.html",
                        ),
                    ],
                }),
                &mut rig.ports(),
            );
        };
        visited(&mut b, &rig, "https://news.example/a");
        // In a tab the user browses, nothing from frames is filed.
        post(&mut b, &mut rig, "https://news.example/a");
        assert!(b.vault().ads().is_empty(), "frames of a browsed page");
        rig.clock.advance(DAY);
        b.handle(AppEvent::Tick, &mut rig.ports());
        public(&mut b, &mut rig, "https://news.example/a", true);
        assert_eq!(revisit_views(&rig).len(), 1);
        // A post from another site while the revisit is open is not filed either.
        post(&mut b, &mut rig, "https://other.example/");
        assert!(b.vault().ads().is_empty(), "frames of another site's page");
        post(&mut b, &mut rig, "https://www.news.example/a?x=1");
        let mut links: Vec<_> = b.vault().ads().iter().map(|a| a.link.as_str()).collect();
        links.sort_unstable();
        assert_eq!(
            links,
            [
                "https://adclick.example/c?id=7",
                "https://shop.example/offer"
            ],
            "the ad frame's link and the blocked link, not the widget's"
        );
        let ad = &b.vault().ads()[0];
        assert_eq!(ad.site, "news.example");
        assert_eq!(ad.text.as_deref(), Some("Buy"));
        // NOISE-02: the same links again are not recorded twice.
        post(&mut b, &mut rig, "https://www.news.example/a?x=1");
        assert_eq!(b.vault().ads().len(), 2);
    }

    #[test]
    fn noise_13_a_visited_site_is_revisited_hidden_for_60_s_a_day_later_one_at_a_time() {
        let (mut b, mut rig) = revisiting();
        // Both were revisited before, so the next revisit waits a day (a first one would
        // be due at once, Q39).
        for host in ["a.example", "b.example"] {
            b.vault.revisited(host, 0, &|_| true);
        }
        visited(&mut b, &rig, "https://a.example/x");
        rig.clock.advance(Duration::from_secs(1));
        visited(&mut b, &rig, "https://b.example/");
        rig.clock.advance(DAY - Duration::from_secs(2));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert!(rig.jobs.public_checks.is_empty(), "not a day yet");
        rig.clock.advance(Duration::from_secs(1));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(
            rig.jobs.public_checks,
            ["https://a.example/x"],
            "the oldest due first, its latest page"
        );
        public(&mut b, &mut rig, "https://a.example/x", true);
        let open = revisit_views(&rig);
        assert_eq!(open.len(), 1);
        assert_eq!(rig.engine.views[&open[0]].loads, ["https://a.example/x"]);
        let tabs = b.tabs().len();
        assert!(b.tabs().iter().all(|t| t.view != Some(open[0])), "no tab");
        assert_eq!(rig.shell.wakes.last(), Some(&60_000));
        rig.clock.advance(Duration::from_secs(59));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(revisit_views(&rig).len(), 1, "open for 60 s");
        assert_eq!(rig.jobs.public_checks.len(), 1, "one at a time");
        rig.clock.advance(Duration::from_secs(1));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert!(revisit_views(&rig).is_empty(), "closed after 60 s");
        assert_eq!(
            b.vault().revisits()["a.example"],
            crate::ports::Clock::unix_ms(&rig.clock)
        );
        assert_eq!(rig.jobs.public_checks.len(), 2, "then the next due site");
        assert_eq!(rig.jobs.public_checks[1], "https://b.example/");
        assert_eq!(b.tabs().len(), tabs, "and the revisit added no history");
        assert!(b.history.get("https://a.example/x").is_some());
        // Ads found during a revisit are recorded like any others.
        public(&mut b, &mut rig, "https://b.example/", true);
        ads_on(
            &mut b,
            &mut rig,
            "https://b.example/",
            &["https://ads.example/3"],
        );
        assert!(
            b.vault()
                .ads()
                .iter()
                .any(|a| a.link == "https://ads.example/3")
        );
    }

    #[test]
    fn noise_13_paused_never_clicked_and_local_sites_are_not_revisited() {
        let (mut b, mut rig) = revisiting();
        let mut settings = b.settings().clone();
        settings.paused_hosts.insert("paused.example".into());
        settings.noise.never_click = vec!["never.example".into()];
        b.set_settings(settings);
        for url in [
            "https://paused.example/",
            "https://www.never.example/",
            "http://192.168.0.1/",
            "http://localhost:8080/",
            "https://ok.example/",
        ] {
            visited(&mut b, &rig, url);
        }
        rig.clock.advance(DAY * 2);
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(rig.jobs.public_checks, ["https://ok.example/"]);
    }

    #[test]
    fn noise_13_the_revisit_page_setting_picks_the_page_loaded() {
        let (mut b, mut rig) = revisiting();
        let mut settings = b.settings().clone();
        settings.noise.revisit_page = crate::noise::RevisitPick::LatestNoQuery;
        b.set_settings(settings);
        visited(&mut b, &rig, "https://a.example/news");
        rig.clock.advance(Duration::from_secs(1));
        visited(&mut b, &rig, "https://a.example/logout?token=1");
        rig.clock.advance(DAY);
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(rig.jobs.public_checks, ["https://a.example/news"]);
    }
    #[test]
    fn noise_13_no_revisit_while_off_and_a_site_refused_as_local_waits_its_days() {
        let (mut b, mut rig) = revisiting();
        let mut settings = b.settings().clone();
        settings.noise.revisit = false;
        b.set_settings(settings);
        visited(&mut b, &rig, "https://a.example/");
        rig.clock.advance(Duration::from_secs(1));
        visited(&mut b, &rig, "https://b.example/");
        rig.clock.advance(DAY * 30);
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert!(rig.jobs.public_checks.is_empty(), "revisits off");
        let mut settings = b.settings().clone();
        settings.noise.revisit = true;
        b.set_settings(settings);
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(rig.jobs.public_checks, ["https://a.example/"]);
        public(&mut b, &mut rig, "https://a.example/", false);
        assert!(revisit_views(&rig).is_empty(), "never opened");
        assert_eq!(
            b.vault().revisits()["a.example"],
            crate::ports::Clock::unix_ms(&rig.clock),
            "tried again after its days"
        );
        assert_eq!(
            rig.jobs.public_checks[1], "https://b.example/",
            "the next is tried"
        );
    }
    #[test]
    fn noise_14_only_when_idle_waits_for_2_minutes_without_input() {
        let (mut b, mut rig) = revisiting();
        let mut settings = b.settings().clone();
        settings.noise.idle_only = true;
        b.set_settings(settings);
        visited(&mut b, &rig, "https://a.example/");
        rig.clock.advance(DAY * 2);
        rig.shell.idle_ms = 119_999;
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert!(rig.jobs.public_checks.is_empty(), "in use");
        rig.shell.idle_ms = 120_000;
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(rig.jobs.public_checks, ["https://a.example/"], "idle");
    }
    #[test]
    fn noise_15_a_revisit_cut_short_by_closing_stays_due_at_the_next_start() {
        let (mut b, mut rig) = revisiting();
        visited(&mut b, &rig, "https://a.example/");
        rig.clock.advance(DAY * 2);
        b.handle(AppEvent::Tick, &mut rig.ports());
        public(&mut b, &mut rig, "https://a.example/", true);
        rig.clock.advance(Duration::from_secs(5));
        // The revisit finds an ad, which saves the vault mid-revisit.
        ads_on(
            &mut b,
            &mut rig,
            "https://a.example/",
            &["https://ads.example/1"],
        );
        rig.clock.advance(Duration::from_secs(15));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(revisit_views(&rig).len(), 1);
        // The browser closes here: what was saved is what the next start reads.
        let saved: crate::noise::Vault =
            serde_json::from_value(rig.storage.json("vault.json")).expect("vault");
        assert!(saved.revisits().is_empty(), "not stamped mid-revisit");
        let (mut again, mut rig2) = revisiting();
        again.set_vault(saved);
        visited(&mut again, &rig2, "https://a.example/");
        rig2.clock.advance(DAY * 2);
        again.handle(AppEvent::Tick, &mut rig2.ports());
        assert_eq!(rig2.jobs.public_checks, ["https://a.example/"], "still due");
        // A revisit that completes stamps it.
        rig.clock.advance(Duration::from_secs(40));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(
            b.vault().revisits()["a.example"],
            crate::ports::Clock::unix_ms(&rig.clock)
        );
    }
    #[test]
    fn noise_10_the_ad_vault_opens_from_the_menu_and_lists_ads_newest_first_with_their_state() {
        let (mut b, mut rig) = started();
        ads_on(
            &mut b,
            &mut rig,
            "https://news.example/",
            &["https://ads.example/1", "http://192.168.0.1/x"],
        );
        let first = clicks(&b, &rig)[0].0;
        rig.clock.advance(Duration::from_secs(5));
        clicked(&mut b, &mut rig, first, Ok(()));
        // The local link's turn comes 30 s later; it is skipped without a request.
        rig.clock.advance(Duration::from_secs(30));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(clicks(&b, &rig).len(), 1);
        let mut settings = b.settings().clone();
        settings.noise.share_percent = 0;
        b.set_settings(settings);
        ads_on(
            &mut b,
            &mut rig,
            "https://shop.example/",
            &["https://ads.example/2"],
        );
        rig.shell.menu_pick = Some("Ad Vault".into());
        act(&mut b, &mut rig, Action::OpenPagesMenu);
        assert_eq!(rig.shell.address, "rusty://vault");
        let view = ipc(
            &mut b,
            &mut rig,
            &Page::Vault.serve_url(),
            r#"{"cmd":"getVault"}"#,
        );
        let reply = last_reply(&rig, view);
        let rows: Vec<String> = reply["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|r| {
                format!(
                    "{} {} {} {}",
                    r["site"].as_str().unwrap_or(""),
                    r["link"].as_str().unwrap_or(""),
                    r["state"].as_str().unwrap_or(""),
                    r["clickedAt"]
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                "shop.example https://ads.example/2 not clicked null",
                "news.example http://192.168.0.1/x skipped: local address null",
                &format!(
                    "news.example https://ads.example/1 clicked {}",
                    crate::fakes::FAKE_EPOCH_MS + 5_000 + CLICK_MS
                ),
            ]
        );
        assert_eq!(
            (reply["clicked"].clone(), reply["sites"].clone()),
            (1.into(), 1.into())
        );
        assert_eq!(reply["maps"].as_array().map(Vec::len), Some(3));
        assert!(
            reply["maps"][2]
                .as_str()
                .unwrap_or("")
                .contains("news.example\n  ads.example #")
        );
    }

    #[test]
    fn noise_12_clear_vault_asks_first_then_removes_every_ad_and_keeps_revisit_dates() {
        let (mut b, mut rig) = started();
        ads_on(
            &mut b,
            &mut rig,
            "https://news.example/",
            &["https://ads.example/1"],
        );
        visited(&mut b, &rig, "https://news.example/");
        b.vault.revisited("news.example", 7, &|_| true);
        act(&mut b, &mut rig, Action::OpenPage(Page::Vault));
        rig.shell.confirm_answer = false;
        ipc(
            &mut b,
            &mut rig,
            &Page::Vault.serve_url(),
            r#"{"cmd":"clearVault"}"#,
        );
        assert_eq!(
            rig.shell.confirms,
            ["Remove every collected ad from the vault? Revisits keep their dates."]
        );
        assert_eq!(b.vault().ads().len(), 1, "kept when not confirmed");
        rig.shell.confirm_answer = true;
        let view = ipc(
            &mut b,
            &mut rig,
            &Page::Vault.serve_url(),
            r#"{"cmd":"clearVault"}"#,
        );
        assert!(b.vault().ads().is_empty());
        assert_eq!(last_reply(&rig, view)["rows"], serde_json::json!([]));
        let saved = rig.storage.json("vault.json");
        assert_eq!(
            (saved["ads"].clone(), saved["revisited"].clone()),
            (
                serde_json::json!([]),
                serde_json::json!({"news.example": 7})
            )
        );
    }

    fn blocked(b: &mut Browser, rig: &mut Rig, view: ViewId, counts: &[(&str, u32)]) {
        let counts = counts.iter().map(|(h, n)| ((*h).to_owned(), *n)).collect();
        engine(b, rig, view, EngineEvent::Blocked { counts, frames: 0 });
    }

    #[test]
    fn noise_22_the_shield_counts_requests_blocked_on_the_page_from_each_navigation() {
        let (mut b, mut rig) = started();
        submit(&mut b, &mut rig, "https://news.example/");
        let v = active_view(&b);
        blocked(&mut b, &mut rig, v, &[("ads.example", 2), ("t.example", 1)]);
        assert_eq!(rig.shell.shield_count, Some(3));
        blocked(&mut b, &mut rig, v, &[("ads.example", 1)]);
        assert_eq!(rig.shell.shield_count, Some(4));
        // Another tab shows its own count; the first one's comes back with it.
        act(&mut b, &mut rig, Action::NewTab);
        submit(&mut b, &mut rig, "https://shop.example/");
        assert_eq!(rig.shell.shield_count, Some(0));
        act(&mut b, &mut rig, Action::SelectAt(0));
        assert_eq!(rig.shell.shield_count, Some(4));
        // A navigation counts from zero.
        engine(&mut b, &mut rig, v, EngineEvent::LoadStarted);
        assert_eq!(rig.shell.shield_count, Some(0));
        blocked(&mut b, &mut rig, v, &[("ads.example", 1)]);
        assert_eq!(rig.shell.shield_count, Some(1));
        // Nothing while the site is paused, nor on a page off the web.
        b.pause_from_widget(&mut rig.ports());
        assert_eq!(rig.shell.shield_count, None);
        b.pause_from_widget(&mut rig.ports());
        assert_eq!(rig.shell.shield_count, Some(1));
        engine(
            &mut b,
            &mut rig,
            v,
            EngineEvent::UrlChanged("rusty://history".into()),
        );
        assert_eq!(rig.shell.shield_count, None);
    }

    fn from(b: &mut Browser, rig: &mut Rig, view: ViewId, source: &str, body: &str) {
        b.handle(
            AppEvent::Ipc {
                view,
                source: source.into(),
                body: body.into(),
            },
            &mut rig.ports(),
        );
    }

    #[test]
    fn noise_23_the_shield_opens_a_widget_with_counters_domains_noise_status_and_lists() {
        let (mut b, mut rig) = started();
        submit(&mut b, &mut rig, "https://news.example/a");
        let v = active_view(&b);
        blocked(
            &mut b,
            &mut rig,
            v,
            &[
                ("ads.example", 3),
                ("t.example", 2),
                ("a.example", 1),
                ("b.example", 1),
                ("c.example", 1),
                ("d.example", 1),
            ],
        );
        // The shield opens the widget under it; a second click closes it.
        act(&mut b, &mut rig, Action::ToggleShield);
        let w = b.widget().expect("the widget opens");
        assert_eq!(rig.engine.view(w).kind, ViewKind::Widget);
        assert_eq!(rig.engine.view(w).loads, vec![Page::Shield.serve_url()]);
        act(&mut b, &mut rig, Action::ToggleShield);
        assert_eq!(b.widget(), None);
        assert!(!rig.engine.views.contains_key(&w), "its view is freed");
        act(&mut b, &mut rig, Action::ToggleShield);
        let w = b.widget().expect("opens again");
        let shield = Page::Shield.serve_url();
        // It sizes itself to its content.
        from(
            &mut b,
            &mut rig,
            w,
            &shield,
            r#"{"popupSize":{"w":340,"h":420}}"#,
        );
        assert_eq!(rig.engine.view(w).popup_size, Some((340, 420)));
        from(&mut b, &mut rig, w, &shield, r#"{"cmd":"getShield"}"#);
        let r = last_reply(&rig, w);
        assert_eq!(r["kind"], "shield");
        assert_eq!(r["site"], "news.example");
        assert_eq!(r["paused"], false);
        assert_eq!(r["page"], serde_json::json!({"blocked": 9, "clicked": 0}));
        assert_eq!(r["today"], serde_json::json!({"blocked": 9, "clicked": 0}));
        assert_eq!(r["all"], serde_json::json!({"blocked": 9, "clicked": 0}));
        let top: Vec<String> = r["top"]
            .as_array()
            .expect("top")
            .iter()
            .map(|t| format!("{} {}", t["host"].as_str().unwrap_or(""), t["count"]))
            .collect();
        assert_eq!(
            top,
            [
                "ads.example 3",
                "t.example 2",
                "a.example 1",
                "b.example 1",
                "c.example 1"
            ],
            "the five domains blocked most"
        );
        assert_eq!(r["clicking"], true);
        assert_eq!(r["waiting"], 0);
        assert_eq!(r["sitesDue"], 0);
        let enabled = b
            .settings
            .filter_lists()
            .iter()
            .filter(|l| l.enabled)
            .count();
        assert_eq!(r["lists"].as_array().map(Vec::len), Some(enabled));
        // "Click ads" is the NOISE-17 setting.
        from(
            &mut b,
            &mut rig,
            w,
            &shield,
            r#"{"cmd":"setNoise","key":"click","value":"false"}"#,
        );
        assert!(!b.settings.noise.click);
        // Neither a web page nor an internal page in a tab may use the widget's commands.
        from(
            &mut b,
            &mut rig,
            v,
            "https://news.example/a",
            r#"{"cmd":"togglePause"}"#,
        );
        from(
            &mut b,
            &mut rig,
            v,
            &Page::Settings.serve_url(),
            r#"{"cmd":"togglePause"}"#,
        );
        assert!(b.settings.paused_hosts.is_empty());
        assert_eq!(b.widget(), Some(w));
        // Esc closes it.
        engine(&mut b, &mut rig, w, EngineEvent::PopupClosed);
        assert_eq!(b.widget(), None);
        // "Pause on this site" pauses and closes; reopened, the widget says so.
        b.pause_from_widget(&mut rig.ports());
        assert!(b.settings.paused_hosts.contains("news.example"));
        act(&mut b, &mut rig, Action::ToggleShield);
        let w = b.widget().expect("opens on a paused site too");
        from(&mut b, &mut rig, w, &shield, r#"{"cmd":"getShield"}"#);
        assert_eq!(last_reply(&rig, w)["paused"], true);
        // A link opens its page in a tab and closes the widget.
        let tabs = rig.shell.tabs.len();
        from(
            &mut b,
            &mut rig,
            w,
            &shield,
            r#"{"cmd":"openFromWidget","page":"vault"}"#,
        );
        assert_eq!(b.widget(), None);
        assert_eq!(rig.shell.tabs.len(), tabs + 1);
        assert_eq!(
            internal::page_of(&b.tabs.active().expect("tab").url),
            Some(Page::Vault)
        );
    }

    #[test]
    fn noise_24_the_widget_counts_this_page_s_clicked_ads() {
        let (mut b, mut rig) = started();
        submit(&mut b, &mut rig, "https://news.example/a");
        let ad = |link: &str| crate::noise::Found {
            link: link.into(),
            text: None,
            image: None,
            frame: None,
        };
        b.handle(
            AppEvent::Job(JobResult::AdsFound {
                page: "https://news.example/a".into(),
                ads: vec![ad("https://ads.example/1"), ad("https://ads.example/2")],
            }),
            &mut rig.ports(),
        );
        let ids: Vec<u64> = b.vault().ads().iter().map(|a| a.id).collect();
        clicked(&mut b, &mut rig, ids[0], Ok(()));
        act(&mut b, &mut rig, Action::ToggleShield);
        let w = b.widget().expect("widget");
        from(
            &mut b,
            &mut rig,
            w,
            &Page::Shield.serve_url(),
            r#"{"cmd":"getShield"}"#,
        );
        let r = last_reply(&rig, w);
        assert_eq!(r["page"]["clicked"], 1);
        assert_eq!(r["today"]["clicked"], 1);
        assert_eq!(r["waiting"], 1);
    }

    #[test]
    fn noise_24_blocked_and_clicked_count_today_and_all_time_and_are_kept() {
        let (mut b, mut rig) = started();
        submit(&mut b, &mut rig, "https://news.example/");
        let v = active_view(&b);
        blocked(&mut b, &mut rig, v, &[("ads.example", 5)]);
        ads_on(
            &mut b,
            &mut rig,
            "https://news.example/",
            &["https://ads.example/1", "https://ads.example/2"],
        );
        let ids: Vec<u64> = b.vault().ads().iter().map(|a| a.id).collect();
        clicked(&mut b, &mut rig, ids[0], Ok(()));
        rig.clock.advance(Duration::from_secs(30));
        b.handle(AppEvent::Tick, &mut rig.ports());
        clicked(
            &mut b,
            &mut rig,
            ids[1],
            Err(crate::noise::ClickError::Failed(
                "did not reach the advertiser".into(),
            )),
        );
        let s = b.stats().clone();
        assert_eq!(
            (
                s.blocked_today,
                s.clicked_today,
                s.blocked_all,
                s.clicked_all
            ),
            (5, 1, 5, 1),
            "a failed click is not counted"
        );
        // The next local day starts "Today" at zero; "All time" goes on.
        rig.clock.advance(Duration::from_secs(24 * 3600));
        blocked(&mut b, &mut rig, v, &[("ads.example", 2)]);
        let s = b.stats().clone();
        assert_eq!(
            (
                s.blocked_today,
                s.clicked_today,
                s.blocked_all,
                s.clicked_all
            ),
            (2, 0, 7, 1)
        );
        // Kept across restarts.
        b.handle(AppEvent::Tick, &mut rig.ports());
        let saved: crate::stats::Stats =
            serde_json::from_slice(rig.storage.files.get("stats.json").expect("saved"))
                .expect("stats json");
        assert_eq!(&saved, b.stats());
        let mut again = Browser::new();
        again.set_stats(saved);
        assert_eq!(again.stats().blocked_all, 7);
    }

    #[test]
    fn noise_21_the_vault_lists_ads_waiting_to_be_clicked_and_sites_to_revisit() {
        let (mut b, mut rig) = started();
        ads_on(
            &mut b,
            &mut rig,
            "https://news.example/",
            &["https://ads.example/1", "https://ads.example/2"],
        );
        // Both were revisited before, so each is due a day after its visit (Q39).
        for host in ["news.example", "shop.example"] {
            b.vault.revisited(host, 0, &|_| true);
        }
        visited(&mut b, &rig, "https://news.example/a");
        rig.clock.advance(Duration::from_secs(1));
        visited(&mut b, &rig, "https://shop.example/");
        act(&mut b, &mut rig, Action::OpenPage(Page::Vault));
        let view = ipc(
            &mut b,
            &mut rig,
            &Page::Vault.serve_url(),
            r#"{"cmd":"getVault"}"#,
        );
        let reply = last_reply(&rig, view);
        let waiting: Vec<&str> = reply["waiting"]
            .as_array()
            .expect("waiting")
            .iter()
            .map(|r| r["link"].as_str().unwrap_or(""))
            .collect();
        // The first ad's click is in flight; the second waits for the next turn.
        assert_eq!(waiting, ["https://ads.example/1", "https://ads.example/2"]);
        assert!(reply["nextClickAt"].as_i64().is_some());
        let at = crate::fakes::FAKE_EPOCH_MS;
        assert_eq!(
            reply["due"],
            serde_json::json!([
                {"site": "news.example", "page": "https://news.example/a", "dueAt": at + DAY.as_millis() as i64},
                {"site": "shop.example", "page": "https://shop.example/", "dueAt": at + 1_000 + DAY.as_millis() as i64},
            ])
        );
        assert_eq!(reply["revisitsOn"], true);
        let mut settings = b.settings().clone();
        settings.noise.click = false;
        b.set_settings(settings);
        let view = ipc(
            &mut b,
            &mut rig,
            &Page::Vault.serve_url(),
            r#"{"cmd":"getVault"}"#,
        );
        assert_eq!(
            last_reply(&rig, view)["nextClickAt"],
            serde_json::Value::Null
        );
    }

    #[test]
    fn noise_03_noise_10_a_failed_click_keeps_the_vault_in_found_order() {
        let (mut b, mut rig) = started();
        ads_on(
            &mut b,
            &mut rig,
            "https://news.example/",
            &["https://ads.example/old"],
        );
        rig.clock.advance(Duration::from_secs(1));
        ads_on(
            &mut b,
            &mut rig,
            "https://news.example/",
            &["https://ads.example/new"],
        );
        let old = clicks(&b, &rig)[0].0;
        clicked(
            &mut b,
            &mut rig,
            old,
            Err(crate::noise::ClickError::Failed("HTTP 503".into())),
        );
        let links: Vec<&str> = b.vault().ads().iter().map(|a| a.link.as_str()).collect();
        assert_eq!(
            links,
            ["https://ads.example/old", "https://ads.example/new"]
        );
        act(&mut b, &mut rig, Action::OpenPage(Page::Vault));
        let view = ipc(
            &mut b,
            &mut rig,
            &Page::Vault.serve_url(),
            r#"{"cmd":"getVault"}"#,
        );
        let listed: Vec<String> = last_reply(&rig, view)["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|r| r["link"].as_str().unwrap_or("").to_owned())
            .collect();
        assert_eq!(
            listed,
            ["https://ads.example/new", "https://ads.example/old"],
            "newest first"
        );
        // The cap drops the oldest, not the newer one.
        let mut settings = b.settings().clone();
        settings.noise.click = false;
        b.set_settings(settings);
        for i in 0..999 {
            ads_on(
                &mut b,
                &mut rig,
                "https://news.example/",
                &[&format!("https://ads.example/{i}")],
            );
        }
        let links: Vec<&str> = b.vault().ads().iter().map(|a| a.link.as_str()).collect();
        assert_eq!(links.len(), 1000);
        assert!(
            !links.contains(&"https://ads.example/old")
                && links.contains(&"https://ads.example/new")
        );
    }

    #[test]
    fn noise_17_the_ad_noise_section_shows_the_defaults_applies_changes_and_keeps_them() {
        let (mut b, mut rig) = started();
        act(&mut b, &mut rig, Action::OpenPage(Page::Settings));
        let view = ipc(&mut b, &mut rig, INTERNAL_SETTINGS, r#"{"cmd":"getNoise"}"#);
        let reply = last_reply(&rig, view);
        assert_eq!(
            reply["settings"],
            serde_json::json!({
                "click": true, "interval_secs": 30, "share_percent": 100, "never_click": [],
                "revisit": true, "revisit_every_days": 1, "revisit_secs": 60, "revisit_page": "latest", "idle_only": false
            })
        );
        ipc(
            &mut b,
            &mut rig,
            INTERNAL_SETTINGS,
            r#"{"cmd":"setNoise","key":"interval","value":"3601"}"#,
        );
        let reply = last_reply(&rig, view);
        assert_eq!(
            reply["error"],
            "Seconds between clicks must be between 5 and 3600"
        );
        assert_eq!(reply["settings"]["interval_secs"], 30, "the old value kept");
        ipc(
            &mut b,
            &mut rig,
            INTERNAL_SETTINGS,
            r#"{"cmd":"setNoise","key":"interval","value":"60"}"#,
        );
        let reply = last_reply(&rig, view);
        assert_eq!(reply["error"], serde_json::Value::Null);
        assert_eq!(
            rig.storage.json("settings.json")["noise"]["interval_secs"],
            60,
            "saved at once"
        );
        // Applies at once: the next click waits 60 s now.
        ads_on(
            &mut b,
            &mut rig,
            "https://news.example/",
            &["https://ads.example/1", "https://ads.example/2"],
        );
        let first = clicks(&b, &rig)[0].0;
        clicked(&mut b, &mut rig, first, Ok(()));
        rig.clock.advance(Duration::from_secs(30));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(clicks(&b, &rig).len(), 1);
        rig.clock.advance(Duration::from_secs(30));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(clicks(&b, &rig).len(), 2);
        // Survives a restart.
        let mut again = Browser::new();
        again.set_settings(
            serde_json::from_value(rig.storage.json("settings.json")).expect("settings"),
        );
        assert_eq!(again.settings().noise.interval_secs, 60);
    }

    #[test]
    fn noise_09_switching_clicking_off_stops_the_click_in_flight() {
        let (mut b, mut rig) = started();
        act(&mut b, &mut rig, Action::OpenPage(Page::Settings));
        ads_on(
            &mut b,
            &mut rig,
            "https://news.example/",
            &["https://ads.example/1", "https://ads.example/2"],
        );
        assert_eq!(clicks(&b, &rig).len(), 1, "one in flight");
        ipc(
            &mut b,
            &mut rig,
            INTERNAL_SETTINGS,
            r#"{"cmd":"setNoise","key":"click","value":"false"}"#,
        );
        assert!(b.click.is_none(), "the click is stopped");
        assert!(
            !rig.engine.views.contains_key(&rig.engine.clicks[0].0),
            "and its view closed"
        );
        let id = clicks(&b, &rig)[0].0;
        clicked(&mut b, &mut rig, id, Err(crate::noise::ClickError::Stopped));
        rig.clock.advance(Duration::from_secs(600));
        b.handle(AppEvent::Tick, &mut rig.ports());
        assert_eq!(clicks(&b, &rig).len(), 1, "nothing more is sent");
        ipc(
            &mut b,
            &mut rig,
            INTERNAL_SETTINGS,
            r#"{"cmd":"setNoise","key":"click","value":"true"}"#,
        );
        assert_eq!(
            clicks(&b, &rig).len(),
            2,
            "on again: the stopped one, still waiting"
        );
        assert_eq!(clicks(&b, &rig)[1].0, id);
    }

    #[test]
    fn mem_08_the_settings_page_shows_the_times_and_saving_applies_and_keeps_them() {
        let (mut b, mut rig, v1) = hidden_first_tab();
        act(&mut b, &mut rig, Action::OpenPage(Page::Settings));
        let view = ipc(
            &mut b,
            &mut rig,
            INTERNAL_SETTINGS,
            r#"{"cmd":"getSettings"}"#,
        );
        let reply = last_reply(&rig, view);
        assert_eq!(
            (reply["suspend"].clone(), reply["discard"].clone()),
            (5.into(), 15.into())
        );
        rig.clock.advance(2 * MIN);
        ipc(
            &mut b,
            &mut rig,
            INTERNAL_SETTINGS,
            r#"{"cmd":"saveSettings","suspend":"1","discard":"2"}"#,
        );
        let reply = last_reply(&rig, view);
        assert_eq!(reply["saved"], true);
        assert_eq!(reply["error"], serde_json::Value::Null);
        assert!(
            !rig.engine.views.contains_key(&v1),
            "applied to every tab at once"
        );
        let saved = rig.storage.json("settings.json");
        assert_eq!(
            (
                saved["suspend_minutes"].clone(),
                saved["discard_minutes"].clone()
            ),
            (1.into(), 2.into())
        );
        let mut restarted = Browser::new();
        restarted.set_settings(serde_json::from_value(saved).expect("settings"));
        assert_eq!(
            restarted.policy(),
            MemoryPolicy::from_minutes(1, 2),
            "kept across restarts"
        );
    }

    #[test]
    fn mem_09_invalid_times_keep_the_previous_values_and_show_the_message() {
        let (mut b, mut rig) = started();
        act(&mut b, &mut rig, Action::OpenPage(Page::Settings));
        let view = ipc(
            &mut b,
            &mut rig,
            INTERNAL_SETTINGS,
            r#"{"cmd":"saveSettings","suspend":"abc","discard":"1441"}"#,
        );
        let reply = last_reply(&rig, view);
        assert_eq!(
            reply["error"],
            "Enter a number of minutes from 0 to 1440 (0 = never)"
        );
        assert_eq!(reply["saved"], false);
        assert_eq!(
            (reply["suspend"].clone(), reply["discard"].clone()),
            (5.into(), 15.into())
        );
        assert_eq!(b.policy(), MemoryPolicy::default());
    }

    #[test]
    fn mem_09_zero_turns_a_step_off_from_the_settings_page() {
        let (mut b, mut rig, v1) = hidden_first_tab();
        act(&mut b, &mut rig, Action::OpenPage(Page::Settings));
        ipc(
            &mut b,
            &mut rig,
            INTERNAL_SETTINGS,
            r#"{"cmd":"saveSettings","suspend":"0","discard":"0"}"#,
        );
        rig.clock.advance(24 * 60 * MIN);
        tick(&mut b, &mut rig);
        assert!(rig.engine.views.contains_key(&v1));
        assert!(!rig.engine.view(v1).suspended);
    }

    #[test]
    fn data_04_each_failing_store_is_reported_and_cleared_when_saved() {
        let (mut b, mut rig) = started();
        rig.storage.fail = true;
        visit(&mut b, &mut rig, "https://a.example/", "A", true);
        act(&mut b, &mut rig, Action::ToggleBookmark);
        assert_eq!(rig.shell.status, "Bookmarks could not be saved; retrying");
        assert!(
            b.bookmarks().contains("https://a.example/"),
            "kept in memory"
        );
        rig.storage.fail = false;
        tick(&mut b, &mut rig);
        assert_eq!(
            rig.storage.json("bookmarks.json")["items"]
                .as_array()
                .map(Vec::len),
            Some(1)
        );
        assert_eq!(rig.shell.status, "");
    }

    fn filter_report(lists: &[(&str, &str)], rows: Vec<crate::adblock::ListStatus>) -> JobResult {
        let texts: Vec<(String, crate::filters::Format)> = lists
            .iter()
            .map(|(_, t)| ((*t).to_owned(), crate::filters::detect(t)))
            .collect();
        let engine = crate::adblock::build(&texts).serialize();
        JobResult::FilterEngine(Ok(crate::adblock::Report {
            engine_bytes: engine.len() as u64,
            engine: Some(engine),
            rows,
            fetched_at: 1,
            resources: None,
            companion: None,
        }))
    }

    const HOSTS_LIST: &str = "https://lists.example/hosts.txt";

    #[test]
    fn flt_01_the_settings_page_lists_every_filter_list_with_its_state() {
        let (mut b, mut rig) = started();
        act(&mut b, &mut rig, Action::OpenPage(Page::Settings));
        let view = ipc(
            &mut b,
            &mut rig,
            INTERNAL_SETTINGS,
            r#"{"cmd":"listFilters"}"#,
        );
        let reply = last_reply(&rig, view);
        assert_eq!(reply["kind"], "filterLists");
        let rows = reply["rows"].as_array().expect("rows");
        let titles: Vec<&str> = rows
            .iter()
            .map(|r| r["title"].as_str().expect("title"))
            .collect();
        assert_eq!(
            titles,
            crate::filters::DEFAULTS
                .iter()
                .map(|(_, t)| *t)
                .collect::<Vec<_>>()
        );
        for row in rows {
            assert_eq!(row["enabled"], true);
            assert_eq!(row["default"], true);
            assert_eq!(row["rules"], serde_json::Value::Null, "not downloaded yet");
        }
        assert_eq!(reply["engineMb"], "0.0");
        // A finished refresh fills in each list's title, rule count, update time and error.
        let row = crate::adblock::ListStatus {
            url: crate::filters::DEFAULTS[0].0.to_owned(),
            title: "EasyList".into(),
            enabled: true,
            default: true,
            rules: Some(2),
            updated_at: 1_700_000_000_000,
            error: Some("Download failed: HTTP 503".into()),
        };
        let done = JobResult::FilterEngine(Ok(crate::adblock::Report {
            engine: None,
            rows: vec![row],
            engine_bytes: 3_250_000,
            fetched_at: 1,
            resources: None,
            companion: None,
        }));
        b.handle(AppEvent::Job(done), &mut rig.ports());
        let reply = last_reply(&rig, view);
        assert_eq!(reply["rows"][0]["rules"], 2);
        assert_eq!(reply["rows"][0]["updatedAt"], 1_700_000_000_000_i64);
        assert_eq!(reply["rows"][0]["error"], "Download failed: HTTP 503");
        assert_eq!(reply["engineMb"], "3.1", "3,250,000 bytes in MB");
        assert_eq!(reply["updating"], false);
    }

    #[test]
    fn flt_03_flt_04_an_added_list_is_saved_and_blocks_once_the_background_job_ends() {
        let (mut b, mut rig) = started();
        act(&mut b, &mut rig, Action::OpenPage(Page::Settings));
        let body = format!(r#"{{"cmd":"addFilterList","url":" {HOSTS_LIST} "}}"#);
        let view = ipc(&mut b, &mut rig, INTERNAL_SETTINGS, &body);
        let reply = last_reply(&rig, view);
        assert_eq!(reply["error"], serde_json::Value::Null);
        assert_eq!(
            reply["updating"], true,
            "the page shows the refresh running"
        );
        let last = reply["rows"]
            .as_array()
            .expect("rows")
            .last()
            .cloned()
            .expect("row");
        assert_eq!(last["url"], HOSTS_LIST);
        assert_eq!(
            (last["enabled"].clone(), last["default"].clone()),
            (true.into(), false.into())
        );
        let saved = rig.storage.json(StoreId::Settings.file());
        assert_eq!(
            saved["filter_lists"].as_array().expect("saved").len(),
            crate::filters::DEFAULTS.len() + 1
        );
        assert_eq!(
            rig.jobs.filter_lists,
            vec![(crate::adblock::Fetch::MissingOnly, false)],
            "only the new list is downloaded"
        );
        assert!(rig.jobs.filter_sets[0].iter().any(|l| l.url == HOSTS_LIST));
        // Pages keep loading meanwhile, with the old engine (none here).
        let page = crate::adblock::Source::Document("https://news.example/");
        assert!(!b.blocker().borrow().should_block(
            "https://tracker.example/a.js",
            page.clone(),
            "script"
        ));
        let done = filter_report(&[(HOSTS_LIST, "0.0.0.0 tracker.example\n")], vec![]);
        b.handle(AppEvent::Job(done), &mut rig.ports());
        assert!(
            b.blocker()
                .borrow()
                .should_block("https://tracker.example/a.js", page, "script")
        );
        assert_eq!(last_reply(&rig, view)["updating"], false);
    }

    #[test]
    fn flt_03_a_bad_or_repeated_address_is_refused_and_nothing_changes() {
        let (mut b, mut rig) = started();
        act(&mut b, &mut rig, Action::OpenPage(Page::Settings));
        for (url, message) in [
            (
                "ftp://lists.example/a.txt",
                "Enter an http:// or https:// address",
            ),
            ("lists.example", "Enter an http:// or https:// address"),
            (crate::filters::DEFAULTS[2].0, "That list is already added"),
        ] {
            let body = serde_json::json!({ "cmd": "addFilterList", "url": url }).to_string();
            let view = ipc(&mut b, &mut rig, INTERNAL_SETTINGS, &body);
            assert_eq!(last_reply(&rig, view)["error"], message, "{url}");
        }
        assert!(rig.jobs.filter_lists.is_empty());
        assert_eq!(b.settings().filter_lists, None, "the set is unchanged");
    }

    #[test]
    fn flt_04_one_refresh_runs_at_a_time_and_a_later_change_follows_it() {
        let (mut b, mut rig) = started();
        act(&mut b, &mut rig, Action::OpenPage(Page::Settings));
        for url in [HOSTS_LIST, "https://lists.example/second.txt"] {
            let body = serde_json::json!({ "cmd": "addFilterList", "url": url }).to_string();
            ipc(&mut b, &mut rig, INTERNAL_SETTINGS, &body);
        }
        assert_eq!(rig.jobs.filter_lists.len(), 1, "the second waits");
        b.handle(AppEvent::Job(filter_report(&[], vec![])), &mut rig.ports());
        assert_eq!(rig.jobs.filter_lists.len(), 2, "then runs");
        assert!(
            rig.jobs.filter_sets[1]
                .iter()
                .any(|l| l.url == "https://lists.example/second.txt")
        );
        b.handle(AppEvent::Job(filter_report(&[], vec![])), &mut rig.ports());
        assert_eq!(rig.jobs.filter_lists.len(), 2, "nothing more is queued");
    }

    fn send(b: &mut Browser, rig: &mut Rig, command: serde_json::Value) -> serde_json::Value {
        let view = ipc(b, rig, INTERNAL_SETTINGS, &command.to_string());
        last_reply(rig, view)
    }

    #[test]
    fn flt_02_default_lists_are_marked_so_the_page_shows_no_remove() {
        let (mut b, mut rig) = started();
        act(&mut b, &mut rig, Action::OpenPage(Page::Settings));
        let reply = send(
            &mut b,
            &mut rig,
            serde_json::json!({"cmd": "addFilterList", "url": HOSTS_LIST}),
        );
        let defaults: Vec<bool> = reply["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|r| r["default"].as_bool().expect("bool"))
            .collect();
        let mut expected = vec![true; crate::filters::DEFAULTS.len()];
        expected.push(false);
        assert_eq!(defaults, expected);
        let jobs = rig.jobs.filter_lists.len();
        let reply = send(
            &mut b,
            &mut rig,
            serde_json::json!({"cmd": "removeFilterList", "url": crate::filters::DEFAULTS[0].0}),
        );
        assert_eq!(
            reply["rows"].as_array().expect("rows").len(),
            crate::filters::DEFAULTS.len() + 1,
            "a default stays"
        );
        assert_eq!(rig.jobs.filter_lists.len(), jobs, "nothing to rebuild");
    }

    #[test]
    fn flt_06_switching_a_list_off_saves_and_rebuilds_without_it() {
        let (mut b, mut rig) = started();
        act(&mut b, &mut rig, Action::OpenPage(Page::Settings));
        let url = crate::filters::DEFAULTS[2].0;
        let reply = send(
            &mut b,
            &mut rig,
            serde_json::json!({"cmd": "setFilterListEnabled", "url": url, "enabled": false}),
        );
        assert_eq!(reply["rows"][2]["enabled"], false);
        assert_eq!(
            rig.jobs.filter_lists,
            vec![(crate::adblock::Fetch::MissingOnly, false)]
        );
        let job_set = &rig.jobs.filter_sets[0];
        assert!(
            !job_set
                .iter()
                .find(|l| l.url == url)
                .expect("kept in the set")
                .enabled
        );
        let saved = rig.storage.json(StoreId::Settings.file());
        assert_eq!(saved["filter_lists"][2]["enabled"], false);
    }

    #[test]
    fn flt_07_removing_an_added_list_drops_it_and_rebuilds() {
        let (mut b, mut rig) = started();
        act(&mut b, &mut rig, Action::OpenPage(Page::Settings));
        send(
            &mut b,
            &mut rig,
            serde_json::json!({"cmd": "addFilterList", "url": HOSTS_LIST}),
        );
        b.handle(AppEvent::Job(filter_report(&[], vec![])), &mut rig.ports());
        let reply = send(
            &mut b,
            &mut rig,
            serde_json::json!({"cmd": "removeFilterList", "url": HOSTS_LIST}),
        );
        assert!(
            reply["rows"]
                .as_array()
                .expect("rows")
                .iter()
                .all(|r| r["url"] != HOSTS_LIST)
        );
        assert_eq!(
            rig.jobs.filter_lists.len(),
            2,
            "a rebuild for the smaller set"
        );
        assert!(rig.jobs.filter_sets[1].iter().all(|l| l.url != HOSTS_LIST));
        let saved = rig.storage.json(StoreId::Settings.file());
        assert_eq!(
            saved["filter_lists"].as_array().expect("set").len(),
            crate::filters::DEFAULTS.len()
        );
    }

    #[test]
    fn flt_12_a_failed_save_of_the_set_keeps_it_and_retries() {
        let (mut b, mut rig) = started();
        act(&mut b, &mut rig, Action::OpenPage(Page::Settings));
        rig.storage.fail = true;
        send(
            &mut b,
            &mut rig,
            serde_json::json!({"cmd": "addFilterList", "url": HOSTS_LIST}),
        );
        assert_eq!(rig.shell.status, "Settings could not be saved; retrying");
        assert!(
            b.settings()
                .filter_lists()
                .iter()
                .any(|l| l.url == HOSTS_LIST),
            "kept"
        );
        rig.storage.fail = false;
        tick(&mut b, &mut rig);
        let saved = rig.storage.json(StoreId::Settings.file());
        assert_eq!(
            saved["filter_lists"][crate::filters::DEFAULTS.len()]["url"],
            HOSTS_LIST
        );
        assert_eq!(rig.shell.status, "");
    }

    #[test]
    fn flt_10_update_now_checks_every_list_and_the_weekly_check_runs_while_open() {
        let (mut b, mut rig) = started();
        b.set_filter_rows(vec![], 0, crate::ports::Clock::unix_ms(&rig.clock));
        b.start_adblock(
            Some(crate::adblock::build(&[]).serialize()),
            false,
            &mut rig.ports(),
        );
        assert!(rig.jobs.filter_lists.is_empty(), "checked recently");
        act(&mut b, &mut rig, Action::OpenPage(Page::Settings));
        let reply = send(
            &mut b,
            &mut rig,
            serde_json::json!({"cmd": "updateFilterLists"}),
        );
        assert_eq!(reply["updating"], true);
        assert_eq!(
            rig.jobs.filter_lists,
            vec![(crate::adblock::Fetch::All, false)]
        );
        let mut done = filter_report(&[], vec![]);
        if let JobResult::FilterEngine(Ok(report)) = &mut done {
            report.fetched_at = crate::ports::Clock::unix_ms(&rig.clock);
        }
        b.handle(AppEvent::Job(done), &mut rig.ports());
        // Six days on: not due.
        rig.clock
            .advance(std::time::Duration::from_secs(6 * 24 * 3600));
        tick(&mut b, &mut rig);
        assert_eq!(rig.jobs.filter_lists.len(), 1);
        // Past seven days: the tick starts the weekly check, then waits an hour to try again.
        rig.clock
            .advance(std::time::Duration::from_secs(24 * 3600 + 1));
        tick(&mut b, &mut rig);
        assert_eq!(rig.jobs.filter_lists.len(), 2);
        assert_eq!(
            rig.jobs.filter_lists[1],
            (crate::adblock::Fetch::Due, false)
        );
        b.handle(
            AppEvent::Job(JobResult::FilterEngine(Err("offline".into()))),
            &mut rig.ports(),
        );
        rig.clock.advance(std::time::Duration::from_secs(30 * 60));
        tick(&mut b, &mut rig);
        assert_eq!(rig.jobs.filter_lists.len(), 2, "at most hourly");
        rig.clock.advance(std::time::Duration::from_secs(31 * 60));
        tick(&mut b, &mut rig);
        assert_eq!(rig.jobs.filter_lists.len(), 3);
    }

    #[test]
    fn flt_11_an_engine_that_takes_the_shell_past_30_mb_warns_and_keeps_every_list() {
        assert_eq!(
            budget_warning(9 * 1024 * 1024, SHELL_BUDGET_BYTES),
            None,
            "30 MB is within"
        );
        let (mut b, mut rig) = started();
        act(&mut b, &mut rig, Action::OpenPage(Page::Settings));
        send(
            &mut b,
            &mut rig,
            serde_json::json!({"cmd": "addFilterList", "url": HOSTS_LIST}),
        );
        rig.shell.private_bytes = 32_715_571; // 31.2 MB
        let mut done = filter_report(&[(HOSTS_LIST, "0.0.0.0 ads.example\n")], vec![]);
        if let JobResult::FilterEngine(Ok(report)) = &mut done {
            report.engine_bytes = 9_961_472; // 9.5 MB
        }
        b.handle(AppEvent::Job(done), &mut rig.ports());
        let warning =
            "Filter lists use 9.5 MB; the browser now uses 31.2 MB, over its 30 MB budget";
        assert_eq!(rig.shell.status, warning);
        let reply = send(&mut b, &mut rig, serde_json::json!({"cmd": "listFilters"}));
        assert_eq!(reply["warning"], warning);
        assert_eq!(
            b.settings().filter_lists().len(),
            crate::filters::DEFAULTS.len() + 1,
            "every list is kept"
        );
        assert!(b.settings().filter_lists().iter().all(|l| l.enabled));
        // Back under budget after the next rebuild: the warning goes.
        rig.shell.private_bytes = 20 * 1024 * 1024;
        b.handle(AppEvent::Job(filter_report(&[], vec![])), &mut rig.ports());
        assert_eq!(rig.shell.status, "");
        assert_eq!(
            send(&mut b, &mut rig, serde_json::json!({"cmd": "listFilters"}))["warning"],
            serde_json::Value::Null
        );
        // A status the warning did not set is left alone.
        rig.shell.status = "Installing x…".into();
        b.handle(AppEvent::Job(filter_report(&[], vec![])), &mut rig.ports());
        assert_eq!(rig.shell.status, "Installing x…");
    }

    #[test]
    fn flt_16_resources_from_a_refresh_or_the_last_start_give_stand_ins() {
        let dir = tempfile::tempdir().expect("tempdir");
        let tag = crate::ubo::tests::TAG;
        let copy = crate::ubo::fetch_copy(dir.path(), &crate::ubo::tests::Cdn::new(tag), tag)
            .expect("copy");
        let json = serde_json::to_vec(&crate::ubo::convert(&copy)).expect("json");
        let rules = "||ads.example^$script,redirect=googlesyndication_adsbygoogle.js\n";
        let engine = crate::adblock::build(&[(rules.to_owned(), crate::filters::Format::Adblock)])
            .serialize();
        let page = crate::adblock::Source::Document("https://news.example/");
        let url = "https://ads.example/adsbygoogle.js";
        // From the last start: saved resources, then the cached engine.
        let (mut b, mut rig) = started();
        b.use_resources(&json);
        b.start_adblock(Some(engine.clone()), false, &mut rig.ports());
        assert!(matches!(
            b.blocker().borrow().check(url, page.clone(), "script"),
            crate::adblock::Verdict::StandIn { .. }
        ));
        // From a refresh: the job carries them with the engine.
        let (mut b, mut rig) = started();
        b.start_adblock(None, true, &mut rig.ports());
        let done = JobResult::FilterEngine(Ok(crate::adblock::Report {
            engine: Some(engine),
            rows: vec![],
            engine_bytes: 1,
            fetched_at: 1,
            resources: Some(json),
            companion: None,
        }));
        b.handle(AppEvent::Job(done), &mut rig.ports());
        assert!(matches!(
            b.blocker().borrow().check(url, page, "script"),
            crate::adblock::Verdict::StandIn { .. }
        ));
    }
}
