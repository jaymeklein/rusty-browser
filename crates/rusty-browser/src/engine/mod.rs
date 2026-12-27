//! The WebView2 engine adapter: one shared environment, one wry child web view per view.

use std::collections::HashMap;
use std::num::NonZeroIsize;
use std::path::Path;
use std::sync::mpsc;

use browser_core::{AppEvent, Engine, EngineEvent, ViewId, ViewKind};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2Environment,
    ICoreWebView2EnvironmentOptions,
};
use webview2_com::{CoreWebView2EnvironmentOptions, CreateCoreWebView2EnvironmentCompletedHandler};
use windows::Win32::Foundation::{E_POINTER, HWND, RECT};
use windows_core::{HSTRING, PCWSTR};
use wry::dpi::{PhysicalPosition, PhysicalSize};
use wry::raw_window_handle::{
    HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
};
use wry::{Rect, WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows};

use crate::events::EventSink;

/// Browser arguments wry applies to the environments it creates itself. Passing our own
/// environment makes wry skip them, so they are set here (design R3).
pub const BROWSER_ARGUMENTS: &str =
    "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection";

/// Create the single WebView2 environment every view shares (MEM-01), with its user data in
/// `profile` (SESS-01).
pub fn create_environment(profile: &Path) -> anyhow::Result<ICoreWebView2Environment> {
    let (tx, rx) = mpsc::channel();
    let options = CoreWebView2EnvironmentOptions::default();
    // SAFETY: the options object is a plain in-process COM object owned by this function, and the
    // environment call runs on this STA thread, which `wait_with_pump` keeps pumping until the
    // completion handler has run.
    unsafe {
        options.set_additional_browser_arguments(BROWSER_ARGUMENTS.to_owned());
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
        }
    }

    /// Place every tab view in `bounds`, in physical pixels of the parent's client area.
    pub fn set_bounds(&mut self, bounds: RECT) {
        self.bounds = bounds;
        for view in self.views.values() {
            if let Err(e) = view.set_bounds(wry_rect(bounds)) {
                tracing::error!("set_bounds failed: {e}");
            }
        }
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

    fn build(&self, view: ViewId, url: &str) -> wry::Result<WebView> {
        let titles = self.sink.clone();
        WebViewBuilder::new()
            .with_url(url)
            .with_bounds(wry_rect(self.bounds))
            .with_document_title_changed_handler(move |title| {
                titles.core(AppEvent::Engine(view, EngineEvent::TitleChanged(title)));
            })
            .with_environment(self.environment.clone())
            .build_as_child(&Parent(self.parent))
    }
}

impl Engine for WebEngine {
    fn create(&mut self, view: ViewId, kind: ViewKind, url: &str) {
        match kind {
            ViewKind::Tab => match self.build(view, url) {
                Ok(webview) => {
                    self.views.insert(view, webview);
                }
                Err(e) => tracing::error!("creating a web view failed: {e}"),
            },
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
        if let Some(webview) = self.views.get(&view) {
            if let Err(e) = webview.set_visible(visible) {
                tracing::error!("set_visible failed: {e}");
            }
        }
    }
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
