//! The revisit environment (NOISE-13, NOISE-19, NOISE-20; ad-noise design, Shell): a second
//! WebView2 environment on its own data folder whose only route to the network is the Rusty
//! proxy. It lives while a revisit is open. The user's cookies are copied in before the page
//! loads and back when it closes, so the noise reaches the user's own profile (Q4).

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_PERMISSION_STATE_DENY, ICoreWebView2, ICoreWebView2_2, ICoreWebView2_4,
    ICoreWebView2_10, ICoreWebView2_13, ICoreWebView2CookieManager, ICoreWebView2Environment,
    ICoreWebView2Profile7,
};
use webview2_com::{
    BasicAuthenticationRequestedEventHandler, DownloadStartingEventHandler,
    GetCookiesCompletedHandler, PermissionRequestedEventHandler,
    ProfileAddBrowserExtensionCompletedHandler, WebResourceRequestedEventHandler, take_pwstr,
};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, KillTimer, RegisterClassExW, SW_SHOWNOACTIVATE,
    SetTimer, ShowWindow, WNDCLASSEXW, WS_CLIPCHILDREN, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_POPUP,
};
use windows_core::{HSTRING, Interface, PCWSTR, PWSTR, w};

use crate::proxy::{Policy, Proxy};

/// Where the revisit environment keeps its data, where the companion is, and which addresses
/// the proxy lets through.
#[derive(Debug, Clone)]
pub struct RevisitSetup {
    /// The revisit environment's own WebView2 data folder.
    pub profile: PathBuf,
    /// The ad-block folder that holds the companion's generations.
    pub adblock: PathBuf,
    pub policy: Arc<Policy>,
}

/// The size of the revisit page, as a common desktop window (physical pixels).
pub(super) const BOUNDS: RECT = RECT {
    left: 0,
    top: 0,
    right: 1280,
    bottom: 900,
};

/// A running revisit environment, its proxy and the off-screen window its page is shown in.
pub(super) struct RevisitEnv {
    pub environment: ICoreWebView2Environment,
    pub window: HWND,
    _proxy: Proxy,
}

impl Drop for RevisitEnv {
    fn drop(&mut self) {
        // SAFETY: destroying our own window; its web view was dropped first.
        unsafe {
            let _ = DestroyWindow(self.window);
        }
    }
}

unsafe extern "system" fn revisit_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: default handling for every message.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// How long a closed revisit's engine is kept for the next revisit. WebView2 refuses a new
/// environment on the revisit profile while the last one's browser is still exiting
/// (`0x8007139F`), so back-to-back revisits reuse it; past this it is shut down (check C3).
const PARK_MS: u32 = 20_000;

thread_local! {
    static PARKED: std::cell::RefCell<Option<(usize, PathBuf, RevisitEnv)>> =
        const { std::cell::RefCell::new(None) };
}

/// Keep `env`, made for `profile`, for [`PARK_MS`], for the next revisit.
pub(super) fn park(profile: &Path, env: RevisitEnv) {
    drop(take_parked());
    // SAFETY: a thread timer with no window; this thread's message loop dispatches it.
    let id = unsafe { SetTimer(None, 0, PARK_MS, Some(park_expired)) };
    PARKED.with_borrow_mut(|p| *p = Some((id, profile.to_owned(), env)));
}

/// The parked engine made for `profile`, if it is still kept; another profile's is shut down.
pub(super) fn unpark(profile: &Path) -> Option<RevisitEnv> {
    let (made_for, env) = take_parked()?;
    (made_for == profile).then_some(env)
}

fn take_parked() -> Option<(PathBuf, RevisitEnv)> {
    let (id, profile, env) = PARKED.with_borrow_mut(Option::take)?;
    // SAFETY: killing our own thread timer.
    unsafe {
        let _ = KillTimer(None, id);
    }
    Some((profile, env))
}

/// Shut down a parked engine now.
pub(super) fn shut_parked() {
    drop(take_parked());
}

unsafe extern "system" fn park_expired(_: HWND, _: u32, _: usize, _: u32) {
    shut_parked();
}

/// How often the revisit page is scrolled down by most of a screen, as a reader would: ad
/// slots below the first screen load only when scrolled near (NOISE-25).
const SCROLL_MS: u32 = 2_500;

thread_local! {
    static SCROLLING: std::cell::RefCell<Option<(usize, ICoreWebView2)>> =
        const { std::cell::RefCell::new(None) };
}

/// Scroll `core`'s page down a screen every [`SCROLL_MS`] until [`stop_scrolling`].
pub(super) fn scroll(core: &ICoreWebView2) {
    stop_scrolling();
    // SAFETY: a thread timer with no window; this thread's message loop dispatches it.
    let id = unsafe { SetTimer(None, 0, SCROLL_MS, Some(scroll_step)) };
    SCROLLING.with_borrow_mut(|s| *s = Some((id, core.clone())));
}

pub(super) fn stop_scrolling() {
    if let Some((id, _)) = SCROLLING.with_borrow_mut(Option::take) {
        // SAFETY: killing our own thread timer.
        unsafe {
            let _ = KillTimer(None, id);
        }
    }
}

unsafe extern "system" fn scroll_step(_: HWND, _: u32, _: usize, _: u32) {
    SCROLLING.with_borrow(|s| {
        if let Some((_, core)) = s {
            // SAFETY: a script run on a live web view, its result not awaited.
            let _ = unsafe {
                core.ExecuteScript(
                    w!("window.scrollBy(0, Math.round(innerHeight * 0.8))"),
                    None::<&webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2ExecuteScriptCompletedHandler>,
                )
            };
        }
    });
}

/// A window far off every screen, never activated and with no taskbar button: the revisit page
/// is shown in it, so it renders its ads, and nobody sees it (NOISE-13, NOISE-25).
fn offscreen_window(owner: HWND) -> anyhow::Result<HWND> {
    const CLASS: PCWSTR = w!("RustyBrowserRevisit");
    // SAFETY: plain Win32 calls on the UI thread; the window is destroyed with the environment.
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(revisit_proc),
            hInstance: instance,
            lpszClassName: CLASS,
            ..Default::default()
        };
        let _ = RegisterClassExW(&class);
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CLASS,
            w!("Revisit"),
            WS_POPUP | WS_CLIPCHILDREN,
            -32000,
            -32000,
            BOUNDS.right,
            BOUNDS.bottom,
            Some(owner),
            None,
            Some(instance),
            None,
        )?;
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        Ok(hwnd)
    }
}

/// Start the proxy and the environment that routes every connection through it, loopback
/// included (External behavior: `--proxy-bypass-list=<-loopback>`). The page is never shown,
/// so it gets no GPU process: about 70 MB less while a revisit is open (check C3).
pub(super) fn start(setup: &RevisitSetup, owner: HWND) -> anyhow::Result<RevisitEnv> {
    let proxy = Proxy::start(Arc::clone(&setup.policy))?;
    let arguments = format!(
        "{} --mute-audio --disable-gpu --disable-features=CalculateNativeWinOcclusion --proxy-server=http://127.0.0.1:{} --proxy-bypass-list=<-loopback>",
        super::BROWSER_ARGUMENTS,
        proxy.port()
    );
    let environment = super::environment(&setup.profile, &arguments)?;
    let window = offscreen_window(owner)?;
    Ok(RevisitEnv {
        environment,
        window,
        _proxy: proxy,
    })
}

/// The cookie manager of a live web view.
pub(super) fn cookies_of(core: &ICoreWebView2) -> windows_core::Result<ICoreWebView2CookieManager> {
    // SAFETY: an interface query and a property read on a live web view.
    unsafe { core.cast::<ICoreWebView2_2>()?.CookieManager() }
}

/// Write every cookie of `from` into `to`; returns how many (design: copy in and out). Runs on
/// the UI thread and pumps messages until the cookies are read.
pub(super) fn copy_cookies(
    from: &ICoreWebView2CookieManager,
    to: &ICoreWebView2CookieManager,
) -> anyhow::Result<usize> {
    let (tx, rx) = mpsc::channel();
    let target = to.clone();
    // SAFETY: the completion handler is a COM object the manager calls on this thread, which
    // `wait_with_pump` keeps pumping until it has run; every out-pointer is valid for its call.
    unsafe {
        from.GetCookies(
            &HSTRING::new(),
            &GetCookiesCompletedHandler::create(Box::new(move |result, list| {
                let copied = (|| -> windows_core::Result<usize> {
                    result?;
                    let Some(list) = list else { return Ok(0) };
                    let mut count = 0u32;
                    list.Count(&mut count)?;
                    for i in 0..count {
                        target.AddOrUpdateCookie(&list.GetValueAtIndex(i)?)?;
                    }
                    Ok(count as usize)
                })();
                let _ = tx.send(copied);
                Ok(())
            })),
        )?;
    }
    Ok(webview2_com::wait_with_pump(rx)??)
}

/// Add the current companion generation to the revisit profile, so hiding and collection run
/// in revisit pages (NOISE-19). Returns once the engine has answered.
pub(super) fn add_companion(core: &ICoreWebView2, adblock: &Path) -> anyhow::Result<()> {
    let Some((_, dir)) = browser_core::companion::current(adblock) else {
        anyhow::bail!("no companion generation to add");
    };
    // SAFETY: interface queries on a live web view.
    let profile: ICoreWebView2Profile7 =
        unsafe { core.cast::<ICoreWebView2_13>()?.Profile()?.cast()? };
    let (tx, rx) = mpsc::channel();
    // SAFETY: as in `copy_cookies`.
    unsafe {
        profile.AddBrowserExtension(
            &HSTRING::from(dir.as_path()),
            &ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |result, _| {
                let _ = tx.send(result);
                Ok(())
            })),
        )?;
    }
    Ok(webview2_com::wait_with_pump(rx)??)
}

/// What a revisit page may not do (ad-noise N5, NOISE-20): no download, no dialog, no
/// permission or sign-in prompt, and no request that is not http(s). Everything else goes to
/// the proxy, which checks the address; the ad blocker is not asked (NOISE-19).
pub(super) fn guard(core: &ICoreWebView2) -> windows_core::Result<()> {
    let mut token = 0i64;
    // SAFETY: each handler is a COM object the web view keeps alive and calls on this UI
    // thread; every out-pointer is valid for the duration of its call.
    unsafe {
        core.Settings()?.SetAreDefaultScriptDialogsEnabled(false)?;
        core.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
            &DownloadStartingEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    args.SetCancel(true)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        core.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        core.cast::<ICoreWebView2_10>()?
            .add_BasicAuthenticationRequested(
                &BasicAuthenticationRequestedEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        args.SetCancel(true)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        core.AddWebResourceRequestedFilter(
            w!("*"),
            webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
        )?;
        core.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(|_, args| {
                let Some(args) = args else { return Ok(()) };
                let request = args.Request()?;
                let mut uri = PWSTR::null();
                request.Uri(&mut uri)?;
                let url = take_pwstr(uri);
                if !(url.starts_with("http://") || url.starts_with("https://")) {
                    request.SetUri(&HSTRING::from(browser_core::adblock::BLOCKED_URI))?;
                }
                Ok(())
            })),
            &mut token,
        )?;
    }
    Ok(())
}
