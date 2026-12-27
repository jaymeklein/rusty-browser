//! The ordered set of tabs in the window and which one is active.

use crate::ports::{TabView, ViewId};

/// Identifies a tab for as long as it is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TabId(pub u64);

/// One browser tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    pub id: TabId,
    /// The web view showing the tab, or `None` when it has none.
    pub view: Option<ViewId>,
    pub url: String,
    pub title: String,
}

/// The tabs of the window, in strip order, with the active one.
#[derive(Debug, Default)]
pub struct TabStrip {
    tabs: Vec<Tab>,
    active: usize,
}

impl TabStrip {
    /// Append `tab` and make it active.
    pub fn push_active(&mut self, tab: Tab) {
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
    }

    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn active_index(&self) -> usize {
        self.active
    }

    pub fn active(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    pub fn active_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active)
    }

    pub fn by_view_mut(&mut self, view: ViewId) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.view == Some(view))
    }

    /// What the native tab strip shows, in order.
    pub fn views(&self) -> Vec<TabView> {
        self.tabs
            .iter()
            .map(|t| TabView {
                label: if t.title.is_empty() {
                    "New tab".to_owned()
                } else {
                    t.title.clone()
                },
            })
            .collect()
    }
}
