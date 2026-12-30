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
    /// `noise.json` for the revisit environment's companion copy, with its own secret, so
    /// only its posts may carry links read in frames (NOISE-25).
    pub channel: Option<String>,
}

/// The size of a revisit page, as a common desktop window (physical pixels).
pub(super) const BOUNDS: RECT = RECT {
    left: 0,
    top: 0,
    right: 1280,
    bottom: 900,
};

/// A running revisit environment, its proxy, and the window far off every screen its pages
/// live in. A page stays hidden there, and is shown only for the second a revisit clicks an ad
/// in it, because input reaches only a shown page (NOISE-28).
pub(super) struct RevisitEnv {
    pub environment: ICoreWebView2Environment,
    pub window: HWND,
    _proxy: Proxy,
}

impl Drop for RevisitEnv {
    fn drop(&mut self) {
        // SAFETY: destroying our own window; its web views were dropped first.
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

/// A window far off every screen, never activated and with no taskbar button.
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

/// How many screens down the revisit page is scrolled at most: an endless feed would otherwise
/// keep loading for the whole revisit (check C3).
const SCROLL_SCREENS: u32 = 8;

thread_local! {
    static SCROLLING: std::cell::RefCell<Option<(usize, ICoreWebView2, u32)>> =
        const { std::cell::RefCell::new(None) };
}

/// Scroll `core`'s page down a screen every [`SCROLL_MS`] until [`stop_scrolling`].
pub(super) fn scroll(core: &ICoreWebView2) {
    stop_scrolling();
    // SAFETY: a thread timer with no window; this thread's message loop dispatches it.
    let id = unsafe { SetTimer(None, 0, SCROLL_MS, Some(scroll_step)) };
    SCROLLING.with_borrow_mut(|s| *s = Some((id, core.clone(), 0)));
}

pub(super) fn stop_scrolling() {
    if let Some((id, _, _)) = SCROLLING.with_borrow_mut(Option::take) {
        // SAFETY: killing our own thread timer.
        unsafe {
            let _ = KillTimer(None, id);
        }
    }
}

unsafe extern "system" fn scroll_step(_: HWND, _: u32, _: usize, _: u32) {
    let done = SCROLLING.with_borrow_mut(|s| {
        let Some((_, core, screens)) = s else {
            return false;
        };
        *screens += 1;
        {
            // SAFETY: a script run on a live web view, its result not awaited.
            let _ = unsafe {
                core.ExecuteScript(
                    w!("window.scrollBy(0, Math.round(innerHeight * 0.8))"),
                    None::<&webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2ExecuteScriptCompletedHandler>,
                )
            };
        }
        *screens >= SCROLL_SCREENS
    });
    if done {
        stop_scrolling();
    }
}

/// Start the proxy and the environment that routes every connection through it, loopback
/// included (External behavior: `--proxy-bypass-list=<-loopback>`). The page is never shown,
/// so it gets no GPU process: about 70 MB less while a revisit is open (check C3).
pub(super) fn start(setup: &RevisitSetup, owner: HWND) -> anyhow::Result<RevisitEnv> {
    let proxy = Proxy::start(Arc::clone(&setup.policy))?;
    // No occlusion tracking: the window is off every screen, and a page shown in it must still
    // take input (NOISE-28).
    let arguments = format!(
        "{} --mute-audio --disable-gpu --disable-features=CalculateNativeWinOcclusion --proxy-server=http://127.0.0.1:{} --proxy-bypass-list=<-loopback>",
        super::BROWSER_ARGUMENTS,
        proxy.port()
    );
    let environment = super::environment(&setup.profile, &arguments)?;
    Ok(RevisitEnv {
        environment,
        window: offscreen_window(owner)?,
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
pub(super) fn add_companion(core: &ICoreWebView2, setup: &RevisitSetup) -> anyhow::Result<()> {
    let Some((_, generation)) = browser_core::companion::current(&setup.adblock) else {
        anyhow::bail!("no companion generation to add");
    };
    let dir = revisit_copy(&generation, setup)?;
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

/// The revisit environment's copy of a companion generation, beside its profile, carrying the
/// revisit secret in `noise.json` (NOISE-25). A copy of another generation is removed.
fn revisit_copy(generation: &Path, setup: &RevisitSetup) -> anyhow::Result<PathBuf> {
    let root = setup.profile.with_file_name("Companion-revisit");
    let name = generation
        .file_name()
        .ok_or_else(|| anyhow::anyhow!("a companion generation without a name"))?;
    let dir = root.join(name);
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            if entry.file_name() != name {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
    if !dir.exists() {
        let partial = root.join(format!("{}.partial", name.to_string_lossy()));
        let _ = std::fs::remove_dir_all(&partial);
        copy_dir(generation, &partial)?;
        std::fs::rename(&partial, &dir)?;
    }
    let path = dir.join(browser_core::noise::CHANNEL_FILE);
    match &setup.channel {
        Some(json) => browser_core::store::atomic_write(&path, json.as_bytes())?,
        None => {
            let _ = std::fs::remove_file(&path);
        }
    }
    Ok(dir)
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else if entry.file_name() != browser_core::noise::CHANNEL_FILE {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Removes WebRTC from every document of a revisit page, frames included, before the page's
/// own scripts run: its STUN packets are UDP, which the proxy never carries, so they could
/// reach a local address (NOISE-20). WebView2 ignores Chromium's WebRTC IP-handling switch.
const NO_WEBRTC: &str = "(() => { for (const k of ['RTCPeerConnection', 'webkitRTCPeerConnection', \
    'RTCDataChannel', 'RTCIceCandidate', 'RTCSessionDescription', 'RTCRtpSender', 'RTCRtpReceiver', \
    'RTCRtpTransceiver', 'RTCIceTransport', 'RTCDtlsTransport', 'RTCSctpTransport']) \
    { try { delete window[k]; } catch (e) {} } })();";

/// Install [`NO_WEBRTC`]; returns once it will run in the next document.
pub(super) fn no_webrtc(core: &ICoreWebView2) -> anyhow::Result<()> {
    let (tx, rx) = mpsc::channel();
    // SAFETY: as in `copy_cookies`.
    unsafe {
        core.AddScriptToExecuteOnDocumentCreated(
            &HSTRING::from(NO_WEBRTC),
            &webview2_com::AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(
                move |result, _| {
                    let _ = tx.send(result);
                    Ok(())
                },
            )),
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
        // Every frame's requests, not only the top document's.
        core.cast::<webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_22>()?
            .AddWebResourceRequestedFilterWithRequestSourceKinds(
                w!("*"),
                webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_DOCUMENT,
            )?;
        core.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(|_, args| {
                let Some(args) = args else { return Ok(()) };
                let request = args.Request()?;
                let mut uri = PWSTR::null();
                request.Uri(&mut uri)?;
                let url = take_pwstr(uri);
                let mut context = webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
                args.ResourceContext(&mut context)?;
                // Nobody sees or hears the page, and an ad's link is in it whether or not its
                // picture loads: no images, video, audio or fonts (check C3, at most +400 MB).
                use webview2_com::Microsoft::Web::WebView2::Win32::{
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE,
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA,
                };
                let unseen = [
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE,
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA,
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT,
                ]
                .contains(&context);
                if unseen || !(url.starts_with("http://") || url.starts_with("https://")) {
                    request.SetUri(&HSTRING::from(browser_core::adblock::BLOCKED_URI))?;
                }
                Ok(())
            })),
            &mut token,
        )?;
    }
    Ok(())
}

/// The main profile's cookie store, from the first tab.
#[derive(Clone)]
pub struct CookieAccess {
    manager: webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2CookieManager,
}

impl std::fmt::Debug for CookieAccess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CookieAccess").finish_non_exhaustive()
    }
}

impl CookieAccess {
    /// The main profile's cookie manager; revisits and clicks copy cookies through it.
    pub fn manager(
        &self,
    ) -> &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2CookieManager {
        &self.manager
    }
}

/// Set by the engine when it creates the first tab.
pub type SharedCookies = std::rc::Rc<std::cell::RefCell<Option<CookieAccess>>>;

/// The cookie manager of a live web view.
pub fn cookie_access(
    core: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2,
) -> Option<CookieAccess> {
    // SAFETY: an interface query and a property read on a live web view.
    let manager = unsafe {
        core.cast::<webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_2>()
            .and_then(|c| c.CookieManager())
    };
    manager
        .map(|manager| CookieAccess { manager })
        .inspect_err(|e| tracing::error!("no cookie access for revisits: {e}"))
        .ok()
}
