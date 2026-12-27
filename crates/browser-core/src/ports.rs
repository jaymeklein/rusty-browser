//! The traits through which the controller talks to the native window and the web engine.

/// Identifies one web view owned by the engine adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ViewId(pub u64);

/// What a web view is used for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewKind {
    /// The page of a browser tab.
    Tab,
}

/// What the native tab strip shows for one tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabView {
    pub label: String,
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
    fn back(&mut self, view: ViewId);
    fn forward(&mut self, view: ViewId);
    fn reload(&mut self, view: ViewId);
    fn stop(&mut self, view: ViewId);
}

/// Everything the controller may call while it handles one event.
pub struct Ports<'a> {
    pub shell: &'a mut dyn Shell,
    pub engine: &'a mut dyn Engine,
}

impl std::fmt::Debug for Ports<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ports").finish_non_exhaustive()
    }
}
