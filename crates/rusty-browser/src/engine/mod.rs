//! The WebView2 engine adapter: one shared environment, one wry child web view per view.

use std::borrow::Cow;
use std::collections::HashMap;
use std::num::NonZeroIsize;
use std::path::Path;
use std::sync::mpsc;

use browser_core::keys::{self, Key};
use browser_core::{AppEvent, Engine, EngineEvent, ViewId, ViewKind};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_KEY_EVENT_KIND, COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN,
    COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN, CreateCoreWebView2EnvironmentWithOptions,
    ICoreWebView2, ICoreWebView2_3, ICoreWebView2_8, ICoreWebView2_13, ICoreWebView2Environment,
    ICoreWebView2EnvironmentOptions,
};
use webview2_com::{
    AcceleratorKeyPressedEventHandler, CoreWebView2EnvironmentOptions,
    CreateCoreWebView2EnvironmentCompletedHandler, HistoryChangedEventHandler,
    IsDocumentPlayingAudioChangedEventHandler, NavigationCompletedEventHandler,
    NavigationStartingEventHandler, SourceChangedEventHandler, TrySuspendCompletedHandler,
    take_pwstr,
};
use windows::Win32::Foundation::{E_POINTER, HWND, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows_core::{BOOL, HSTRING, Interface, PCWSTR, PWSTR};
use wry::dpi::{PhysicalPosition, PhysicalSize};
use wry::raw_window_handle::{
    HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
};
use wry::{
    NewWindowResponse, Rect, WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows,
};

mod blocked;
pub mod profile;
pub mod revisit;

use std::cell::RefCell;
use std::rc::Rc;

use browser_core::adblock::{self, AdBlocker, Source};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT,
    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_DOCUMENT,
    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_SERVICE_WORKER,
    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_SHARED_WORKER, ICoreWebView2_22,
    ICoreWebView2WebResourceRequestedEventArgs2,
};
use webview2_com::WebResourceRequestedEventHandler;
use windows_core::w;

use crate::events::EventSink;
use crate::pages;
use crate::win;

/// Runs in popup documents: reports the content's natural size, as Chrome sizes popups to
/// their content (EXTP-02). The controller clamps it to 25×25 … 800×600.
const POPUP_SIZE_SCRIPT: &str = r#"(() => {
  if (window !== window.top) return;
  const post = () => {
    const root = document.documentElement;
    if (!root || !window.ipc) return;
    root.style.width = 'max-content';
    const rect = root.getBoundingClientRect();
    // scrollHeight never drops below the viewport, so measure the content's own box.
    const body = document.body ? document.body.getBoundingClientRect().bottom : 0;
    window.ipc.postMessage(JSON.stringify({ popupSize: { w: rect.width, h: Math.max(rect.height, body) } }));
  };
  addEventListener('load', () => {
    post();
    new ResizeObserver(post).observe(document.documentElement);
  });
})();"#;

/// Browser arguments wry applies to the environments it creates itself. Passing our own
/// environment makes wry skip them, so they are set here (design R3).
pub const BROWSER_ARGUMENTS: &str =
    "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection";

/// Create the single WebView2 environment every view shares (MEM-01), with its user data in
/// `profile` (SESS-01).
pub fn create_environment(profile: &Path) -> anyhow::Result<ICoreWebView2Environment> {
    environment(profile, BROWSER_ARGUMENTS)
}

/// The same environment with all audio off, for tests: the pages they load play nothing aloud.
pub fn create_muted_environment(profile: &Path) -> anyhow::Result<ICoreWebView2Environment> {
    environment(profile, &format!("{BROWSER_ARGUMENTS} --mute-audio"))
}

fn environment(profile: &Path, arguments: &str) -> anyhow::Result<ICoreWebView2Environment> {
    let (tx, rx) = mpsc::channel();
    let options = CoreWebView2EnvironmentOptions::default();
    // SAFETY: the options object is a plain in-process COM object owned by this function, and the
    // environment call runs on this STA thread, which `wait_with_pump` keeps pumping until the
    // completion handler has run.
    unsafe {
        options.set_additional_browser_arguments(arguments.to_owned());
        options.set_are_browser_extensions_enabled(true);
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            &HSTRING::from(profile),
            &ICoreWebView2EnvironmentOptions::from(options),
            &CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
                move |result, environment| {
                    let outcome = result.and_then(|()| {
                        environment.ok_or_else(|| windows_core::Error::from(E_POINTER))
                    });
                    let _ = tx.send(outcome);
                    Ok(())
                },
            )),
        )?;
    }
    Ok(webview2_com::wait_with_pump(rx)??)
}

/// A borrowed Win32 parent window for wry.
struct Parent(HWND);

impl HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let hwnd = NonZeroIsize::new(self.0.0 as isize).ok_or(HandleError::Unavailable)?;
        let raw = RawWindowHandle::Win32(Win32WindowHandle::new(hwnd));
        // SAFETY: the parent window outlives every web view built on it; the engine is dropped
        // before the window is destroyed.
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}

/// Implements [`Engine`] with wry web views inside the main window.
pub struct WebEngine {
    environment: ICoreWebView2Environment,
    parent: HWND,
    sink: EventSink,
    bounds: RECT,
    views: HashMap<ViewId, WebView>,
    /// The window each popup view lives in (EXTP-02).
    popups: HashMap<ViewId, HWND>,
    /// Popups take activation, so losing it closes them (EXTP-03). Tests turn it off so they
    /// never take focus from the user.
    activate_popups: bool,
    profile: profile::SharedProfile,
    /// The cookie store ad clicks use, from the first tab (NOISE-05).
    cookies: revisit::SharedCookies,
    /// The tab `profile` and `cookies` were taken from. A closed web view's handles stop
    /// working, so closing it takes them again from another tab (NOISE-13).
    handles_from: Option<ViewId>,
    /// Consulted synchronously for every request of a tab (ADB-01).
    blocker: Rc<RefCell<AdBlocker>>,
    /// The URL each tab is navigating its top frame to, from NavigationStarting, so its document
    /// request is checked as `main_frame` (design R6).
    navigating: Rc<RefCell<HashMap<ViewId, String>>>,
    /// How revisits run; without it no revisit opens (NOISE-13).
    revisit_setup: Option<revisit::RevisitSetup>,
    /// The revisit environment and proxy, while a revisit is open (NOISE-20).
    revisit_env: Option<revisit::RevisitEnv>,
    revisit_view: Option<ViewId>,
}

impl std::fmt::Debug for WebEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebEngine")
            .field("views", &self.views.len())
            .finish_non_exhaustive()
    }
}

impl WebEngine {
    pub fn new(environment: ICoreWebView2Environment, parent: HWND, sink: EventSink) -> Self {
        Self {
            environment,
            parent,
            sink,
            bounds: RECT::default(),
            views: HashMap::new(),
            popups: HashMap::new(),
            activate_popups: true,
            blocker: Rc::default(),
            navigating: Rc::default(),
            profile: profile::SharedProfile::default(),
            cookies: revisit::SharedCookies::default(),
            handles_from: None,
            revisit_setup: None,
            revisit_env: None,
            revisit_view: None,
        }
    }

    /// Take the main profile and cookie store from tab `view` (NOISE-13).
    fn take_handles(&mut self, view: ViewId, webview: &WebView) {
        self.take_handles_of(view, &webview.webview());
    }

    fn take_handles_of(&mut self, view: ViewId, core: &ICoreWebView2) {
        *self.profile.borrow_mut() = profile_of(core);
        *self.cookies.borrow_mut() = revisit::cookie_access(core);
        self.handles_from = Some(view);
    }

    /// Where revisits keep their own profile, and which addresses their proxy lets through.
    pub fn set_revisit(&mut self, setup: revisit::RevisitSetup) {
        self.revisit_setup = Some(setup);
    }

    /// Run one DevTools protocol command on `view` and return its JSON result; pumps messages
    /// until it answers.
    pub fn devtools(&self, view: ViewId, method: &str, params: &str) -> anyhow::Result<String> {
        let core = self
            .core(view)
            .ok_or_else(|| anyhow::anyhow!("no view {view:?}"))?;
        let (tx, rx) = std::sync::mpsc::channel();
        // SAFETY: the handler is a COM object the web view calls on this thread, which
        // `wait_with_pump` keeps pumping until it has run.
        unsafe {
            core.CallDevToolsProtocolMethod(
                &HSTRING::from(method),
                &HSTRING::from(params),
                &webview2_com::CallDevToolsProtocolMethodCompletedHandler::create(Box::new(
                    move |result, json| {
                        let _ = tx.send(result.map(|()| json));
                        Ok(())
                    },
                )),
            )?;
        }
        Ok(webview2_com::wait_with_pump(rx)??)
    }

    /// Show a revisit page and click the ad in it (NOISE-28): the frame whose address has
    /// `frame`'s origin, else the link to `link`, scrolled into view; a left press and release
    /// at its centre, sent as input, so the page and its frame handle it as a person's click.
    fn click_in(&self, view: ViewId, frame: Option<&str>, link: &str) -> anyhow::Result<()> {
        let webview = self
            .views
            .get(&view)
            .ok_or_else(|| anyhow::anyhow!("no view {view:?}"))?;
        webview.set_visible(true)?;
        // The page lays itself out once shown, before it can be hit.
        let until = std::time::Instant::now() + std::time::Duration::from_millis(250);
        while std::time::Instant::now() < until {
            let mut msg = windows::Win32::UI::WindowsAndMessaging::MSG::default();
            // SAFETY: the standard message pump on this thread with a valid out-pointer.
            unsafe {
                use windows::Win32::UI::WindowsAndMessaging::{
                    DispatchMessageW, PM_REMOVE, PeekMessageW, TranslateMessage,
                };
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // The frame is matched by its full address, else by its origin when only one frame has
        // it. A link is looked for in the page and in the same-origin frames ad tags write
        // their creative into, at any depth; its centre is offset by each frame's position.
        let find = format!(
            "(() => {{ const frame = {frame}; const link = {link}; \
             const at = (f) => {{ try {{ return new URL(f.src, location.href); }} catch (e) {{ return null; }} }}; \
             let el = null; let chain = []; \
             if (frame) {{ let o = ''; try {{ o = new URL(frame).origin; }} catch (e) {{}} \
               const all = [...document.querySelectorAll('iframe')]; \
               el = all.find((f) => at(f) && at(f).href === frame) || null; \
               const same = all.filter((f) => at(f) && at(f).origin === o); \
               if (!el && same.length === 1) el = same[0]; \
               if (!el) return ''; }} \
             if (!el) {{ const search = (doc, path) => {{ \
                 const a = [...doc.querySelectorAll('a[href]')].find((a) => a.href === link); \
                 if (a) return [a, path]; \
                 for (const f of doc.querySelectorAll('iframe')) {{ let d = null; \
                   try {{ d = f.contentDocument; }} catch (e) {{}} \
                   if (d) {{ const r = search(d, path.concat([f])); if (r) return r; }} }} \
                 return null; }}; \
               const r = search(document, []); if (!r) return ''; el = r[0]; chain = r[1]; }} \
             (chain[0] || el).scrollIntoView({{ block: 'center', inline: 'center' }}); \
             let x = 0, y = 0; \
             for (const f of chain) {{ const b = f.getBoundingClientRect(); x += b.left + f.clientLeft; y += b.top + f.clientTop; }} \
             const r = el.getBoundingClientRect(); \
             return r.width && r.height ? JSON.stringify([x + r.left + r.width / 2, y + r.top + r.height / 2]) : ''; }})()",
            frame = serde_json::to_string(&frame)?,
            link = serde_json::to_string(link)?,
        );
        let found = self.devtools(
            view,
            "Runtime.evaluate",
            &serde_json::json!({ "expression": find, "returnByValue": true }).to_string(),
        )?;
        let found: serde_json::Value = serde_json::from_str(&found)?;
        let at = found["result"]["value"].as_str().unwrap_or_default();
        let [x, y]: [f64; 2] =
            serde_json::from_str(at).map_err(|_| anyhow::anyhow!("the ad is not on the page"))?;
        for (kind, button) in [
            ("mouseMoved", "none"),
            ("mousePressed", "left"),
            ("mouseReleased", "left"),
        ] {
            let event = serde_json::json!({
                "type": kind, "x": x, "y": y, "button": button, "clickCount": 1
            });
            self.devtools(view, "Input.dispatchMouseEvent", &event.to_string())?;
        }
        Ok(())
    }

    /// Whether the revisit environment is running (tests: it stops when the revisit closes).
    pub fn revisit_running(&self) -> bool {
        self.revisit_env.is_some()
    }

    /// Open a revisit: its own environment behind the proxy, the companion added, the user's
    /// cookies copied in, then the page (NOISE-13, NOISE-19, NOISE-20). With `referrer`, it is
    /// an ad click instead: the link is loaded as a navigation from that page, and nothing
    /// scrolls (NOISE-05).
    fn open_revisit(
        &mut self,
        view: ViewId,
        url: &str,
        referrer: Option<&str>,
    ) -> anyhow::Result<()> {
        let Some(setup) = self.revisit_setup.clone() else {
            anyhow::bail!("revisits are not set up");
        };
        if self.revisit_env.is_none() {
            self.revisit_env = revisit::unpark(&setup.profile);
        }
        if self.revisit_env.is_none() {
            self.revisit_env = Some(revisit::start(&setup, self.parent)?);
        }
        let environment = self
            .revisit_env
            .as_ref()
            .map(|e| e.environment.clone())
            .ok_or_else(|| anyhow::anyhow!("no revisit environment"))?;
        let webview = self.build_in(view, "about:blank", false, &environment, true)?;
        let core = webview.webview();
        // SAFETY: an interface query and a property write on a live web view.
        unsafe { core.cast::<ICoreWebView2_8>()?.SetIsMuted(true)? };
        // No page script may run before this is in place, so a failure stops the revisit.
        revisit::no_webrtc(&core)?;
        if let Err(e) = revisit::add_companion(&core, &setup) {
            tracing::warn!("a revisit runs without page protection: {e}");
        }
        if let Some(main) = self.cookies.borrow().as_ref() {
            let copied = revisit::cookies_of(&core)
                .map_err(anyhow::Error::from)
                .and_then(|to| {
                    // The revisit profile keeps cookies between revisits: drop them first, so
                    // a cookie the user's profile has since lost (a logout) is not brought
                    // back by the copy home (NOISE-13).
                    // SAFETY: a call on a live cookie manager.
                    unsafe { to.DeleteAllCookies()? };
                    revisit::copy_cookies(main.manager(), &to)
                });
            if let Err(e) = copied {
                tracing::warn!("a revisit runs without the user's cookies: {e}");
            }
        }
        self.views.insert(view, webview);
        self.revisit_view = Some(view);
        match referrer {
            None => {
                if let Some(webview) = self.views.get(&view) {
                    webview.load_url(url)?;
                }
                revisit::scroll(&core);
            }
            // A DevTools navigation carries the referrer, as a click's own does (design: real
            // clicks).
            Some(referrer) => {
                let params = serde_json::json!({ "url": url, "referrer": referrer });
                self.devtools(view, "Page.navigate", &params.to_string())?;
            }
        }
        Ok(())
    }

    /// Open a revisit or click view, closing one still open; a view that fails to open is not
    /// opened at all, and the controller's timer closes nothing.
    fn open_revisit_or_drop(&mut self, view: ViewId, url: &str, referrer: Option<&str>) {
        if self.revisit_view.is_some() {
            self.close_revisit();
        }
        if let Err(e) = self.open_revisit(view, url, referrer) {
            tracing::error!("opening a revisit view failed: {e}");
            self.views.remove(&view);
            self.revisit_view = None;
            self.revisit_env = None;
        }
    }

    /// Close the revisit: its cookies go back to the main profile, then the environment and
    /// its proxy stop.
    fn close_revisit(&mut self) {
        let Some(view) = self.revisit_view.take() else {
            return;
        };
        revisit::stop_scrolling();
        if let (Some(webview), Some(main)) = (self.views.get(&view), self.cookies.borrow().as_ref())
        {
            let copied = revisit::cookies_of(&webview.webview())
                .map_err(anyhow::Error::from)
                .and_then(|from| revisit::copy_cookies(&from, main.manager()));
            if let Err(e) = copied {
                tracing::warn!("a revisit's cookies were not kept: {e}");
            }
        }
        self.views.remove(&view);
        self.navigating.borrow_mut().remove(&view);
        if let (Some(env), Some(setup)) = (self.revisit_env.take(), self.revisit_setup.as_ref()) {
            revisit::park(&setup.profile, env);
        }
    }

    /// Share the controller's ad blocker; call before the first view is created.
    pub fn set_blocker(&mut self, blocker: Rc<RefCell<AdBlocker>>) {
        self.blocker = blocker;
    }

    /// Show popups without activating them (tests).
    pub fn set_activate_popups(&mut self, activate: bool) {
        self.activate_popups = activate;
    }

    /// The window of a popup view.
    pub fn popup_window(&self, view: ViewId) -> Option<HWND> {
        self.popups.get(&view).copied()
    }

    /// The profile every view shares, set when the first view is created.
    pub fn shared_profile(&self) -> profile::SharedProfile {
        self.profile.clone()
    }

    /// The installed WebView2 runtime version, sent as `prodversion` (EXT-04).
    pub fn runtime_version(&self) -> String {
        let mut version = PWSTR::null();
        // SAFETY: valid out-pointer on the live environment; take_pwstr frees the string.
        match unsafe { self.environment.BrowserVersionString(&mut version) } {
            Ok(()) => runtime_number(&take_pwstr(version)),
            Err(e) => {
                tracing::error!("BrowserVersionString failed: {e}");
                String::from("131.0")
            }
        }
    }

    /// Place every tab view in `bounds`, in physical pixels of the parent's client area.
    pub fn set_bounds(&mut self, bounds: RECT) {
        self.bounds = bounds;
        let tabs = self
            .views
            .iter()
            .filter(|(id, _)| !self.popups.contains_key(id));
        for (_, view) in tabs {
            if let Err(e) = view.set_bounds(wry_rect(bounds)) {
                tracing::error!("set_bounds failed: {e}");
            }
        }
    }

    /// Whether `view` is shown and whether it is muted (NOISE-13).
    pub fn shown_and_muted(&self, view: ViewId) -> Option<(bool, bool)> {
        let webview = self.views.get(&view)?;
        let (mut shown, mut muted) = (BOOL::default(), BOOL::default());
        // SAFETY: valid out-pointers on a live controller and web view.
        unsafe {
            webview.controller().IsVisible(&mut shown).ok()?;
            webview
                .webview()
                .cast::<ICoreWebView2_8>()
                .ok()?
                .IsMuted(&mut muted)
                .ok()?;
        }
        Some((shown.as_bool(), muted.as_bool()))
    }

    /// The WebView2 browser process that hosts `view`.
    pub fn browser_process_id(&self, view: ViewId) -> Option<u32> {
        let mut pid = 0u32;
        let webview = self.views.get(&view)?.webview();
        // SAFETY: `pid` is a valid out-pointer for the duration of the call.
        unsafe { webview.BrowserProcessId(&mut pid) }.ok()?;
        Some(pid)
    }

    pub fn environment(&self) -> &ICoreWebView2Environment {
        &self.environment
    }

    /// An extension popup: its own borderless window, a page that reports its content size,
    /// and Esc to close (EXTP-02, EXTP-03).
    fn build_popup(
        &mut self,
        view: ViewId,
        url: &str,
        anchor: win::popup::Anchor,
    ) -> anyhow::Result<()> {
        let window = win::popup::create(view, self.activate_popups, anchor)?;
        let (w, h) = win::popup::place(
            window,
            win::popup::INITIAL_SIZE.0,
            win::popup::INITIAL_SIZE.1,
        );
        let commands = self.sink.clone();
        let built = WebViewBuilder::new()
            .with_url(url)
            // Focusing at creation takes focus from whatever app is in front.
            .with_focused(false)
            .with_bounds(wry_rect(RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            }))
            .with_initialization_script(POPUP_SIZE_SCRIPT)
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            // The widget is an internal page (NOISE-23, SEC-02).
            .with_custom_protocol(pages::PROTOCOL.into(), |_id, request| {
                internal_response(&request.uri().to_string())
            })
            .with_https_scheme(true)
            // The controller accepts only the size message from an extension popup (design N1),
            // and the widget's commands from the widget.
            .with_ipc_handler(move |request| {
                let source = request.uri().to_string();
                let body = request.into_body();
                commands.core(AppEvent::Ipc { view, source, body });
            })
            .with_environment(self.environment.clone())
            .build_as_child(&Parent(window));
        let webview = match built {
            Ok(webview) => webview,
            Err(e) => {
                win::popup::destroy(window);
                return Err(e.into());
            }
        };
        let sink = self.sink.clone();
        let mut token = 0i64;
        // SAFETY: the handler is a COM object the controller keeps alive and calls on this UI
        // thread; out-pointers are valid for each call.
        unsafe {
            webview.controller().add_AcceleratorKeyPressed(
                &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                    args.KeyEventKind(&mut kind)?;
                    let mut vk = 0u32;
                    args.VirtualKey(&mut vk)?;
                    if kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN && vk == u32::from(VK_ESCAPE.0)
                    {
                        args.SetHandled(true)?;
                        sink.core(AppEvent::Engine(view, EngineEvent::PopupClosed));
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }
        if self.activate_popups {
            let _ = webview.focus();
        }
        self.views.insert(view, webview);
        self.popups.insert(view, window);
        Ok(())
    }

    fn build(&self, view: ViewId, url: &str, visible: bool) -> wry::Result<WebView> {
        self.build_in(view, url, visible, &self.environment, false)
    }

    /// A web view in `environment`. A revisit view is not given to the ad blocker, and gets
    /// the revisit guard instead (NOISE-19, ad-noise N5).
    fn build_in(
        &self,
        view: ViewId,
        url: &str,
        visible: bool,
        environment: &ICoreWebView2Environment,
        revisit_view: bool,
    ) -> wry::Result<WebView> {
        // A revisit view lives in the revisit environment's off-screen window (NOISE-28).
        let (parent, bounds) = match self.revisit_env.as_ref().filter(|_| revisit_view) {
            Some(env) => (env.window, revisit::BOUNDS),
            None => (self.parent, self.bounds),
        };
        let titles = self.sink.clone();
        let popups = self.sink.clone();
        let commands = self.sink.clone();
        let webview = WebViewBuilder::new()
            .with_url(url)
            .with_visible(visible)
            // Creating a view must not move keyboard focus to the browser (a game or
            // another app in front keeps it); a click or Ctrl+L focuses it later.
            .with_focused(false)
            .with_bounds(wry_rect(bounds))
            .with_document_title_changed_handler(move |title| {
                titles.core(AppEvent::Engine(view, EngineEvent::TitleChanged(title)));
            })
            // A page's new window opens as a tab after its opener (TAB-07).
            .with_new_window_req_handler(move |url, _features| {
                popups.core(AppEvent::Engine(view, EngineEvent::NewWindowRequested(url)));
                NewWindowResponse::Deny
            })
            // Internal pages at https://rusty-internal.localhost (NAV-10, SEC-02).
            .with_custom_protocol(pages::PROTOCOL.into(), |_id, request| {
                internal_response(&request.uri().to_string())
            })
            .with_https_scheme(true)
            // Every message carries its sender's URL; the controller authorizes it (SEC-01).
            .with_ipc_handler(move |request| {
                let source = request.uri().to_string();
                let body = request.into_body();
                commands.core(AppEvent::Ipc { view, source, body });
            })
            .with_environment(environment.clone())
            .build_as_child(&Parent(parent))?;
        if let Err(e) = self.watch(view, &webview) {
            tracing::error!("registering web view handlers failed: {e}");
        }
        if revisit_view {
            if let Err(e) = revisit::guard(&webview.webview()) {
                tracing::error!("the revisit guard could not be set: {e}");
            }
        } else if let Err(e) = self.filter_requests(view, &webview) {
            tracing::error!("the ad blocker could not watch requests: {e}");
        }
        Ok(webview)
    }

    /// Fail blocked requests as network errors before they leave the engine (ADB-01). The
    /// blocker is borrowed for one check only; nothing else runs in this callback.
    fn filter_requests(&self, view: ViewId, webview: &WebView) -> windows_core::Result<()> {
        let core = webview.webview();
        let kinds = COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_DOCUMENT
            | COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_SHARED_WORKER
            | COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_SERVICE_WORKER;
        let blocker = Rc::clone(&self.blocker);
        let navigating = Rc::clone(&self.navigating);
        let environment = self.environment.clone();
        let sink = self.sink.clone();
        let mut token = 0i64;
        // SAFETY: the handler is a COM object the web view keeps alive and calls on this UI
        // thread; every out-pointer is valid for its call.
        unsafe {
            core.cast::<ICoreWebView2_22>()?
                .AddWebResourceRequestedFilterWithRequestSourceKinds(
                    w!("*"),
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                    kinds,
                )?;
            core.add_WebResourceRequested(
                &WebResourceRequestedEventHandler::create(Box::new(move |sender, args| {
                    let (Some(sender), Some(args)) = (sender, args) else {
                        return Ok(());
                    };
                    let request = args.Request()?;
                    let mut uri = PWSTR::null();
                    request.Uri(&mut uri)?;
                    let url = take_pwstr(uri);
                    if !(url.starts_with("http://") || url.starts_with("https://")) {
                        return Ok(());
                    }
                    let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
                    args.ResourceContext(&mut context)?;
                    let mut kind = COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_DOCUMENT;
                    if let Ok(args2) = args.cast::<ICoreWebView2WebResourceRequestedEventArgs2>() {
                        args2.RequestedSourceKind(&mut kind)?;
                    }
                    let top = context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT
                        && navigating.borrow().get(&view) == Some(&url);
                    let page = if top {
                        url.clone()
                    } else {
                        source(&sender).unwrap_or_default()
                    };
                    let from = if kind == COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_DOCUMENT {
                        Source::Document(&page)
                    } else {
                        Source::Worker
                    };
                    let verdict = blocker.try_borrow().map_or(adblock::Verdict::Allow, |b| {
                        b.check(&url, from, adblock::request_type(context.0, top))
                    });
                    if verdict != adblock::Verdict::Allow {
                        // A blocked ad frame, or a blocked ad loader that would have made one
                        // (NOISE-26, Q38).
                        let frame = (context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT && !top)
                            || (context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT
                                && browser_core::noise::is_ad_loader(&url));
                        blocked::note(&sink, view, &url, frame);
                    }
                    match verdict {
                        adblock::Verdict::Allow => {}
                        adblock::Verdict::Block => {
                            request.SetUri(&HSTRING::from(adblock::BLOCKED_URI))?;
                        }
                        // The stand-in answers in place of the server, which is never asked
                        // (FLT-16).
                        adblock::Verdict::StandIn { mime, body } => {
                            let stream = windows::Win32::UI::Shell::SHCreateMemStream(Some(&body))
                                .ok_or_else(|| windows_core::Error::from(E_POINTER))?;
                            let headers = HSTRING::from(format!(
                                "Content-Type: {mime}\r\nAccess-Control-Allow-Origin: *"
                            ));
                            let response = environment.CreateWebResourceResponse(
                                &stream,
                                200,
                                w!("OK"),
                                &headers,
                            )?;
                            args.SetResponse(&response)?;
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }
        Ok(())
    }

    /// Report navigation state (NAV-06, NAV-07, NAV-09), and route browser shortcuts typed
    /// inside a page to the controller (NAV-08, TAB-02, TAB-03, TAB-05).
    fn watch(&self, view: ViewId, webview: &WebView) -> windows_core::Result<()> {
        let core = webview.webview();
        let mut token = 0i64;
        let sink = self.sink.clone();
        let emit = move |event| sink.core(AppEvent::Engine(view, event));
        // SAFETY: every handler is a COM object the web view keeps alive and calls on this UI
        // thread; each out-pointer is valid for the duration of its call.
        unsafe {
            let e = emit.clone();
            let navigating = Rc::clone(&self.navigating);
            core.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        let mut uri = PWSTR::null();
                        args.Uri(&mut uri)?;
                        navigating.borrow_mut().insert(view, take_pwstr(uri));
                    }
                    // Blocks of the old page are counted before the new one starts (R2).
                    blocked::flush(view);
                    e(EngineEvent::LoadStarted);
                    Ok(())
                })),
                &mut token,
            )?;
            let e = emit.clone();
            core.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                    let mut ok = BOOL(0);
                    if let Some(args) = args {
                        args.IsSuccess(&mut ok)?;
                    }
                    e(EngineEvent::LoadFinished { ok: ok.as_bool() });
                    Ok(())
                })),
                &mut token,
            )?;
            let e = emit.clone();
            core.add_SourceChanged(
                &SourceChangedEventHandler::create(Box::new(move |sender, _| {
                    if let Some(sender) = sender {
                        e(EngineEvent::UrlChanged(source(&sender)?));
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let e = emit.clone();
            core.cast::<ICoreWebView2_8>()?
                .add_IsDocumentPlayingAudioChanged(
                    &IsDocumentPlayingAudioChangedEventHandler::create(Box::new(
                        move |sender, _| {
                            if let Some(sender) =
                                sender.and_then(|s| s.cast::<ICoreWebView2_8>().ok())
                            {
                                let mut playing = BOOL(0);
                                sender.IsDocumentPlayingAudio(&mut playing)?;
                                e(EngineEvent::AudioChanged(playing.as_bool()));
                            }
                            Ok(())
                        },
                    )),
                    &mut token,
                )?;
            let e = emit;
            core.add_HistoryChanged(
                &HistoryChangedEventHandler::create(Box::new(move |sender, _| {
                    if let Some(sender) = sender {
                        let (mut back, mut fwd) = (BOOL(0), BOOL(0));
                        sender.CanGoBack(&mut back)?;
                        sender.CanGoForward(&mut fwd)?;
                        e(EngineEvent::HistoryChanged {
                            can_back: back.as_bool(),
                            can_fwd: fwd.as_bool(),
                        });
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let sink = self.sink.clone();
            webview.controller().add_AcceleratorKeyPressed(
                &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                    args.KeyEventKind(&mut kind)?;
                    if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                        && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
                    {
                        return Ok(());
                    }
                    let mut vk = 0u32;
                    args.VirtualKey(&mut vk)?;
                    let key: Key = win::key_with_modifiers(vk as u16);
                    if let Some(action) = keys::shortcut(key) {
                        args.SetHandled(true)?;
                        sink.core(AppEvent::Action(action));
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }
        Ok(())
    }

    /// Whether the engine reports `view` as suspended.
    pub fn is_suspended(&self, view: ViewId) -> Option<bool> {
        let core = self.core(view)?.cast::<ICoreWebView2_3>().ok()?;
        let mut suspended = BOOL(0);
        // SAFETY: `suspended` is a valid out-pointer.
        unsafe { core.IsSuspended(&mut suspended) }.ok()?;
        Some(suspended.as_bool())
    }

    fn core(&self, view: ViewId) -> Option<ICoreWebView2> {
        self.views.get(&view).map(|w| w.webview())
    }
}

/// The profile behind a web view, which extension calls go through.
fn profile_of(
    core: &ICoreWebView2,
) -> Option<webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Profile7> {
    // SAFETY: plain interface queries on a live web view.
    let profile = unsafe { core.cast::<ICoreWebView2_13>().and_then(|c| c.Profile()) };
    match profile.and_then(|p| p.cast()) {
        Ok(profile) => Some(profile),
        Err(e) => {
            tracing::error!("this WebView2 runtime has no extension support: {e}");
            None
        }
    }
}

/// The dotted version number at the start of a runtime version string such as
/// `"131.0.2903.70 canary"`.
pub fn runtime_number(version: &str) -> String {
    version
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_owned()
}

/// The web view's current top-level URL.
fn source(webview: &ICoreWebView2) -> windows_core::Result<String> {
    let mut uri = PWSTR::null();
    // SAFETY: `uri` is a valid out-pointer; take_pwstr frees the returned string.
    unsafe { webview.Source(&mut uri)? };
    Ok(take_pwstr(uri))
}

/// Log a failed engine call.
fn check(what: &str, result: windows_core::Result<()>) {
    if let Err(e) = result {
        tracing::error!("{what} failed: {e}");
    }
}

impl Drop for WebEngine {
    fn drop(&mut self) {
        // A parked revisit engine goes with the engine that made it.
        revisit::shut_parked();
    }
}

impl Engine for WebEngine {
    fn create(&mut self, view: ViewId, kind: ViewKind, url: &str) {
        match kind {
            // Never shown and muted; no tab (NOISE-13, ad-noise N5).
            // Never shown and muted; no tab; its own environment behind the proxy (NOISE-13,
            // NOISE-20, ad-noise N5). A view that fails to open is not opened at all.
            ViewKind::Revisit => {
                self.open_revisit_or_drop(view, url, None);
            }
            ViewKind::Tab => match self.build(view, url, true) {
                Ok(webview) => {
                    if self.handles_from.is_none() {
                        self.take_handles(view, &webview);
                    }
                    self.views.insert(view, webview);
                }
                Err(e) => tracing::error!("creating a web view failed: {e}"),
            },
            ViewKind::Popup => {
                if let Err(e) = self.build_popup(view, url, win::popup::Anchor::Extensions) {
                    tracing::error!("opening an extension popup failed: {e}");
                }
            }
            ViewKind::Widget => {
                if let Err(e) = self.build_popup(view, url, win::popup::Anchor::Shield) {
                    tracing::error!("opening the shield widget failed: {e}");
                }
            }
        }
    }

    fn navigate(&mut self, view: ViewId, url: &str) {
        if let Some(webview) = self.views.get(&view) {
            if let Err(e) = webview.load_url(url) {
                tracing::error!("navigation failed: {e}");
            }
        }
    }

    fn set_visible(&mut self, view: ViewId, visible: bool) {
        if let Some(webview) = self.views.get(&view)
            && let Err(e) = webview.set_visible(visible)
        {
            tracing::error!("set_visible failed: {e}");
        }
    }

    fn create_click(&mut self, view: ViewId, url: &str, referrer: &str) {
        self.open_revisit_or_drop(view, url, Some(referrer));
    }
    fn navigate_from(&mut self, view: ViewId, url: &str, referrer: &str) {
        let params = serde_json::json!({ "url": url, "referrer": referrer });
        if let Err(e) = self.devtools(view, "Page.navigate", &params.to_string()) {
            tracing::warn!("a click's new window did not load: {e}");
        }
    }
    fn revisit_click(&mut self, view: ViewId, frame: Option<&str>, link: &str) {
        if let Err(e) = self.click_in(view, frame, link) {
            tracing::warn!("a revisit's click did not happen: {e}");
        }
    }
    fn destroy(&mut self, view: ViewId) {
        if self.revisit_view == Some(view) {
            return self.close_revisit();
        }
        // Dropping the wry web view closes its controller and frees the page.
        self.views.remove(&view);
        self.navigating.borrow_mut().remove(&view);
        if let Some(window) = self.popups.remove(&view) {
            win::popup::destroy(window);
        }
        if self.handles_from == Some(view) {
            self.handles_from = None;
            *self.profile.borrow_mut() = None;
            *self.cookies.borrow_mut() = None;
            let tab = self
                .views
                .iter()
                .find(|(v, _)| !self.popups.contains_key(v) && self.revisit_view != Some(**v))
                .map(|(v, w)| (*v, w.webview()));
            if let Some((tab, core)) = tab {
                self.take_handles_of(tab, &core);
            }
        }
    }

    fn set_popup_size(&mut self, view: ViewId, width: u32, height: u32) {
        let (Some(&window), Some(webview)) = (self.popups.get(&view), self.views.get(&view)) else {
            return;
        };
        let (w, h) = win::popup::place(window, width, height);
        if let Err(e) = webview.set_bounds(wry_rect(RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        })) {
            tracing::error!("sizing the popup failed: {e}");
        }
    }

    fn back(&mut self, view: ViewId) {
        if let Some(core) = self.core(view) {
            // SAFETY: a plain call on a live web view.
            check("GoBack", unsafe { core.GoBack() });
        }
    }

    fn forward(&mut self, view: ViewId) {
        if let Some(core) = self.core(view) {
            // SAFETY: a plain call on a live web view.
            check("GoForward", unsafe { core.GoForward() });
        }
    }

    fn reload(&mut self, view: ViewId) {
        if let Some(core) = self.core(view) {
            // SAFETY: a plain call on a live web view.
            check("Reload", unsafe { core.Reload() });
        }
    }

    fn stop(&mut self, view: ViewId) {
        if let Some(core) = self.core(view) {
            // SAFETY: a plain call on a live web view.
            check("Stop", unsafe { core.Stop() });
        }
    }

    fn suspend(&mut self, view: ViewId) {
        let Some(core) = self
            .core(view)
            .and_then(|c| c.cast::<ICoreWebView2_3>().ok())
        else {
            return;
        };
        // MemoryUsageTargetLevel is never set alongside this (design: Q13).
        let done = TrySuspendCompletedHandler::create(Box::new(|result, suspended| {
            if let Err(e) = result {
                tracing::warn!("TrySuspend failed: {e}");
            } else if !suspended {
                tracing::debug!("the engine declined to suspend a tab");
            }
            Ok(())
        }));
        // SAFETY: the view is hidden (the controller suspends only hidden tabs) and live.
        check("TrySuspend", unsafe { core.TrySuspend(&done) });
    }

    fn eval(&mut self, view: ViewId, js: &str) {
        if let Some(webview) = self.views.get(&view)
            && let Err(e) = webview.evaluate_script(js)
        {
            tracing::error!("running a script failed: {e}");
        }
    }

    fn resume(&mut self, view: ViewId) {
        if let Some(core) = self
            .core(view)
            .and_then(|c| c.cast::<ICoreWebView2_3>().ok())
        {
            // SAFETY: a plain call on a live web view.
            check("Resume", unsafe { core.Resume() });
        }
    }
}

/// The protocol handler's response, with the internal page policy (SEC-02).
fn internal_response(uri: &str) -> wry::http::Response<Cow<'static, [u8]>> {
    let served = pages::respond(uri);
    wry::http::Response::builder()
        .status(served.status)
        .header("Content-Type", served.content_type)
        .header("Content-Security-Policy", pages::CSP)
        .header("X-Content-Type-Options", "nosniff")
        .body(Cow::Borrowed(served.body))
        .unwrap_or_else(|e| {
            tracing::error!("building an internal response failed: {e}");
            wry::http::Response::new(Cow::Borrowed(&b""[..]))
        })
}

fn wry_rect(r: RECT) -> Rect {
    Rect {
        position: PhysicalPosition::new(r.left, r.top).into(),
        size: PhysicalSize::new(
            (r.right - r.left).max(0) as u32,
            (r.bottom - r.top).max(0) as u32,
        )
        .into(),
    }
}
