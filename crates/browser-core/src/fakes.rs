//! Test doubles for the ports. They keep the state a real window and engine would show, so tests
//! assert outcomes (what is on screen, which views exist) rather than call counts.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::ports::{
    Clock, Engine, Jobs, MenuAt, MenuItem, Ports, ProfileOps, Shell, Storage, TabView, ViewId,
    ViewKind,
};

#[derive(Debug, Default)]
pub struct FakeShell {
    pub tabs: Vec<TabView>,
    pub active: usize,
    pub address: String,
    pub address_focused: bool,
    pub address_selected_all: bool,
    pub can_back: bool,
    pub can_fwd: bool,
    pub shows_stop: bool,
    pub closed: bool,
    pub status: String,
    /// What `private_bytes` reports.
    pub private_bytes: u64,
    pub star: bool,
    /// The items of the last menu shown.
    pub menu: Vec<MenuItem>,
    /// The button the last menu opened under.
    pub menu_at: Option<MenuAt>,
    /// The shield: blocking, paused, or `None` when disabled.
    pub shield: Option<bool>,
    /// The shield's tooltip (ADN-06).
    pub shield_tip: Option<String>,
    /// The shield's count of requests blocked on the page (NOISE-22).
    pub shield_count: Option<u32>,
    /// Every one-shot wake asked for, in milliseconds.
    pub wakes: Vec<u32>,
    /// What `idle_ms` returns.
    pub idle_ms: u64,
    /// The questions asked, and the answer the user gives to the next one.
    pub confirms: Vec<String>,
    pub confirm_answer: bool,
    /// The item the user picks from the next menu, by its text.
    pub menu_pick: Option<String>,
}

impl Shell for FakeShell {
    fn set_tabs(&mut self, tabs: &[TabView], active: usize) {
        self.tabs = tabs.to_vec();
        self.active = active;
    }
    fn set_address(&mut self, text: &str) {
        self.address = text.to_owned();
    }
    fn focus_address(&mut self, select_all: bool) {
        self.address_focused = true;
        self.address_selected_all = select_all;
    }
    fn set_nav(&mut self, can_back: bool, can_fwd: bool, loading: bool) {
        self.can_back = can_back;
        self.can_fwd = can_fwd;
        self.shows_stop = loading;
    }
    fn close_window(&mut self) {
        self.closed = true;
    }
    fn set_star(&mut self, bookmarked: bool) {
        self.star = bookmarked;
    }
    fn private_bytes(&self) -> u64 {
        self.private_bytes
    }
    fn set_status(&mut self, text: &str) {
        self.status = text.to_owned();
    }
    fn show_menu(&mut self, at: MenuAt, items: &[MenuItem]) -> Option<usize> {
        self.menu = items.to_vec();
        self.menu_at = Some(at);
        let pick = self.menu_pick.take()?;
        // A disabled entry cannot be chosen, as in a native menu.
        items.iter().position(|i| i.text == pick && i.enabled)
    }
    fn set_shield(&mut self, blocking: Option<bool>) {
        self.shield = blocking;
    }
    fn set_shield_count(&mut self, count: Option<u32>) {
        self.shield_count = count;
    }
    fn set_shield_tip(&mut self, tip: Option<&str>) {
        self.shield_tip = tip.map(str::to_owned);
    }
    fn idle_ms(&self) -> u64 {
        self.idle_ms
    }
    fn wake_in(&mut self, ms: u32) {
        self.wakes.push(ms);
    }
    fn confirm(&mut self, text: &str) -> bool {
        self.confirms.push(text.to_owned());
        self.confirm_answer
    }
}

/// The engine profile's extension calls, recorded in order.
#[derive(Debug, Default)]
pub struct FakeProfile {
    pub calls: Vec<String>,
}

impl ProfileOps for FakeProfile {
    fn add(&mut self, id: &crx::ExtensionId, dir: &std::path::Path) {
        self.calls.push(format!("add {id} {}", dir.display()));
    }
    fn set_enabled(&mut self, id: &str, enabled: bool) {
        self.calls.push(format!("enable {id} {enabled}"));
    }
    fn remove(&mut self, id: &str) {
        self.calls.push(format!("remove {id}"));
    }
    fn list(&mut self) {
        self.calls.push("list".into());
    }
}

/// Worker jobs started, in order.
#[derive(Debug, Default)]
pub struct FakeJobs {
    /// Revisit pages whose host was checked (design R8).
    pub public_checks: Vec<String>,
    pub installs: Vec<crx::ExtensionId>,
    /// Pinned installs started (ADN-01).
    pub pinned: Vec<crate::adnauseam::Pin>,
    /// Filter-list jobs started, as (fetch, rebuild).
    pub filter_lists: Vec<(crate::adblock::Fetch, bool)>,
    /// The list set of each filter-list job.
    pub filter_sets: Vec<Vec<crate::filters::FilterList>>,
    /// The paused hosts of each filter-list job.
    pub filter_paused: Vec<std::collections::BTreeSet<String>>,
    /// The paused hosts of each companion job.
    pub companions: Vec<std::collections::BTreeSet<String>>,
}

impl Jobs for FakeJobs {
    fn install(&mut self, id: &crx::ExtensionId) {
        self.installs.push(id.clone());
    }
    fn install_pinned(&mut self, pin: crate::adnauseam::Pin) {
        self.pinned.push(pin);
    }
    fn filter_lists(
        &mut self,
        lists: Vec<crate::filters::FilterList>,
        fetch: crate::adblock::Fetch,
        rebuild: bool,
        paused: std::collections::BTreeSet<String>,
    ) {
        self.filter_lists.push((fetch, rebuild));
        self.filter_sets.push(lists);
        self.filter_paused.push(paused);
    }
    fn companion(
        &mut self,
        _lists: Vec<crate::filters::FilterList>,
        paused: std::collections::BTreeSet<String>,
    ) {
        self.companions.push(paused);
    }
    fn check_public(&mut self, url: String) {
        self.public_checks.push(url);
    }
}

/// A web view as the engine would hold it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FakeView {
    pub kind: ViewKind,
    /// Every URL loaded in the view, in order (navigations and reloads).
    pub loads: Vec<String>,
    pub visible: bool,
    /// How many steps back the view has gone, minus forward steps.
    pub history_offset: i32,
    pub stopped: bool,
    pub suspended: bool,
    /// Scripts run in the view, in order.
    pub evals: Vec<String>,
    /// The size a popup was last given, in CSS pixels (EXTP-02).
    pub popup_size: Option<(u32, u32)>,
}

impl FakeView {
    pub fn current(&self) -> &str {
        self.loads.last().map(String::as_str).unwrap_or_default()
    }
}

#[derive(Debug, Default)]
pub struct FakeEngine {
    pub views: BTreeMap<ViewId, FakeView>,
    /// Click views created, as (view, link, referrer) (NOISE-05).
    pub clicks: Vec<(ViewId, String, String)>,
    /// Clicks in a revisit page, as (view, frame, link) (NOISE-28).
    pub revisit_clicks: Vec<(ViewId, Option<String>, String)>,
    /// The referrer of each `navigate_from`, in order.
    pub referrers: Vec<String>,
}

impl FakeEngine {
    pub fn view(&self, id: ViewId) -> &FakeView {
        &self.views[&id]
    }

    /// The only visible view, if exactly one is visible.
    pub fn visible(&self) -> Option<ViewId> {
        let mut shown = self
            .views
            .iter()
            .filter(|(_, v)| v.visible)
            .map(|(id, _)| *id);
        let first = shown.next();
        if shown.next().is_some() { None } else { first }
    }

    fn get(&mut self, view: ViewId) -> &mut FakeView {
        self.views.get_mut(&view).expect("call on a missing view")
    }
}

impl Engine for FakeEngine {
    fn create(&mut self, view: ViewId, kind: ViewKind, url: &str) {
        assert!(
            !self.views.contains_key(&view),
            "view {view:?} created twice"
        );
        self.views.insert(
            view,
            FakeView {
                kind,
                loads: vec![url.to_owned()],
                visible: true,
                history_offset: 0,
                stopped: false,
                suspended: false,
                evals: Vec::new(),
                popup_size: None,
            },
        );
    }
    fn navigate(&mut self, view: ViewId, url: &str) {
        self.get(view).loads.push(url.to_owned());
    }
    fn set_visible(&mut self, view: ViewId, visible: bool) {
        self.get(view).visible = visible;
    }
    fn create_click(&mut self, view: ViewId, url: &str, referrer: &str) {
        self.create(view, ViewKind::Revisit, url);
        self.clicks
            .push((view, url.to_owned(), referrer.to_owned()));
    }
    fn revisit_click(&mut self, view: ViewId, frame: Option<&str>, link: &str) {
        self.get(view).visible = true;
        self.revisit_clicks
            .push((view, frame.map(str::to_owned), link.to_owned()));
    }
    fn navigate_from(&mut self, view: ViewId, url: &str, referrer: &str) {
        self.get(view).loads.push(url.to_owned());
        self.referrers.push(referrer.to_owned());
    }
    fn destroy(&mut self, view: ViewId) {
        assert!(
            self.views.remove(&view).is_some(),
            "destroy on a missing view"
        );
    }
    fn back(&mut self, view: ViewId) {
        self.get(view).history_offset += 1;
    }
    fn forward(&mut self, view: ViewId) {
        self.get(view).history_offset -= 1;
    }
    fn reload(&mut self, view: ViewId) {
        let v = self.get(view);
        let current = v.current().to_owned();
        v.loads.push(current);
    }
    fn stop(&mut self, view: ViewId) {
        self.get(view).stopped = true;
    }
    fn suspend(&mut self, view: ViewId) {
        let v = self.get(view);
        assert!(!v.visible, "only a hidden view can be suspended");
        v.suspended = true;
    }
    fn resume(&mut self, view: ViewId) {
        self.get(view).suspended = false;
    }
    fn eval(&mut self, view: ViewId, js: &str) {
        self.get(view).evals.push(js.to_owned());
    }
    fn set_popup_size(&mut self, view: ViewId, width: u32, height: u32) {
        let v = self.get(view);
        assert!(
            matches!(v.kind, ViewKind::Popup | ViewKind::Widget),
            "only popups and the widget are sized to content"
        );
        v.popup_size = Some((width, height));
    }
}

/// A clock that moves only when a test says so.
#[derive(Debug)]
pub struct FakeClock {
    now: Cell<Instant>,
    unix_ms: Cell<i64>,
    /// What `roll` returns.
    pub roll: Cell<f64>,
    /// The local time's offset from UTC, in minutes (NOISE-24).
    pub offset_minutes: Cell<i64>,
}

/// The fake wall clock starts at 2026-01-01T00:00:00Z.
pub const FAKE_EPOCH_MS: i64 = 1_767_225_600_000;

impl Default for FakeClock {
    fn default() -> Self {
        Self {
            now: Cell::new(Instant::now()),
            unix_ms: Cell::new(FAKE_EPOCH_MS),
            roll: Cell::new(0.0),
            offset_minutes: Cell::new(0),
        }
    }
}

impl FakeClock {
    pub fn advance(&self, by: Duration) {
        self.now.set(self.now.get() + by);
        self.unix_ms.set(self.unix_ms.get() + by.as_millis() as i64);
    }
}

impl Clock for FakeClock {
    fn now(&self) -> Instant {
        self.now.get()
    }
    fn unix_ms(&self) -> i64 {
        self.unix_ms.get()
    }
    fn roll(&self) -> f64 {
        self.roll.get()
    }
    fn local_day(&self, unix_ms: i64) -> i64 {
        crate::stats::local_day(unix_ms, self.offset_minutes.get())
    }
}

/// Files kept in memory; `fail` makes every save fail like a full disk.
#[derive(Debug, Default)]
pub struct FakeStorage {
    pub files: BTreeMap<String, Vec<u8>>,
    pub fail: bool,
    pub attempts: usize,
}

impl FakeStorage {
    pub fn json(&self, file: &str) -> serde_json::Value {
        serde_json::from_slice(&self.files[file]).expect("stored JSON")
    }
}

impl Storage for FakeStorage {
    fn save(&mut self, file: &str, bytes: &[u8]) -> Result<(), String> {
        self.attempts += 1;
        if self.fail {
            return Err("There is not enough space on the disk. (os error 112)".into());
        }
        self.files.insert(file.to_owned(), bytes.to_vec());
        Ok(())
    }
}

/// A shell and an engine, lent out as [`Ports`].
#[derive(Debug, Default)]
pub struct Rig {
    pub shell: FakeShell,
    pub engine: FakeEngine,
    pub clock: FakeClock,
    pub storage: FakeStorage,
    pub profile: FakeProfile,
    pub jobs: FakeJobs,
}

impl Rig {
    pub fn ports(&mut self) -> Ports<'_> {
        Ports {
            shell: &mut self.shell,
            engine: &mut self.engine,
            clock: &self.clock,
            storage: &mut self.storage,
            profile: &mut self.profile,
            jobs: &mut self.jobs,
        }
    }
}
