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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FakeView {
    pub kind: ViewKind,
    /// Every URL loaded in the view, in order.
    pub loads: Vec<String>,
    pub visible: bool,
}

#[derive(Debug, Default)]
pub struct FakeEngine {
    pub views: BTreeMap<ViewId, FakeView>,
}

impl FakeEngine {
    pub fn view(&self, id: ViewId) -> &FakeView {
        &self.views[&id]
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
            },
        );
    }
    fn navigate(&mut self, view: ViewId, url: &str) {
        self.views
            .get_mut(&view)
            .expect("navigate on a missing view")
            .loads
            .push(url.to_owned());
    }
    fn set_visible(&mut self, view: ViewId, visible: bool) {
        self.views
            .get_mut(&view)
            .expect("set_visible on a missing view")
            .visible = visible;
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
