//! Test doubles for the ports. They keep the state a real window and engine would show, so tests
//! assert outcomes (what is on screen, which views exist) rather than call counts.

use std::collections::BTreeMap;

use crate::ports::{Engine, Ports, Shell, TabView, ViewId, ViewKind};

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
}

impl FakeView {
    pub fn current(&self) -> &str {
        self.loads.last().map(String::as_str).unwrap_or_default()
    }
}

#[derive(Debug, Default)]
pub struct FakeEngine {
    pub views: BTreeMap<ViewId, FakeView>,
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
            },
        );
    }
    fn navigate(&mut self, view: ViewId, url: &str) {
        self.get(view).loads.push(url.to_owned());
    }
    fn set_visible(&mut self, view: ViewId, visible: bool) {
        self.get(view).visible = visible;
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
}

/// A shell and an engine, lent out as [`Ports`].
#[derive(Debug, Default)]
pub struct Rig {
    pub shell: FakeShell,
    pub engine: FakeEngine,
}

impl Rig {
    pub fn ports(&mut self) -> Ports<'_> {
        Ports {
            shell: &mut self.shell,
            engine: &mut self.engine,
        }
    }
}
