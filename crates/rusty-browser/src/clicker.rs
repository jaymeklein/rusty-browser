//! Ad clicks sent from the shell with the browser's cookies (NOISE-05, NOISE-08, NOISE-09,
//! NOISE-18). Nothing is rendered: each hop reads the cookies WebView2 holds for its address,
//! makes one `GET` on a short-lived thread, and stores the cookies the response sets back into
//! WebView2. Redirects are followed here, one hop at a time, so every address is checked.

use std::cell::RefCell;
use std::io::Read;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use browser_core::noise::{self, ClickError};
use browser_core::{AppEvent, JobResult};
use ureq::config::Config;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};
use webview2_com::GetCookiesCompletedHandler;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_COOKIE_SAME_SITE_KIND_LAX, COREWEBVIEW2_COOKIE_SAME_SITE_KIND_NONE,
    COREWEBVIEW2_COOKIE_SAME_SITE_KIND_STRICT, ICoreWebView2, ICoreWebView2_2,
    ICoreWebView2CookieManager, ICoreWebView2Settings2,
};
use windows_core::{HSTRING, Interface, PWSTR};

use crate::events::{EventSink, Msg};

/// The most body read from one response (NOISE-05).
const BODY_MAX: u64 = 256 * 1024;
/// A request that takes longer has failed (NOISE-18).
const TIMEOUT: Duration = Duration::from_secs(20);
/// The resolver's refusal, told apart from other I/O errors.
const LOCAL: &str = "rusty-noise: local address";

/// The cookie store and User-Agent of the browser, from the first tab.
#[derive(Clone)]
pub struct CookieAccess {
    manager: ICoreWebView2CookieManager,
    user_agent: String,
}

impl std::fmt::Debug for CookieAccess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CookieAccess")
            .field("user_agent", &self.user_agent)
            .finish_non_exhaustive()
    }
}

impl CookieAccess {
    /// The main profile's cookie manager; revisits copy cookies through it (NOISE-13).
    pub fn manager(&self) -> &ICoreWebView2CookieManager {
        &self.manager
    }
}

/// Set by the engine when it creates the first tab; read by the clicker.
pub type SharedCookies = Rc<RefCell<Option<CookieAccess>>>;

/// The cookie manager and User-Agent of a live web view.
pub fn cookie_access(core: &ICoreWebView2) -> Option<CookieAccess> {
    let access = (|| -> windows_core::Result<CookieAccess> {
        // SAFETY: interface queries and property reads on a live web view; take_pwstr frees
        // the returned string.
        unsafe {
            let manager = core.cast::<ICoreWebView2_2>()?.CookieManager()?;
            let settings = core.Settings()?.cast::<ICoreWebView2Settings2>()?;
            let mut agent = PWSTR::null();
            settings.UserAgent(&mut agent)?;
            Ok(CookieAccess {
                manager,
                user_agent: webview2_com::take_pwstr(agent),
            })
        }
    })();
    access
        .inspect_err(|e| tracing::error!("no cookie access for ad clicks: {e}"))
        .ok()
}

/// One response, as far as a click needs it.
#[derive(Debug)]
pub struct Response {
    status: u16,
    location: Option<String>,
    set_cookies: Vec<String>,
}

/// A hop's result, posted back to the UI thread.
#[derive(Debug)]
pub struct ClickStep {
    id: u64,
    url: String,
    hop: u8,
    result: Result<Response, ClickError>,
}

/// Wraps the system resolver: a name that resolves to any local address is refused (NOISE-08).
#[derive(Debug, Default)]
struct PublicOnly(DefaultResolver);

impl Resolver for PublicOnly {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let addrs = self.0.resolve(uri, config, timeout)?;
        if addrs.iter().any(|a| noise::local_ip(a.ip())) {
            return Err(ureq::Error::Io(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                LOCAL,
            )));
        }
        Ok(addrs)
    }
}

/// Whether `url`'s host resolves, and only to public addresses, as the clicker's resolver
/// sees it; run off the UI thread before a revisit (design R8).
pub fn resolves_public(url: &str) -> bool {
    let Ok(uri) = url.parse::<ureq::http::Uri>() else {
        return false;
    };
    let config = ureq::Agent::config_builder().build();
    // On its own thread, so the system resolver's own timeout bounds it.
    PublicOnly::default()
        .resolve(&uri, &config, NextTimeout::default())
        .is_ok()
}

/// Runs one click at a time; the controller never starts a second while one is in flight.
pub struct Clicker {
    cookies: SharedCookies,
    sink: EventSink,
    stop: Arc<AtomicBool>,
    agent: ureq::Agent,
}

impl std::fmt::Debug for Clicker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Clicker").finish_non_exhaustive()
    }
}

impl Clicker {
    /// The browser's clicker: names that resolve to a local address are refused (NOISE-08).
    pub fn new(cookies: SharedCookies, sink: EventSink) -> Self {
        Self::with_resolver(cookies, sink, PublicOnly::default())
    }

    /// A clicker that resolves names with `resolver`; tests point a name at their own server.
    pub fn with_resolver(cookies: SharedCookies, sink: EventSink, resolver: impl Resolver) -> Self {
        let config = ureq::Agent::config_builder()
            // Redirects are followed by `step`, so each one is checked (design R7).
            .max_redirects(0)
            // No proxy from the environment, so the resolver sees every name (design R7).
            .proxy(None)
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
            .save_redirect_history(false)
            .user_agent(ureq::config::AutoHeaderValue::None)
            .build();
        let agent = ureq::Agent::with_parts(config, DefaultConnector::default(), resolver);
        Self {
            cookies,
            sink,
            stop: Arc::new(AtomicBool::new(false)),
            agent,
        }
    }

    pub fn click(&mut self, id: u64, url: String) {
        self.stop.store(false, Ordering::SeqCst);
        self.hop(id, url, 0);
    }

    /// End the click in flight before its next request (NOISE-09).
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    fn finish(&self, id: u64, result: Result<(), ClickError>) {
        self.sink
            .core(AppEvent::Job(JobResult::Clicked { id, result }));
    }

    /// Read the cookies for `url`, then request it on a worker thread.
    fn hop(&self, id: u64, url: String, hop: u8) {
        if self.stop.load(Ordering::SeqCst) {
            return self.finish(id, Err(ClickError::Stopped));
        }
        if !noise::click_url_ok(&url) {
            return self.finish(id, Err(ClickError::Local));
        }
        let Some(access) = self.cookies.borrow().clone() else {
            return self.finish(id, Err(ClickError::Failed("no web view yet".into())));
        };
        let sink = self.sink.clone();
        let agent = self.agent.clone();
        let stop = Arc::clone(&self.stop);
        let user_agent = access.user_agent.clone();
        let target = url.clone();
        let handler = GetCookiesCompletedHandler::create(Box::new(move |_, list| {
            let mut pairs = Vec::new();
            if let Some(list) = list {
                let mut count = 0;
                // SAFETY: reads from the cookie list WebView2 handed to this callback.
                unsafe {
                    list.Count(&mut count)?;
                    for i in 0..count {
                        let cookie = list.GetValueAtIndex(i)?;
                        let (mut name, mut value) = (PWSTR::null(), PWSTR::null());
                        cookie.Name(&mut name)?;
                        cookie.Value(&mut value)?;
                        pairs.push(format!(
                            "{}={}",
                            webview2_com::take_pwstr(name),
                            webview2_com::take_pwstr(value)
                        ));
                    }
                }
            }
            let header = pairs.join("; ");
            std::thread::spawn(move || {
                let result = if stop.load(Ordering::SeqCst) {
                    Err(ClickError::Stopped)
                } else {
                    fetch(&agent, &target, &header, &user_agent)
                };
                sink.send(Msg::Click(ClickStep {
                    id,
                    url: target,
                    hop,
                    result,
                }));
            });
            Ok(())
        }));
        // SAFETY: an async call on the live cookie manager; the handler runs on this thread.
        if let Err(e) = unsafe {
            access
                .manager
                .GetCookies(&HSTRING::from(url.as_str()), &handler)
        } {
            self.finish(id, Err(ClickError::Failed(format!("cookies: {e}"))));
        }
    }

    /// A hop came back: store its cookies, then follow its redirect or end the click.
    pub fn step(&mut self, step: ClickStep) {
        let ClickStep {
            id,
            url,
            hop,
            result,
        } = step;
        let response = match result {
            Ok(r) => r,
            Err(e) => return self.finish(id, Err(e)),
        };
        if let Some(access) = self.cookies.borrow().as_ref() {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64());
            for header in &response.set_cookies {
                if let Some(cookie) = noise::parse_set_cookie(header, &url, now) {
                    store(&access.manager, &cookie);
                }
            }
        }
        if (300..400).contains(&response.status) {
            if let Some(next) = response
                .location
                .and_then(|l| url::Url::parse(&url).ok()?.join(&l).ok())
            {
                if hop >= noise::MAX_HOPS {
                    // Ten redirects followed: the click has reached the ad network.
                    return self.finish(id, Ok(()));
                }
                return self.hop(id, next.to_string(), hop + 1);
            }
        }
        if response.status >= 400 {
            return self.finish(
                id,
                Err(ClickError::Failed(format!("HTTP {}", response.status))),
            );
        }
        self.finish(id, Ok(()));
    }
}

/// One request with the browser's cookies and User-Agent; at most `BODY_MAX` of the body is read.
fn fetch(
    agent: &ureq::Agent,
    url: &str,
    cookies: &str,
    user_agent: &str,
) -> Result<Response, ClickError> {
    let mut request = agent.get(url).header("User-Agent", user_agent);
    if !cookies.is_empty() {
        request = request.header("Cookie", cookies);
    }
    match request.call() {
        Ok(mut response) => {
            let header = |name: &str| {
                response
                    .headers()
                    .get_all(name)
                    .iter()
                    .filter_map(|v| v.to_str().ok().map(str::to_owned))
                    .collect::<Vec<_>>()
            };
            let location = header("location").into_iter().next();
            let set_cookies = header("set-cookie");
            let status = response.status().as_u16();
            let _ = std::io::copy(
                &mut response.body_mut().as_reader().take(BODY_MAX),
                &mut std::io::sink(),
            );
            Ok(Response {
                status,
                location,
                set_cookies,
            })
        }
        Err(ureq::Error::Io(e)) if e.to_string().contains(LOCAL) => Err(ClickError::Local),
        Err(e) => Err(ClickError::Failed(e.to_string())),
    }
}

/// Put one cookie into WebView2's store.
fn store(manager: &ICoreWebView2CookieManager, cookie: &noise::Cookie) {
    // SAFETY: plain calls on the live cookie manager and the cookie it just made.
    let result = unsafe {
        (|| {
            let c = manager.CreateCookie(
                &HSTRING::from(cookie.name.as_str()),
                &HSTRING::from(cookie.value.as_str()),
                &HSTRING::from(cookie.domain.as_str()),
                &HSTRING::from(cookie.path.as_str()),
            )?;
            if let Some(expires) = cookie.expires {
                c.SetExpires(expires)?;
            }
            c.SetIsSecure(cookie.secure)?;
            c.SetIsHttpOnly(cookie.http_only)?;
            match cookie.same_site.as_deref() {
                Some("strict") => c.SetSameSite(COREWEBVIEW2_COOKIE_SAME_SITE_KIND_STRICT)?,
                Some("none") => c.SetSameSite(COREWEBVIEW2_COOKIE_SAME_SITE_KIND_NONE)?,
                Some("lax") => c.SetSameSite(COREWEBVIEW2_COOKIE_SAME_SITE_KIND_LAX)?,
                _ => {}
            }
            manager.AddOrUpdateCookie(&c)
        })()
    };
    if let Err(e) = result {
        tracing::warn!("storing a cookie from an ad click failed: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_08_a_name_that_resolves_to_a_local_address_is_refused_before_connecting() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let config = ureq::Agent::config_builder().proxy(None).build();
        let agent =
            ureq::Agent::with_parts(config, DefaultConnector::default(), PublicOnly::default());
        listener.set_nonblocking(true).expect("nonblocking");
        assert_eq!(
            fetch(&agent, &format!("http://localhost:{port}/"), "", "ua").err(),
            Some(ClickError::Local)
        );
        assert!(listener.accept().is_err(), "nothing connected");
    }

    #[test]
    fn noise_13_a_revisit_page_whose_name_resolves_locally_is_not_public() {
        assert!(!resolves_public("http://localhost:8080/"));
        assert!(!resolves_public("http://127.0.0.1/"));
        assert!(!resolves_public("not a url"));
    }
}
