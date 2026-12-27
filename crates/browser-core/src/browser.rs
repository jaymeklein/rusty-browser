//! The browser controller: turns user actions and engine events into window and engine calls.

use crate::omnibox;
use crate::ports::{Ports, ViewId, ViewKind};
use crate::tabs::{Tab, TabId, TabStrip};

/// What a new tab loads (TAB-01, TAB-02).
pub const NEW_TAB_URL: &str = "https://duckduckgo.com/";

/// Something the user did in the native window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// The user pressed Enter in the address bar with this text.
    Submit(String),
}

/// Something a web view reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineEvent {
    TitleChanged(String),
}

/// One input to the controller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppEvent {
    Action(Action),
    Engine(ViewId, EngineEvent),
}

/// The state machine behind one browser window.
#[derive(Debug, Default)]
pub struct Browser {
    tabs: TabStrip,
    next_id: u64,
}

impl Browser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn tabs(&self) -> &TabStrip {
        &self.tabs
    }

    /// Open the window's first tab (TAB-01).
    pub fn start(&mut self, out: &mut Ports<'_>) {
        self.open_tab(NEW_TAB_URL, out);
        out.shell.focus_address(true);
    }

    pub fn handle(&mut self, event: AppEvent, out: &mut Ports<'_>) {
        match event {
            AppEvent::Action(Action::Submit(text)) => self.submit(&text, out),
            AppEvent::Engine(view, EngineEvent::TitleChanged(title)) => {
                if let Some(tab) = self.tabs.by_view_mut(view) {
                    tab.title = title;
                }
                self.show_tabs(out);
            }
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
        out.shell.set_address(&url);
    }

    fn open_tab(&mut self, url: &str, out: &mut Ports<'_>) {
        let id = self.next_id();
        let view = ViewId(id);
        out.engine.create(view, ViewKind::Tab, url);
        self.tabs.push_active(Tab {
            id: TabId(id),
            view: Some(view),
            url: url.to_owned(),
            title: String::new(),
        });
        out.shell.set_address(url);
        self.show_tabs(out);
    }

    fn show_tabs(&self, out: &mut Ports<'_>) {
        out.shell
            .set_tabs(&self.tabs.views(), self.tabs.active_index());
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
        (browser, rig)
    }

    fn submit(browser: &mut Browser, rig: &mut Rig, text: &str) {
        browser.handle(
            AppEvent::Action(Action::Submit(text.to_owned())),
            &mut rig.ports(),
        );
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
    fn mem_02_creates_web_views_only_for_tabs_never_for_browser_ui() {
        let (mut browser, mut rig) = started();
        submit(&mut browser, &mut rig, "example.com");
        assert_eq!(rig.engine.views.len(), browser.tabs().len());
        assert!(rig.engine.views.values().all(|v| v.kind == ViewKind::Tab));
    }

    #[test]
    fn nav_01_navigates_active_tab_to_typed_url_unchanged() {
        let (mut browser, mut rig) = started();
        submit(&mut browser, &mut rig, "https://example.com/a?b=c");
        let view = browser.tabs().active().and_then(|t| t.view).expect("view");
        assert_eq!(
            rig.engine.view(view).loads.last().map(String::as_str),
            Some("https://example.com/a?b=c")
        );
        assert_eq!(rig.shell.address, "https://example.com/a?b=c");
    }

    #[test]
    fn nav_02_navigates_host_like_text_over_https() {
        let (mut browser, mut rig) = started();
        submit(&mut browser, &mut rig, "localhost:8080/app");
        let view = browser.tabs().active().and_then(|t| t.view).expect("view");
        assert_eq!(
            rig.engine.view(view).loads.last().map(String::as_str),
            Some("https://localhost:8080/app")
        );
    }

    #[test]
    fn nav_03_navigates_other_text_to_a_duckduckgo_search() {
        let (mut browser, mut rig) = started();
        submit(&mut browser, &mut rig, "rust lang");
        let view = browser.tabs().active().and_then(|t| t.view).expect("view");
        assert_eq!(
            rig.engine.view(view).loads.last().map(String::as_str),
            Some("https://duckduckgo.com/?q=rust%20lang")
        );
    }

    #[test]
    fn nav_04_leaves_the_page_unchanged_for_blank_input() {
        let (mut browser, mut rig) = started();
        submit(&mut browser, &mut rig, "   ");
        let view = browser.tabs().active().and_then(|t| t.view).expect("view");
        assert_eq!(rig.engine.view(view).loads, vec![NEW_TAB_URL.to_owned()]);
        assert_eq!(rig.shell.address, NEW_TAB_URL);
    }

    #[test]
    fn nav_05_never_loads_typed_javascript() {
        let (mut browser, mut rig) = started();
        submit(&mut browser, &mut rig, "javascript:alert(1)");
        let view = browser.tabs().active().and_then(|t| t.view).expect("view");
        let last = rig
            .engine
            .view(view)
            .loads
            .last()
            .cloned()
            .unwrap_or_default();
        assert_eq!(last, "https://duckduckgo.com/?q=javascript%3Aalert%281%29");
    }
}
