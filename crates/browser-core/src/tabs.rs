//! The ordered set of tabs in the window and which one is active.

use std::time::Instant;

use crate::ports::{TabView, ViewId};

/// Longest tab label before it is cut (TAB-06).
pub const LABEL_MAX_CHARS: usize = 30;

/// Identifies a tab for as long as it is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TabId(pub u64);

/// What the tab's web view is doing with its memory.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ViewState {
    #[default]
    Live,
    /// Suspended by the engine; the page is intact (MEM-03, MEM-07).
    Suspended,
    /// The web view is gone; only URL, title and position remain (MEM-04).
    Discarded,
}

/// One browser tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    pub id: TabId,
    /// The web view showing the tab, or `None` once it is discarded.
    pub view: Option<ViewId>,
    pub url: String,
    pub title: String,
    pub can_back: bool,
    pub can_fwd: bool,
    pub loading: bool,
    pub state: ViewState,
    /// When the tab was last hidden, or `None` while it is the active tab.
    pub hidden_since: Option<Instant>,
    pub playing_audio: bool,
    /// The user chose "Keep this tab awake" (MEM-10).
    pub keep_awake: bool,
    /// Requests blocked on the page since it started loading, by host (NOISE-22, NOISE-23).
    pub blocked: std::collections::BTreeMap<String, u32>,
}

impl Tab {
    pub fn new(id: TabId, view: Option<ViewId>, url: &str) -> Self {
        Self {
            id,
            view,
            url: url.to_owned(),
            title: String::new(),
            can_back: false,
            can_fwd: false,
            loading: false,
            state: ViewState::Live,
            hidden_since: None,
            playing_audio: false,
            keep_awake: false,
            blocked: std::collections::BTreeMap::new(),
        }
    }
}

/// The tab-strip label: the title cut to 30 characters plus "…", or the URL's host when the
/// title is empty (TAB-06).
pub fn label(tab: &Tab) -> String {
    let title = tab.title.trim();
    if title.is_empty() {
        return url::Url::parse(&tab.url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned))
            .unwrap_or_else(|| tab.url.clone());
    }
    if title.chars().count() > LABEL_MAX_CHARS {
        let cut: String = title.chars().take(LABEL_MAX_CHARS).collect();
        format!("{cut}…")
    } else {
        title.to_owned()
    }
}

/// What closing a tab left behind.
#[derive(Debug, PartialEq, Eq)]
pub enum Closed {
    /// The strip still has tabs; the active one may have changed.
    Remaining(Tab),
    /// That was the last tab (TAB-04).
    Empty(Tab),
}

/// The tabs of the window, in strip order, with the active one.
#[derive(Debug, Default)]
pub struct TabStrip {
    tabs: Vec<Tab>,
    active: usize,
}

impl TabStrip {
    /// Insert `tab` directly after the tab at `after` (or first when empty) and make it active.
    /// Returns its index (TAB-02, TAB-07).
    pub fn insert_after(&mut self, after: Option<usize>, tab: Tab) -> usize {
        let index = match after {
            Some(i) if i < self.tabs.len() => i + 1,
            _ => self.tabs.len(),
        };
        self.tabs.insert(index, tab);
        self.active = index;
        index
    }

    /// Remove the tab at `index`. When it was active, the tab to its right becomes active, or
    /// the one to its left when it was the last (TAB-03).
    pub fn remove(&mut self, index: usize) -> Option<Closed> {
        if index >= self.tabs.len() {
            return None;
        }
        let tab = self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.active = 0;
            return Some(Closed::Empty(tab));
        }
        if index < self.active || self.active >= self.tabs.len() {
            self.active -= 1;
        }
        Some(Closed::Remaining(tab))
    }

    pub fn set_active(&mut self, index: usize) -> bool {
        if index < self.tabs.len() {
            self.active = index;
            true
        } else {
            false
        }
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

    pub fn get(&self, index: usize) -> Option<&Tab> {
        self.tabs.get(index)
    }

    pub fn get_mut(&mut self, index: usize) -> Option<&mut Tab> {
        self.tabs.get_mut(index)
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Tab> {
        self.tabs.iter_mut()
    }

    pub fn index_of_view(&self, view: ViewId) -> Option<usize> {
        self.tabs.iter().position(|t| t.view == Some(view))
    }

    pub fn by_view_mut(&mut self, view: ViewId) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.view == Some(view))
    }

    pub fn iter(&self) -> impl Iterator<Item = &Tab> {
        self.tabs.iter()
    }

    /// What the native tab strip shows, in order.
    pub fn views(&self) -> Vec<TabView> {
        self.tabs
            .iter()
            .map(|t| TabView {
                label: label(t),
                kept_awake: t.keep_awake,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(n: u64) -> Tab {
        Tab::new(
            TabId(n),
            Some(ViewId(n)),
            &format!("https://site{n}.example/"),
        )
    }

    fn strip(n: u64, active: usize) -> TabStrip {
        let mut s = TabStrip::default();
        for i in 1..=n {
            s.insert_after(s.len().checked_sub(1), tab(i));
        }
        s.set_active(active);
        s
    }

    fn ids(s: &TabStrip) -> Vec<u64> {
        s.iter().map(|t| t.id.0).collect()
    }

    #[test]
    fn tab_02_inserts_directly_after_the_given_tab_and_activates_it() {
        let mut s = strip(3, 0);
        let index = s.insert_after(Some(0), tab(9));
        assert_eq!(index, 1);
        assert_eq!(ids(&s), vec![1, 9, 2, 3]);
        assert_eq!(s.active().map(|t| t.id.0), Some(9));
    }

    #[test]
    fn tab_03_closing_the_active_tab_activates_its_right_neighbour() {
        let mut s = strip(3, 1);
        assert!(matches!(s.remove(1), Some(Closed::Remaining(t)) if t.id.0 == 2));
        assert_eq!(ids(&s), vec![1, 3]);
        assert_eq!(s.active().map(|t| t.id.0), Some(3));
    }

    #[test]
    fn tab_03_closing_the_active_last_tab_activates_its_left_neighbour() {
        let mut s = strip(3, 2);
        s.remove(2);
        assert_eq!(s.active().map(|t| t.id.0), Some(2));
    }

    #[test]
    fn tab_03_closing_a_tab_left_of_the_active_one_keeps_the_same_tab_active() {
        let mut s = strip(3, 2);
        s.remove(0);
        assert_eq!(s.active().map(|t| t.id.0), Some(3));
    }

    #[test]
    fn tab_04_closing_the_only_tab_reports_an_empty_strip() {
        let mut s = strip(1, 0);
        assert!(matches!(s.remove(0), Some(Closed::Empty(_))));
        assert!(s.is_empty());
    }

    #[test]
    fn tab_06_label_is_the_title_cut_to_30_characters() {
        let mut t = tab(1);
        t.title = "Short title".into();
        assert_eq!(label(&t), "Short title");
        t.title = "A".repeat(30);
        assert_eq!(label(&t), "A".repeat(30));
        t.title = "ä".repeat(31);
        assert_eq!(label(&t), format!("{}…", "ä".repeat(30)));
    }

    #[test]
    fn tab_06_label_is_the_host_when_the_title_is_empty() {
        let mut t = tab(1);
        t.url = "https://news.example.org/a/b?c".into();
        assert_eq!(label(&t), "news.example.org");
        t.title = "   ".into();
        assert_eq!(label(&t), "news.example.org");
    }
}
