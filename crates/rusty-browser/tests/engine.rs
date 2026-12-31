//! End-to-end tests against the real WebView2 engine, in a hidden window (`harness = false`).
//!
//! Each scenario prints `test <REQ-ID> <name> ... ok` or `... FAILED`, and the process exits
//! non-zero when any scenario failed.

#[cfg(windows)]
fn main() {
    windows_only::run();
}

#[cfg(not(windows))]
fn main() {
    println!("engine tests need Windows and WebView2");
}

#[cfg(windows)]
mod windows_only {
    use std::path::Path;
    use std::sync::mpsc::{self, Receiver};
    use std::time::{Duration, Instant};

    use browser_core::internal::Page;
    use browser_core::ipc;
    use browser_core::{AppEvent, Engine, EngineEvent, ViewId, ViewKind};
    use rusty_browser::engine::{self, WebEngine};
    use rusty_browser::events::{EventSink, Msg};
    use rusty_browser::pages;
    use rusty_browser::win;
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Environment7;
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
    };
    use windows_core::{Interface, PWSTR};

    type Outcome = Result<(), String>;
    type Scenario = (&'static str, fn() -> Outcome);

    pub fn run() {
        // SAFETY: COM/OLE for this test thread, balanced below.
        unsafe { OleInitialize(None).expect("OleInitialize") };
        let scenarios: [Scenario; 36] = [
            (
                "NOISE-10 NOISE-11 NOISE-12 NOISE-21 the Ad Vault page shows the totals, the queues waiting to be clicked and to revisit, the three maps and the ads, and sends Clear",
                noise_10,
            ),
            (
                "NOISE-13 NOISE-14 a revisit view is hidden and muted, has no tab, and its hidden ads are still collected, also by a revisit right after it",
                noise_13,
            ),
            (
                "NOISE-23 NOISE-24 the shield widget opens under the shield, asks for its data, shows the counters, domains, noise status and lists, and sends its switches and links",
                noise_23,
            ),
            (
                "NOISE-22 NOISE-26 the engine reports a page's blocked requests by host and how many were frames, the old page's before the next one starts",
                noise_22,
            ),
            (
                "NOISE-13 NOISE-15 NOISE-19 NOISE-20 a revisit loads the ads a tab blocks, with the user's cookies in and out, brings back no cookie the user has since lost, keeps them after the first tab closes, and reaches no local address by fetch, image, frame, WebSocket, WebRTC, redirect or a name that resolves local, while a tab still does",
                noise_19,
            ),
            (
                "NOISE-25 a revisit reads the advertiser's link inside an ad frame and sends it with the frame's address, while a tab, which blocks the frame and loads an allowed one with a cross-site link, sends nothing",
                noise_25,
            ),
            (
                "NOISE-17 the settings page shows the ad noise settings and sends each change at once",
                noise_17,
            ),
            (
                "NOISE-28 a revisit clicks the ad in its frame with a real mouse click, and what it opens in a new window loads in the revisit, from that frame",
                noise_28,
            ),
            (
                "NOISE-28 a revisit clicks an ad whose link sits in a same-origin frame the ad network wrote, not in the page itself",
                noise_28_friendly_frame,
            ),
            (
                "NOISE-05 a click is a real navigation from the ad's page: it carries the page as referrer and the user's cookies, follows the redirect to the advertiser, and the cookies it was given are the user's afterwards",
                noise_05,
            ),
            (
                "NOISE-01 NOISE-02 an ad in a frame counts for the top-level page, and a link that arrives after the slot is hidden is still collected, once",
                noise_01_frames,
            ),
            (
                "NOISE-01 NOISE-04 an ad behind a hidden element reaches the vault through the companion and the secret channel; a forged post does not",
                noise_01,
            ),
            (
                "ADN-07 ADN-05 an upgrade added in place loads the new version and keeps the extension's stored data",
                adn_07,
            ),
            (
                "ADN-01 ADN-02 a pinned MV2 release zip, checksum-checked, loads with its key's ID and opens its popup page",
                adn_01,
            ),
            (
                "MEM-01 tab views share one environment and one browser process",
                mem_01,
            ),
            (
                "SESS-01 the profile folder holds browsing data and survives engine shutdown",
                sess_01,
            ),
            (
                "FLT-05 FLT-04 a downloaded hosts list blocks its hosts in the engine",
                flt_05,
            ),
            (
                "FLT-16 a blocked script with a stand-in gets the stand-in, not the server",
                flt_16,
            ),
            (
                "FLT-17 FLT-19 ADB-02 the companion runs scriptlets first in every frame and hides, leaving no trace",
                flt_17,
            ),
            (
                "FLT-18 FLT-20 generic hiding covers every host and later elements, except exceptions and paused hosts",
                flt_18,
            ),
            (
                "FLT-01 FLT-03 FLT-02 FLT-06 FLT-07 FLT-10 FLT-11 ADN-06 the settings page shows each list, the AdNauseam note, and sends its changes",
                flt_01,
            ),
            (
                "NAV-09 NAV-07 NAV-06 the engine reports URL, load and history changes, and goes back",
                nav_09,
            ),
            (
                "TAB-07 a page's window.open is reported as a new-window request, not a window",
                tab_07,
            ),
            (
                "MEM-03 MEM-07 a hidden view suspends in the engine and resumes when shown",
                mem_03,
            ),
            (
                "NAV-10 SEC-01 an internal page loads and its commands carry its exact origin",
                nav_10,
            ),
            (
                "SEC-02 internal pages arrive with the frame-ancestors policy",
                sec_02,
            ),
            (
                "SEC-01 a website's command carries the website's own URL, so it is refused",
                sec_01,
            ),
            (
                "HIST-04 HIST-06 the history page renders the rows and the message the browser sends",
                hist_04,
            ),
            (
                "MEM-08 MEM-09 the settings page shows the times, sends edits and shows the error",
                mem_08,
            ),
            (
                "BOOK-04 BOOK-05 the bookmarks page lists, deletes and shows its empty message",
                book_04,
            ),
            (
                "EXTM-01 EXTM-02 ADN-04 the extensions page lists rows, AdNauseam without Remove, shows its empty message and sends switch and remove",
                extm_01,
            ),
            (
                "EXTM-03 EXTP-02 EXTP-03 a switched-off extension stays off after a restart; its popup sizes to content and closes on deactivation",
                extm_03,
            ),
            (
                "SESS-02 a persistent cookie is sent again after the browser restarts",
                sess_02,
            ),
            (
                "ADB-01 blocked requests fail as network errors without reaching the server",
                adb_01,
            ),
            (
                "EXT-08 EXT-11 EXT-12 EXT-14 a verified package loads with its store ID, runs in open tabs, updates in place, and a broken folder is refused",
                ext_08,
            ),
            (
                "EXT-12 EXT-14 a refused update puts the previous version back in the engine, still disabled",
                ext_12_refused_update,
            ),
        ];
        let online: &[Scenario] = &[
            (
                "ADN-01 C2 adnauseam: the real pinned release downloads from GitHub, matches its checksum and runs",
                adn_online,
            ),
            (
                "ADB-01 ADB-02 ADB-03 superadblocktest.com scores higher with EasyList and EasyPrivacy than without",
                adb_online,
            ),
            (
                "EXT-04 EXT-08 C2 uBlock Origin Lite installs from the real Chrome Web Store with its store ID",
                c2_online,
            ),
            (
                "FLT-17 FLT-18 C2 with the default lists and the companion, testyourbrowser.com and adblockbench.com see ads and bait hidden and blocked, and YouTube plays no ad on a loaded or clicked video (weather.com's ad-blocker message is printed)",
                flt_online,
            ),
        ];
        let wants_online = std::env::args().any(|a| a == "--online");
        let extra = if wants_online { online } else { &[] };
        let mut failed = 0;
        // `--only=<text>` runs just the scenarios whose name contains the text.
        let only: Option<String> =
            std::env::args().find_map(|a| a.strip_prefix("--only=").map(str::to_owned));
        for &(name, scenario) in scenarios.iter().chain(extra) {
            if only.as_deref().is_some_and(|o| !name.contains(o)) {
                continue;
            }
            match scenario() {
                Ok(()) => println!("test {name} ... ok"),
                Err(why) => {
                    failed += 1;
                    println!("test {name} ... FAILED\n    {why}");
                }
            }
        }
        // SAFETY: matches OleInitialize; every COM object above has been dropped.
        unsafe { OleUninitialize() };
        println!(
            "\ntest result: {}. {} failed",
            if failed == 0 { "ok" } else { "FAILED" },
            failed
        );
        if failed > 0 {
            std::process::exit(1);
        }
    }

    fn engine_in(profile: &Path) -> Result<WebEngine, String> {
        Ok(engine_with_events(profile)?.0)
    }

    fn engine_with_events(profile: &Path) -> Result<(WebEngine, Receiver<Msg>), String> {
        let (tx, rx) = mpsc::channel();
        let controls = win::create_main_window(tx.clone()).map_err(|e| e.to_string())?;
        let environment = engine::create_muted_environment(profile).map_err(|e| e.to_string())?;
        let mut engine = WebEngine::new(
            environment,
            controls.main,
            EventSink::new(tx, controls.main),
        );
        engine.set_bounds(win::content_rect(&controls));
        Ok((engine, rx))
    }

    /// Pump window messages until an engine event for `view` satisfies `want`, or 20 s pass.
    fn wait_for(
        rx: &Receiver<Msg>,
        view: ViewId,
        what: &str,
        want: impl Fn(&EngineEvent) -> bool,
    ) -> Result<EngineEvent, String> {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut seen = Vec::new();
        while Instant::now() < deadline {
            while let Ok(msg) = rx.try_recv() {
                if let Msg::Core(AppEvent::Engine(v, event)) = msg
                    && v == view
                {
                    if want(&event) {
                        return Ok(event);
                    }
                    seen.push(event);
                }
            }
            let mut msg = MSG::default();
            // SAFETY: the standard message pump on this thread with a valid out-pointer.
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Err(format!("timed out waiting for {what}; saw {seen:?}"))
    }

    /// A local HTTP server on 127.0.0.1 that answers every path with a small page whose title
    /// is the path and whose body is `body`. Returns the base URL; it runs until the process ends.
    fn serve(body: &'static str) -> Result<String, String> {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let base = format!(
            "http://{}",
            listener.local_addr().map_err(|e| e.to_string())?
        );
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut stream = stream;
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]);
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_owned();
                let html = format!("<!doctype html><title>{path}</title>{body}");
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                    html.len()
                );
            }
        });
        Ok(base)
    }

    fn nav_09() -> Outcome {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (mut engine, rx) = engine_with_events(dir.path())?;
        let view = ViewId(1);
        let base = serve("page")?;
        let first = format!("{base}/first");
        let second = format!("{base}/second");
        engine.create(view, ViewKind::Tab, &first);
        wait_for(&rx, view, "first load", |e| {
            matches!(e, EngineEvent::LoadFinished { ok: true })
        })?;
        engine.navigate(view, &second);
        wait_for(&rx, view, "load start", |e| *e == EngineEvent::LoadStarted)?;
        wait_for(&rx, view, "second URL", |e| {
            *e == EngineEvent::UrlChanged(second.clone())
        })?;
        wait_for(&rx, view, "can go back", |e| {
            matches!(
                e,
                EngineEvent::HistoryChanged {
                    can_back: true,
                    can_fwd: false
                }
            )
        })?;
        engine.back(view);
        wait_for(&rx, view, "first URL again", |e| {
            *e == EngineEvent::UrlChanged(first.clone())
        })?;
        wait_for(&rx, view, "can go forward", |e| {
            matches!(e, EngineEvent::HistoryChanged { can_fwd: true, .. })
        })?;
        Ok(())
    }

    /// Pump messages until `done` holds, or 20 s pass.
    fn pump_until(what: &str, done: impl Fn() -> bool) -> Outcome {
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            if done() {
                return Ok(());
            }
            let mut msg = MSG::default();
            // SAFETY: the standard message pump on this thread with a valid out-pointer.
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Err(format!("timed out waiting for {what}"))
    }

    fn mem_03() -> Outcome {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (mut engine, rx) = engine_with_events(dir.path())?;
        let base = serve("page")?;
        let view = ViewId(1);
        engine.create(view, ViewKind::Tab, &format!("{base}/a"));
        wait_for(&rx, view, "load", |e| {
            matches!(e, EngineEvent::LoadFinished { ok: true })
        })?;
        engine.set_visible(view, false);
        engine.suspend(view);
        let engine = std::cell::RefCell::new(engine);
        pump_until("suspended", || {
            engine.borrow().is_suspended(view) == Some(true)
        })?;
        let mut engine = engine.into_inner();
        engine.resume(view);
        engine.set_visible(view, true);
        if engine.is_suspended(view) != Some(false) {
            return Err("the view is still suspended after resume".into());
        }
        Ok(())
    }

    /// Pump messages until a command arrives from `view`, or 20 s pass.
    fn wait_ipc(rx: &Receiver<Msg>, view: ViewId, what: &str) -> Result<(String, String), String> {
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            while let Ok(msg) = rx.try_recv() {
                if let Msg::Core(AppEvent::Ipc {
                    view: v,
                    source,
                    body,
                }) = msg
                    && v == view
                {
                    return Ok((source, body));
                }
            }
            let mut msg = MSG::default();
            // SAFETY: the standard message pump on this thread with a valid out-pointer.
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Err(format!("timed out waiting for {what}"))
    }

    fn nav_10() -> Outcome {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (mut engine, rx) = engine_with_events(dir.path())?;
        let view = ViewId(1);
        engine.create(view, ViewKind::Tab, &Page::History.serve_url());
        let (source, body) = wait_ipc(&rx, view, "the history page's first query")?;
        if !ipc::authorize(&source)
            || !source.starts_with("https://rusty-internal.localhost/history")
        {
            return Err(format!("unexpected source {source}"));
        }
        if body != r#"{"cmd":"queryHistory","text":""}"# {
            return Err(format!("unexpected command {body}"));
        }
        Ok(())
    }

    fn sec_02() -> Outcome {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (mut engine, rx) = engine_with_events(dir.path())?;
        let view = ViewId(1);
        engine.create(view, ViewKind::Tab, &Page::History.serve_url());
        wait_ipc(&rx, view, "the page to load")?;
        engine.eval(
            view,
            "fetch('/history').then(r => window.ipc.postMessage(String(r.headers.get('content-security-policy'))))",
        );
        let (_, policy) = wait_ipc(&rx, view, "the policy header")?;
        if policy != pages::CSP {
            return Err(format!("served policy was {policy:?}"));
        }
        Ok(())
    }

    fn hist_04() -> Outcome {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (mut engine, rx) = engine_with_events(dir.path())?;
        let view = ViewId(1);
        engine.create(view, ViewKind::Tab, &Page::History.serve_url());
        wait_ipc(&rx, view, "the page's first query")?;
        let rows = vec![
            ipc::HistoryRow {
                url: "https://b.example/".into(),
                title: "<b>Bee</b>".into(),
                last_visit: 2,
            },
            ipc::HistoryRow {
                url: "https://a.example/".into(),
                title: String::new(),
                last_visit: 1,
            },
        ];
        engine.eval(
            view,
            &ipc::reply_script(&ipc::Reply::History {
                text: String::new(),
                rows,
                message: None,
            }),
        );
        let probe = "window.ipc.postMessage(JSON.stringify({ rows: [...document.querySelectorAll('#rows a')].map(a => a.textContent), message: document.getElementById('message').hidden }))";
        engine.eval(view, probe);
        let (_, shown) = wait_ipc(&rx, view, "the rendered rows")?;
        if shown != r#"{"rows":["<b>Bee</b>","https://a.example/"],"message":true}"# {
            return Err(format!("the page showed {shown}"));
        }
        engine.eval(
            view,
            &ipc::reply_script(&ipc::Reply::History {
                text: String::new(),
                rows: vec![],
                message: Some("No history yet".into()),
            }),
        );
        engine.eval(view, "window.ipc.postMessage(document.getElementById('message').textContent + '|' + document.querySelectorAll('#rows li').length)");
        let (_, shown) = wait_ipc(&rx, view, "the empty message")?;
        if shown != "No history yet|0" {
            return Err(format!("the page showed {shown}"));
        }
        Ok(())
    }

    fn expect(got: String, want: &str) -> Outcome {
        if got == want {
            Ok(())
        } else {
            Err(format!("expected {want}, got {got}"))
        }
    }

    fn mem_08() -> Outcome {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (mut engine, rx) = engine_with_events(dir.path())?;
        let view = ViewId(1);
        engine.create(view, ViewKind::Tab, &Page::Settings.serve_url());
        let (_, first) = wait_ipc(&rx, view, "the settings query")?;
        expect(first, r#"{"cmd":"getSettings"}"#)?;
        let (_, second) = wait_ipc(&rx, view, "the filter lists query")?;
        expect(second, r#"{"cmd":"listFilters"}"#)?;
        wait_ipc(&rx, view, "the ad noise query")?;
        let reply = ipc::Reply::Settings {
            suspend: 7,
            discard: 20,
            error: Some("Enter a number of minutes from 0 to 1440 (0 = never)".into()),
            saved: false,
        };
        engine.eval(view, &ipc::reply_script(&reply));
        engine.eval(
            view,
            "window.ipc.postMessage([suspend.value, discard.value, result.textContent].join('|'))",
        );
        let (_, shown) = wait_ipc(&rx, view, "the shown settings")?;
        expect(
            shown,
            "7|20|Enter a number of minutes from 0 to 1440 (0 = never)",
        )?;
        engine.eval(
            view,
            "suspend.value = 'abc'; document.getElementById('form').requestSubmit()",
        );
        let (_, sent) = wait_ipc(&rx, view, "the save command")?;
        expect(
            sent,
            r#"{"cmd":"saveSettings","suspend":"abc","discard":"20"}"#,
        )
    }

    fn noise_17() -> Outcome {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (mut engine, rx) = engine_with_events(dir.path())?;
        let view = ViewId(1);
        engine.create(view, ViewKind::Tab, &Page::Settings.serve_url());
        wait_ipc(&rx, view, "the settings query")?;
        wait_ipc(&rx, view, "the filter lists query")?;
        let (_, query) = wait_ipc(&rx, view, "the ad noise query")?;
        expect(query, r#"{"cmd":"getNoise"}"#)?;
        let settings = browser_core::noise::NoiseSettings {
            never_click: vec!["news.example".into(), "shop.example".into()],
            ..Default::default()
        };
        engine.eval(
            view,
            &ipc::reply_script(&ipc::Reply::Noise {
                settings,
                error: Some("Seconds between clicks must be between 5 and 3600".into()),
            }),
        );
        engine.eval(
            view,
            "window.ipc.postMessage([...document.querySelectorAll('#noise [data-key]')].map(i => i.dataset.key + '=' + (i.type === 'checkbox' ? i.checked : i.value.replace(/\\n/g, ','))).concat(document.getElementById('noise-result').textContent).join('|'))",
        );
        let (_, shown) = wait_ipc(&rx, view, "the shown ad noise settings")?;
        expect(
            shown,
            "click=true|interval=30|share=100|never=news.example,shop.example|revisit=true|days=1|revisitSecs=60|revisitPage=latest|idle=false\
             |Seconds between clicks must be between 5 and 3600",
        )?;
        engine.eval(
            view,
            "const i = document.getElementById('noise-interval'); i.value = '45'; i.dispatchEvent(new Event('change', { bubbles: true }))",
        );
        let (_, sent) = wait_ipc(&rx, view, "the interval change")?;
        expect(sent, r#"{"cmd":"setNoise","key":"interval","value":"45"}"#)?;
        engine.eval(view, "document.getElementById('noise-idle').click()");
        let (_, sent) = wait_ipc(&rx, view, "the idle change")?;
        expect(sent, r#"{"cmd":"setNoise","key":"idle","value":"true"}"#)?;
        engine.eval(
            view,
            "const p = document.getElementById('noise-revisit-page'); p.value = 'home'; p.dispatchEvent(new Event('change', { bubbles: true }))",
        );
        let (_, sent) = wait_ipc(&rx, view, "the revisit page change")?;
        expect(
            sent,
            r#"{"cmd":"setNoise","key":"revisitPage","value":"home"}"#,
        )
    }

    fn noise_10() -> Outcome {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (mut engine, rx) = engine_with_events(dir.path())?;
        let view = ViewId(1);
        engine.create(view, ViewKind::Tab, &Page::Vault.serve_url());
        let (_, query) = wait_ipc(&rx, view, "the vault query")?;
        expect(query, r#"{"cmd":"getVault"}"#)?;
        let row = |link: &str, state: &str, clicked_at: Option<i64>| ipc::VaultRow {
            site: "news.example".into(),
            text: Some("Buy now".into()),
            image: None,
            link: link.into(),
            found_at: 1_700_000_000_000,
            state: state.into(),
            clicked_at,
            landing: clicked_at.map(|_| "shop.example".to_owned()),
        };
        let reply = ipc::Reply::Vault {
            rows: vec![
                row("https://ads.example/2", "skipped: local address", None),
                row("https://ads.example/1", "clicked", Some(1_700_000_060_000)),
            ],
            maps: vec![
                "A <map>\n+--+".into(),
                "B\nMon .".into(),
                "C\nnews.example".into(),
            ],
            clicked: 1,
            sites: 1,
            waiting: vec![row("https://ads.example/3", "waiting", None)],
            next_click_at: Some(1_700_000_090_000),
            due: vec![ipc::DueRow {
                site: "shop.example".into(),
                page: "https://shop.example/".into(),
                due_at: 1_700_086_400_000,
            }],
            revisits_on: true,
        };
        engine.eval(view, &ipc::reply_script(&reply));
        engine.eval(
            view,
            "const q = (id) => document.getElementById(id); window.ipc.postMessage([q('next-click').textContent.replace(/Next click .+/, 'Next click <time>'), ...[...q('waiting').children, ...q('due').children].map(li => [...li.children].filter(c => c.className !== 'time').map(c => c.textContent).join(' / ')), q('revisits-off').hidden].join('|'))",
        );
        let (_, queues) = wait_ipc(&rx, view, "the shown queues")?;
        expect(
            queues,
            "Next click <time>|news.example / https://ads.example/3|shop.example / https://shop.example/|true",
        )?;
        engine.eval(
            view,
            "window.ipc.postMessage([totals.textContent, ...[...document.querySelectorAll('pre.map')].map(p => p.textContent), ...[...rows.children].map(li => [...li.children].slice(1).map(c => c.textContent.replace(/^clicked .+?( - [^ ]+)?$/, 'clicked <time>$1')).join(' / '))].join('|'))",
        );
        let (_, shown) = wait_ipc(&rx, view, "the shown vault")?;
        expect(
            shown,
            "1 ad clicked on 1 site|A <map>\n+--+|B\nMon .|C\nnews.example\
             |news.example / Buy now / https://ads.example/2 / skipped: local address\
             |news.example / Buy now / https://ads.example/1 / clicked <time> - shop.example",
        )?;
        engine.eval(view, "document.getElementById('clear').click()");
        let (_, sent) = wait_ipc(&rx, view, "the clear command")?;
        expect(sent, r#"{"cmd":"clearVault"}"#)
    }

    fn flt_01() -> Outcome {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (mut engine, rx) = engine_with_events(dir.path())?;
        let view = ViewId(1);
        engine.create(view, ViewKind::Tab, &Page::Settings.serve_url());
        wait_ipc(&rx, view, "the settings query")?;
        wait_ipc(&rx, view, "the filter lists query")?;
        wait_ipc(&rx, view, "the ad noise query")?;
        let row = |title: &str, rules, updated_at, error: Option<&str>| {
            browser_core::adblock::ListStatus {
                url: format!("https://lists.example/{title}.txt"),
                title: title.to_owned(),
                enabled: title != "Off",
                default: title == "Default",
                rules,
                updated_at,
                error: error.map(str::to_owned),
            }
        };
        let reply = ipc::Reply::FilterLists {
            rows: vec![
                row("Default", Some(5), 1_700_000_000_000, None),
                row("Hosts", Some(1234), 1_700_000_000_000, None),
                row("Broken", None, 0, Some("Download failed: HTTP 404")),
                row("Off", Some(1), 1_700_000_000_000, None),
            ],
            engine_mb: "9.5".into(),
            error: None,
            warning: Some(
                "Filter lists use 9.5 MB; the browser now uses 31.2 MB, over its 30 MB budget"
                    .into(),
            ),
            updating: true,
            adnauseam: Some(browser_core::adnauseam::SETTINGS_NOTE.into()),
        };
        engine.eval(view, &ipc::reply_script(&reply));
        engine.eval(
            view,
            "window.ipc.postMessage([adnauseam.textContent, engine.textContent, warning.textContent, ...[...lists.children].map(li => [...li.children].map(c => c.type === 'checkbox' ? (c.checked ? '[x]' : '[ ]') : c.textContent.replace(/Updated .*/, 'Updated <time>')).join(' / '))].join('|'))",
        );
        let (_, shown) = wait_ipc(&rx, view, "the shown lists")?;
        expect(
            shown,
            "AdNauseam is blocking ads; these lists apply while it is switched off.\
             |Filter engine: 9.5 MB (updating…)\
             |Filter lists use 9.5 MB; the browser now uses 31.2 MB, over its 30 MB budget\
             |[x] / Default / https://lists.example/Default.txt / 5 rules · Updated <time>\
             |[x] / Hosts / https://lists.example/Hosts.txt / 1,234 rules · Updated <time> / Remove\
             |[x] / Broken / https://lists.example/Broken.txt / Not downloaded yet / Download failed: HTTP 404 / Remove\
             |[ ] / Off / https://lists.example/Off.txt / 1 rules · Updated <time> / Remove",
        )?;
        engine.eval(view, "window.ipc.postMessage(String(update.disabled))");
        let (_, disabled) = wait_ipc(&rx, view, "the update button")?;
        expect(disabled, "true")?;
        engine.eval(view, "lists.children[0].querySelector('input').click()");
        let (_, sent) = wait_ipc(&rx, view, "the switch command")?;
        expect(
            sent,
            r#"{"cmd":"setFilterListEnabled","url":"https://lists.example/Default.txt","enabled":false}"#,
        )?;
        engine.eval(view, "lists.children[1].querySelector('button').click()");
        let (_, sent) = wait_ipc(&rx, view, "the remove command")?;
        expect(
            sent,
            r#"{"cmd":"removeFilterList","url":"https://lists.example/Hosts.txt"}"#,
        )?;
        engine.eval(
            view,
            "url.value = 'https://lists.example/new.txt'; document.getElementById('add').requestSubmit()",
        );
        let (_, sent) = wait_ipc(&rx, view, "the add command")?;
        expect(
            sent,
            r#"{"cmd":"addFilterList","url":"https://lists.example/new.txt"}"#,
        )?;
        let refused = ipc::Reply::FilterLists {
            rows: vec![],
            engine_mb: "9.5".into(),
            error: Some("That list is already added".into()),
            warning: None,
            updating: false,
            adnauseam: None,
        };
        engine.eval(view, &ipc::reply_script(&refused));
        engine.eval(
            view,
            "window.ipc.postMessage(added.textContent + '|' + url.value + '|' + adnauseam.textContent)",
        );
        let (_, shown) = wait_ipc(&rx, view, "the refusal")?;
        expect(
            shown,
            "That list is already added|https://lists.example/new.txt|",
        )?;
        engine.eval(view, "update.click()");
        let (_, sent) = wait_ipc(&rx, view, "the update command")?;
        expect(sent, r#"{"cmd":"updateFilterLists"}"#)
    }

    fn book_04() -> Outcome {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (mut engine, rx) = engine_with_events(dir.path())?;
        let view = ViewId(1);
        engine.create(view, ViewKind::Tab, &Page::Bookmarks.serve_url());
        let (_, first) = wait_ipc(&rx, view, "the bookmarks query")?;
        expect(first, r#"{"cmd":"listBookmarks"}"#)?;
        let empty = ipc::Reply::Bookmarks {
            rows: vec![],
            message: Some("No bookmarks yet - use the star in the toolbar".into()),
        };
        engine.eval(view, &ipc::reply_script(&empty));
        engine.eval(
            view,
            "window.ipc.postMessage(message.textContent + '|' + message.hidden)",
        );
        let (_, shown) = wait_ipc(&rx, view, "the empty message")?;
        expect(
            shown,
            "No bookmarks yet - use the star in the toolbar|false",
        )?;
        let rows = vec![
            ipc::BookmarkRow {
                url: "https://new.example/".into(),
                title: "New".into(),
            },
            ipc::BookmarkRow {
                url: "https://old.example/".into(),
                title: "Old".into(),
            },
        ];
        engine.eval(
            view,
            &ipc::reply_script(&ipc::Reply::Bookmarks {
                rows,
                message: None,
            }),
        );
        engine.eval(view, "window.ipc.postMessage([...document.querySelectorAll('#rows a')].map(a => a.textContent + '>' + a.href).join(','))");
        let (_, shown) = wait_ipc(&rx, view, "the rows")?;
        expect(shown, "New>https://new.example/,Old>https://old.example/")?;
        engine.eval(view, "document.querySelector('#rows button').click()");
        let (_, sent) = wait_ipc(&rx, view, "the delete command")?;
        expect(
            sent,
            r#"{"cmd":"removeBookmark","url":"https://new.example/"}"#,
        )
    }

    fn sec_01() -> Outcome {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (mut engine, rx) = engine_with_events(dir.path())?;
        let base = serve(r#"<script>window.ipc.postMessage('{"cmd":"clearHistory"}')</script>"#)?;
        let view = ViewId(1);
        engine.create(view, ViewKind::Tab, &format!("{base}/evil"));
        let (source, _) = wait_ipc(&rx, view, "the website's command")?;
        if source != format!("{base}/evil") || ipc::authorize(&source) {
            return Err(format!("the website's command claimed source {source}"));
        }
        Ok(())
    }

    fn tab_07() -> Outcome {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (mut engine, rx) = engine_with_events(dir.path())?;
        let view = ViewId(1);
        let base = serve("<script>window.open('https://example.com/popup')</script>")?;
        engine.create(view, ViewKind::Tab, &format!("{base}/opener"));
        let event = wait_for(&rx, view, "new-window request", |e| {
            matches!(e, EngineEvent::NewWindowRequested(_))
        })?;
        if event != EngineEvent::NewWindowRequested("https://example.com/popup".into()) {
            return Err(format!("unexpected request {event:?}"));
        }
        Ok(())
    }

    fn user_data_folder(engine: &WebEngine) -> Result<String, String> {
        let env7 = engine
            .environment()
            .cast::<ICoreWebView2Environment7>()
            .map_err(|e| e.to_string())?;
        let mut folder = PWSTR::null();
        // SAFETY: `folder` is a valid out-pointer; ownership of the string passes to take_pwstr.
        unsafe { env7.UserDataFolder(&mut folder) }.map_err(|e| e.to_string())?;
        Ok(webview2_com::take_pwstr(folder))
    }

    fn mem_01() -> Outcome {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let mut engine = engine_in(dir.path())?;
        engine.create(ViewId(1), ViewKind::Tab, "about:blank");
        engine.create(ViewId(2), ViewKind::Tab, "about:blank");
        let first = engine
            .browser_process_id(ViewId(1))
            .ok_or("first view has no browser process")?;
        let second = engine
            .browser_process_id(ViewId(2))
            .ok_or("second view has no browser process")?;
        if first == 0 || first != second {
            return Err(format!("browser processes differ: {first} vs {second}"));
        }
        let folder = user_data_folder(&engine)?;
        if !Path::new(&folder).starts_with(dir.path()) {
            return Err(format!(
                "user data folder {folder} is not the profile {}",
                dir.path().display()
            ));
        }
        Ok(())
    }

    fn sess_01() -> Outcome {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let profile = dir.path().join("Profile");
        {
            let mut engine = engine_in(&profile)?;
            engine.create(ViewId(1), ViewKind::Tab, "about:blank");
        }
        let data = profile.join("EBWebView");
        let entries = std::fs::read_dir(&data)
            .map_err(|e| format!("{}: {e}", data.display()))?
            .count();
        if entries == 0 {
            return Err(format!("{} is empty after shutdown", data.display()));
        }
        Ok(())
    }

    /// A test extension whose content script prefixes every page title with `tag`.
    fn tagging_package(tag: &str) -> Vec<u8> {
        let manifest = r#"{
  "manifest_version": 3,
  "name": "__MSG_name__",
  "version": "1.0.0",
  "default_locale": "en",
  "content_scripts": [{ "matches": ["<all_urls>"], "js": ["tag.js"], "run_at": "document_idle" }]
}"#;
        crx::testing::Package::new()
            .file("manifest.json", manifest.as_bytes())
            .file(
                "_locales/en/messages.json",
                br#"{"name":{"message":"Title Tagger"}}"#,
            )
            .file(
                "tag.js",
                format!("document.title = '{tag}:' + document.title;").as_bytes(),
            )
            .build()
    }

    /// Serves one fixed package to `install::prepare`, standing in for the store download.
    struct Offline(Vec<u8>);

    impl browser_core::install::Downloader for Offline {
        fn fetch(
            &self,
            _: &str,
            _: Option<&str>,
            _: u64,
        ) -> Result<browser_core::install::Fetched, browser_core::install::NetError> {
            Ok(browser_core::install::Fetched::Body {
                bytes: self.0.clone(),
                etag: None,
            })
        }
    }

    /// Pump messages until a job result satisfies `want`, or 20 s pass.
    fn wait_job(
        rx: &Receiver<Msg>,
        what: &str,
        want: impl Fn(&browser_core::JobResult) -> bool,
    ) -> Result<browser_core::JobResult, String> {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut seen = Vec::new();
        while Instant::now() < deadline {
            while let Ok(msg) = rx.try_recv() {
                if let Msg::Core(AppEvent::Job(job)) = msg {
                    if want(&job) {
                        return Ok(job);
                    }
                    seen.push(format!("{job:?}"));
                }
            }
            let mut msg = MSG::default();
            // SAFETY: the standard message pump on this thread with a valid out-pointer.
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Err(format!("timed out waiting for {what}; saw {seen:?}"))
    }

    fn ext_08() -> Outcome {
        use browser_core::{JobResult, ProfileOps};
        use rusty_browser::engine::profile::Profile;
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let extensions = dir.path().join("Extensions");
        let (tx, rx) = mpsc::channel();
        let controls = win::create_main_window(tx.clone()).map_err(|e| e.to_string())?;
        let environment = engine::create_muted_environment(&dir.path().join("Profile"))
            .map_err(|e| e.to_string())?;
        let sink = EventSink::new(tx, controls.main);
        let mut engine = WebEngine::new(environment, controls.main, sink.clone());
        engine.set_bounds(win::content_rect(&controls));
        let mut profile = Profile::new(engine.shared_profile(), sink);
        let id = crx::testing::developer_id();
        let base = serve("page")?;
        let view = ViewId(1);
        engine.create(view, ViewKind::Tab, &format!("{base}/before"));
        wait_for(&rx, view, "first load", |e| {
            matches!(e, EngineEvent::LoadFinished { ok: true })
        })?;

        // EXT-08: the verified package is unpacked and loads with its store ID.
        let unpacked =
            browser_core::install::prepare(&id, "1", &Offline(tagging_package("V1")), &extensions)?;
        if unpacked.info.name != "Title Tagger" {
            return Err(format!(
                "manifest name {:?} (EXT-11 locale)",
                unpacked.info.name
            ));
        }
        profile.add(&id, &unpacked.dir);
        match wait_job(&rx, "add", |j| matches!(j, JobResult::Added { .. }))? {
            JobResult::Added {
                result: Ok(()),
                id: got,
            } if got == id => {}
            other => return Err(format!("first add: {other:?}")),
        }
        profile.list();
        match wait_job(&rx, "list", |j| matches!(j, JobResult::Listed(_)))? {
            JobResult::Listed(list) if list.iter().any(|e| e.id == id.as_str() && e.enabled) => {}
            other => return Err(format!("listed: {other:?}")),
        }

        // EXT-11: it runs in the tab that was already open, without a restart.
        engine.reload(view);
        wait_for(&rx, view, "tagged title", |e| {
            *e == EngineEvent::TitleChanged("V1:/before".into())
        })?;

        // EXT-12: installing the same ID again replaces its files in place.
        let second =
            browser_core::install::prepare(&id, "1", &Offline(tagging_package("V2")), &extensions)?;
        profile.add(&id, &second.dir);
        match wait_job(&rx, "re-add", |j| matches!(j, JobResult::Added { .. }))? {
            JobResult::Added { result: Ok(()), .. } => crx::unpack::finish(&second),
            other => return Err(format!("second add: {other:?}")),
        }
        engine.navigate(view, &format!("{base}/after"));
        wait_for(&rx, view, "new version's title", |e| {
            *e == EngineEvent::TitleChanged("V2:/after".into())
        })?;
        profile.list();
        match wait_job(&rx, "list again", |j| matches!(j, JobResult::Listed(_)))? {
            JobResult::Listed(list) if list.iter().filter(|e| e.id == id.as_str()).count() == 1 => {
            }
            other => return Err(format!("after update: {other:?}")),
        }

        // EXT-14: a folder the engine cannot load is refused with its error.
        let broken = crx::ExtensionId::from_raw(&[5; 16]);
        let broken_dir = extensions.join(broken.as_str());
        std::fs::create_dir_all(&broken_dir).map_err(|e| e.to_string())?;
        profile.add(&broken, &broken_dir);
        match wait_job(&rx, "refusal", |j| matches!(j, JobResult::Added { .. }))? {
            JobResult::Added {
                result: Err(error), ..
            } if !error.is_empty() => Ok(()),
            other => Err(format!("broken folder: {other:?}")),
        }
    }

    /// The Verifier's probe: version 1 installed and disabled, version 2 refused by the engine.
    fn ext_12_refused_update() -> Outcome {
        use browser_core::extensions::{Extensions, Next};
        use browser_core::{JobResult, ProfileOps};
        use rusty_browser::engine::profile::Profile;
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let folder = dir.path().join("Extensions");
        let (tx, rx) = mpsc::channel();
        let controls = win::create_main_window(tx.clone()).map_err(|e| e.to_string())?;
        let environment = engine::create_muted_environment(&dir.path().join("Profile"))
            .map_err(|e| e.to_string())?;
        let sink = EventSink::new(tx, controls.main);
        let mut engine = WebEngine::new(environment, controls.main, sink.clone());
        let mut profile = Profile::new(engine.shared_profile(), sink);
        engine.create(ViewId(1), ViewKind::Tab, "about:blank");
        let id = crx::testing::developer_id();
        let mut extensions = Extensions::new(folder.clone());
        let list = |profile: &mut Profile, what: &str| -> Result<Vec<_>, String> {
            profile.list();
            match wait_job(&rx, what, |j| matches!(j, JobResult::Listed(_)))? {
                JobResult::Listed(list) => Ok(list),
                other => Err(format!("{what}: {other:?}")),
            }
        };
        let added = |what: &str| -> Result<Result<(), String>, String> {
            match wait_job(&rx, what, |j| matches!(j, JobResult::Added { .. }))? {
                JobResult::Added { result, .. } => Ok(result),
                other => Err(format!("{what}: {other:?}")),
            }
        };

        // Version 1, installed and then disabled by the user.
        extensions.begin(&id);
        let v1 =
            browser_core::install::prepare(&id, "1", &Offline(tagging_package("V1")), &folder)?;
        let Next::Add(_, v1_dir) = extensions.prepared(&id, Ok(Box::new(v1))) else {
            return Err("version 1 was not added".into());
        };
        profile.add(&id, &v1_dir);
        extensions.added(&id, added("version 1")?);
        profile.set_enabled(id.as_str(), false);
        wait_job(&rx, "disable", |j| matches!(j, JobResult::Listed(_)))?;
        extensions.listed(list(&mut profile, "list v1")?);

        // Version 2 names a content script it does not contain, so the engine refuses it.
        let manifest = r#"{"manifest_version":3,"name":"Title Tagger","version":"2.0.0","content_scripts":[{"matches":["<all_urls>"],"js":["missing.js"]}]}"#;
        let broken = crx::testing::Package::new()
            .file("manifest.json", manifest.as_bytes())
            .build();
        extensions.begin(&id);
        let v2 = browser_core::install::prepare(&id, "1", &Offline(broken), &folder)?;
        let Next::Add(_, v2_dir) = extensions.prepared(&id, Ok(Box::new(v2))) else {
            return Err("version 2 was not added".into());
        };
        profile.add(&id, &v2_dir);
        let refused = added("version 2")?;
        if refused.is_ok() {
            return Err("the engine took the broken version 2".into());
        }
        let Next::Restore { dir: back, .. } = extensions.added(&id, refused) else {
            return Err("a refused update did not restore version 1".into());
        };
        profile.add(&id, &back);
        if let Next::Installed {
            disable: Some(off), ..
        } = extensions.added(&id, added("version 1 again")?)
        {
            profile.set_enabled(&off, false);
            wait_job(&rx, "disable again", |j| matches!(j, JobResult::Listed(_)))?;
        } else {
            return Err("version 1 came back without being disabled again".into());
        }
        let list = list(&mut profile, "list after refusal")?;
        match list.iter().find(|e| e.id == id.as_str()) {
            Some(e) if !e.enabled => {}
            other => {
                return Err(format!(
                    "version 1 after the refusal: {other:?} in {list:?}"
                ));
            }
        }
        extensions.listed(list);
        match extensions.installed().as_slice() {
            [one] if one.version == "1.0.0" && !one.enabled => Ok(()),
            other => Err(format!("listed as installed: {other:?}")),
        }
    }

    /// C2: a real store download, verified and added to a real profile (needs the network).
    fn c2_online() -> Outcome {
        use browser_core::{JobResult, ProfileOps};
        use rusty_browser::engine::profile::Profile;
        let ubol = crx::ExtensionId::parse("ddkjiahejlhfcafbddmgiahcphecmpfh")
            .map_err(|e| e.to_string())?;
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (tx, rx) = mpsc::channel();
        let controls = win::create_main_window(tx.clone()).map_err(|e| e.to_string())?;
        let environment = engine::create_muted_environment(&dir.path().join("Profile"))
            .map_err(|e| e.to_string())?;
        let sink = EventSink::new(tx, controls.main);
        let mut engine = WebEngine::new(environment, controls.main, sink.clone());
        let mut profile = Profile::new(engine.shared_profile(), sink);
        let view = ViewId(1);
        engine.create(view, ViewKind::Tab, "about:blank");
        let downloader = rusty_browser::net::UreqDownloader::default();
        let version = engine.runtime_version();
        let unpacked = browser_core::install::prepare(
            &ubol,
            &version,
            &downloader,
            &dir.path().join("Extensions"),
        )?;
        profile.add(&ubol, &unpacked.dir);
        match wait_job(&rx, "add", |j| matches!(j, JobResult::Added { .. }))? {
            JobResult::Added { result: Ok(()), .. } => {}
            other => return Err(format!("add: {other:?}")),
        }
        profile.list();
        match wait_job(&rx, "list", |j| matches!(j, JobResult::Listed(_)))? {
            JobResult::Listed(list) if list.iter().any(|e| e.id == ubol.as_str()) => {}
            other => return Err(format!("listed: {other:?}")),
        }
        // EXTP-02: its popup opens and reports a size.
        let page = unpacked
            .info
            .popup
            .clone()
            .ok_or("uBlock Origin Lite declares no popup")?;
        engine.set_activate_popups(false);
        let popup = ViewId(2);
        engine.create(
            popup,
            ViewKind::Popup,
            &format!("chrome-extension://{ubol}/{page}"),
        );
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            while let Ok(msg) = rx.try_recv() {
                if let Msg::Core(AppEvent::Ipc { view, body, .. }) = msg
                    && view == popup
                    && let Ok(m) = serde_json::from_str::<ipc::PopupMessage>(&body)
                {
                    let (w, h) = m.popup_size.clamped();
                    println!(
                        "    installed {} {}; popup {page} is {w}x{h}",
                        unpacked.info.name, unpacked.info.version
                    );
                    engine.destroy(popup);
                    return Ok(());
                }
            }
            pump_once();
        }
        Err("the popup never reported its size".into())
    }

    /// Install `pin` through `downloader` into a fresh profile, see it listed enabled, and open
    /// its popup page in a tab until its title is `title` (ADN-01).
    fn install_pinned(
        pin: browser_core::adnauseam::Pin,
        downloader: &dyn browser_core::install::Downloader,
        title: &str,
    ) -> Outcome {
        use browser_core::{JobResult, ProfileOps};
        use rusty_browser::engine::profile::Profile;
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (tx, rx) = mpsc::channel();
        let controls = win::create_main_window(tx.clone()).map_err(|e| e.to_string())?;
        let environment = engine::create_muted_environment(&dir.path().join("Profile"))
            .map_err(|e| e.to_string())?;
        let sink = EventSink::new(tx, controls.main);
        let mut engine = WebEngine::new(environment, controls.main, sink.clone());
        let mut profile = Profile::new(engine.shared_profile(), sink);
        let view = ViewId(1);
        engine.create(view, ViewKind::Tab, "about:blank");
        let unpacked = pin.prepare(downloader, &dir.path().join("Extensions"))?;
        let id = pin.extension_id();
        profile.add(&id, &unpacked.dir);
        match wait_job(&rx, "add", |j| matches!(j, JobResult::Added { .. }))? {
            JobResult::Added { result: Ok(()), .. } => {}
            other => return Err(format!("add: {other:?}")),
        }
        profile.list();
        match wait_job(&rx, "list", |j| matches!(j, JobResult::Listed(_)))? {
            JobResult::Listed(list) if list.iter().any(|e| e.id == id.as_str() && e.enabled) => {}
            other => return Err(format!("listed: {other:?}")),
        }
        let popup = unpacked.info.popup.clone().ok_or("no popup page")?;
        engine.navigate(view, &format!("chrome-extension://{id}/{popup}"));
        wait_for(&rx, view, "popup page title", |e| {
            *e == EngineEvent::TitleChanged(title.into())
        })?;
        println!(
            "    installed {} {}",
            unpacked.info.name, unpacked.info.version
        );
        Ok(())
    }

    fn adn_01() -> Outcome {
        use sha2::Digest as _;
        let zip = crx::testing::release_zip("ext.chromium", "3.29.6", true);
        let sha: String = sha2::Sha256::digest(&zip)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let pin = browser_core::adnauseam::Pin {
            id: Box::leak(crx::testing::developer_id().to_string().into_boxed_str()),
            version: "3.29.6",
            url: "https://example.test/ext.zip",
            sha256: Box::leak(sha.into_boxed_str()),
            root: "ext.chromium",
        };
        // ADN-02: a changed byte is refused before anything is unpacked.
        let mut tampered = zip.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 1;
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        match pin.prepare(&Offline(tampered), dir.path()) {
            Err(e) if e.contains("checksum") => {}
            other => return Err(format!("tampered zip: {other:?}")),
        }
        install_pinned(pin, &Offline(zip), "Release Test")
    }

    fn release_pin(zip: &[u8], version: &'static str) -> browser_core::adnauseam::Pin {
        use sha2::Digest as _;
        let sha: String = sha2::Sha256::digest(zip)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        browser_core::adnauseam::Pin {
            id: Box::leak(crx::testing::developer_id().to_string().into_boxed_str()),
            version,
            url: "https://example.test/ext.zip",
            sha256: Box::leak(sha.into_boxed_str()),
            root: "ext.chromium",
        }
    }

    fn adn_07() -> Outcome {
        use browser_core::{JobResult, ProfileOps};
        use rusty_browser::engine::profile::Profile;
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let extensions = dir.path().join("Extensions");
        let (tx, rx) = mpsc::channel();
        let controls = win::create_main_window(tx.clone()).map_err(|e| e.to_string())?;
        let environment = engine::create_muted_environment(&dir.path().join("Profile"))
            .map_err(|e| e.to_string())?;
        let sink = EventSink::new(tx, controls.main);
        let mut engine = WebEngine::new(environment, controls.main, sink.clone());
        let mut profile = Profile::new(engine.shared_profile(), sink);
        let view = ViewId(1);
        engine.create(view, ViewKind::Tab, "about:blank");
        let id = crx::testing::developer_id();
        let menu = format!("chrome-extension://{id}/menu.html");
        for (version, script, title) in [
            (
                "3.29.5",
                "chrome.storage.local.set({probe: 42}, () => { document.title = 'saved'; })",
                "saved",
            ),
            (
                "3.29.6",
                "chrome.storage.local.get('probe', r => { document.title = chrome.runtime.getManifest().version + ' ' + r.probe; })",
                "3.29.6 42",
            ),
        ] {
            let zip = crx::testing::release_zip("ext.chromium", version, true);
            let pin = release_pin(&zip, version);
            let unpacked = pin.prepare(&Offline(zip), &extensions)?;
            profile.add(&id, &unpacked.dir);
            match wait_job(&rx, "add", |j| matches!(j, JobResult::Added { .. }))? {
                JobResult::Added { result: Ok(()), .. } => crx::unpack::finish(&unpacked),
                other => return Err(format!("add {version}: {other:?}")),
            }
            engine.navigate(view, &menu);
            wait_for(&rx, view, "the menu page", |e| {
                *e == EngineEvent::TitleChanged("Release Test".into())
            })?;
            engine.eval(view, script);
            wait_for(&rx, view, title, |e| {
                *e == EngineEvent::TitleChanged(title.into())
            })?;
        }
        Ok(())
    }

    fn adn_online() -> Outcome {
        let downloader = rusty_browser::net::UreqDownloader::default();
        install_pinned(browser_core::adnauseam::PIN, &downloader, "AdNauseam")
    }

    fn extm_01() -> Outcome {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (mut engine, rx) = engine_with_events(dir.path())?;
        let view = ViewId(1);
        engine.create(view, ViewKind::Tab, &Page::Extensions.serve_url());
        let (_, first) = wait_ipc(&rx, view, "the list query")?;
        expect(first, r#"{"cmd":"listExtensions"}"#)?;
        let empty = ipc::Reply::Extensions {
            rows: vec![],
            message: Some(browser_core::extensions::NONE_INSTALLED.into()),
        };
        engine.eval(view, &ipc::reply_script(&empty));
        engine.eval(
            view,
            "window.ipc.postMessage(message.textContent + '|' + message.hidden)",
        );
        let (_, shown) = wait_ipc(&rx, view, "the empty message")?;
        expect(
            shown,
            &format!("{}|false", browser_core::extensions::NONE_INSTALLED),
        )?;
        let row = |id: &str, name: &str, enabled| ipc::ExtensionRow {
            id: id.into(),
            name: name.into(),
            version: "1.0".into(),
            enabled,
            removable: name != "AdNauseam",
        };
        let a = "a".repeat(32);
        let b = "b".repeat(32);
        let rows = vec![
            row(&a, "Alpha", true),
            row(&b, "Beta", false),
            row(browser_core::adnauseam::PIN.id, "AdNauseam", true),
        ];
        engine.eval(
            view,
            &ipc::reply_script(&ipc::Reply::Extensions {
                rows,
                message: None,
            }),
        );
        engine.eval(view, "window.ipc.postMessage([...document.querySelectorAll('#rows li')].map(li => li.querySelector('.name').textContent + ':' + li.querySelector('input').checked + ':' + li.querySelector('.url').textContent.length + ':' + li.querySelectorAll('button').length).join(',') + '|' + message.hidden)");
        let (_, shown) = wait_ipc(&rx, view, "the rows")?;
        // ADN-04: AdNauseam has its switch and no Remove.
        expect(
            shown,
            "Alpha:true:32:1,Beta:false:32:1,AdNauseam:true:32:0|true",
        )?;
        engine.eval(view, "document.querySelector('#rows li input').click()");
        let (_, sent) = wait_ipc(&rx, view, "the switch command")?;
        expect(
            sent,
            &format!(r#"{{"cmd":"setExtensionEnabled","id":"{a}","enabled":false}}"#),
        )?;
        engine.eval(
            view,
            "document.querySelectorAll('#rows li button')[1].click()",
        );
        let (_, sent) = wait_ipc(&rx, view, "the remove command")?;
        expect(sent, &format!(r#"{{"cmd":"removeExtension","id":"{b}"}}"#))
    }

    fn extm_03() -> Outcome {
        use browser_core::{JobResult, ProfileOps};
        use rusty_browser::engine::profile::Profile;
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WA_INACTIVE, WM_ACTIVATE};
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let extensions = dir.path().join("Extensions");
        let id = crx::testing::developer_id();
        let popup_html = br#"<!doctype html><title>Popup</title><body style="margin:0"><div style="width:210px;height:130px">Hi</div></body>"#;
        let package = crx::testing::Package::new()
            .file("popup.html", popup_html)
            .build();
        let unpacked = browser_core::install::prepare(&id, "1", &Offline(package), &extensions)?;
        let start = || -> Result<(WebEngine, Profile, Receiver<Msg>), String> {
            let (tx, rx) = mpsc::channel();
            let controls = win::create_main_window(tx.clone()).map_err(|e| e.to_string())?;
            let environment = engine::create_muted_environment(&dir.path().join("Profile"))
                .map_err(|e| e.to_string())?;
            let sink = EventSink::new(tx, controls.main);
            let mut engine = WebEngine::new(environment, controls.main, sink.clone());
            engine.set_activate_popups(false);
            engine.set_bounds(win::content_rect(&controls));
            let profile = Profile::new(engine.shared_profile(), sink);
            engine.create(ViewId(1), ViewKind::Tab, "about:blank");
            Ok((engine, profile, rx))
        };
        {
            let (_engine, mut profile, rx) = start()?;
            profile.add(&id, &unpacked.dir);
            match wait_job(&rx, "add", |j| matches!(j, JobResult::Added { .. }))? {
                JobResult::Added { result: Ok(()), .. } => {}
                other => return Err(format!("add: {other:?}")),
            }
            profile.set_enabled(id.as_str(), false);
            match wait_job(&rx, "disabled", |j| matches!(j, JobResult::Listed(_)))? {
                JobResult::Listed(l) if l.iter().any(|e| e.id == id.as_str() && !e.enabled) => {}
                other => return Err(format!("after switching off: {other:?}")),
            }
        }
        // A fresh engine on the same profile: the extension is still off (EXTM-03).
        let (mut engine, mut profile, rx) = start()?;
        profile.list();
        match wait_job(&rx, "list after restart", |j| {
            matches!(j, JobResult::Listed(_))
        })? {
            JobResult::Listed(l) if l.iter().any(|e| e.id == id.as_str() && !e.enabled) => {}
            other => return Err(format!("after restart: {other:?}")),
        }
        profile.set_enabled(id.as_str(), true);
        wait_job(
            &rx,
            "enabled",
            |j| matches!(j, JobResult::Listed(l) if l.iter().any(|e| e.enabled)),
        )?;

        // EXTP-02: the popup page loads and reports its content size.
        let popup = ViewId(2);
        engine.create(
            popup,
            ViewKind::Popup,
            &format!("chrome-extension://{id}/popup.html"),
        );
        let window = engine.popup_window(popup).ok_or("no popup window")?;
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut size = None;
        while Instant::now() < deadline && size.is_none() {
            while let Ok(msg) = rx.try_recv() {
                if let Msg::Core(AppEvent::Ipc { view, body, .. }) = msg
                    && view == popup
                    && let Ok(m) = serde_json::from_str::<ipc::PopupMessage>(&body)
                {
                    size = Some(m.popup_size.clamped());
                }
            }
            pump_once();
        }
        if size != Some((210, 130)) {
            return Err(format!("popup size {size:?}"));
        }
        engine.set_popup_size(popup, 210, 130);

        // EXTP-03: losing activation asks the controller to close it.
        // SAFETY: delivering a message to our own live popup window.
        unsafe {
            SendMessageW(
                window,
                WM_ACTIVATE,
                Some(WPARAM(WA_INACTIVE as usize)),
                Some(LPARAM(0)),
            )
        };
        wait_for(&rx, popup, "popup closed", |e| {
            *e == EngineEvent::PopupClosed
        })?;
        engine.destroy(popup);
        if engine.popup_window(popup).is_some() {
            return Err("popup window survived destroy".into());
        }
        Ok(())
    }

    /// Handle the window messages waiting now, then yield briefly.
    fn pump_once() {
        let mut msg = MSG::default();
        // SAFETY: the standard message pump on this thread with a valid out-pointer.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    /// The paths a local server was asked for.
    type Hits = std::sync::Arc<std::sync::Mutex<Vec<String>>>;

    /// A local server that answers `/` with `page` and every other path with a small script,
    /// counting the requests for each path.
    fn serve_counting(page: &'static str) -> Result<(String, Hits), String> {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let hits = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = std::sync::Arc::clone(&hits);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut stream = stream;
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]);
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_owned();
                if let Ok(mut hits) = seen.lock() {
                    hits.push(path.clone());
                }
                let (kind, body) = if path == "/" {
                    ("text/html", page)
                } else {
                    ("text/javascript", "window.loaded = true;")
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        Ok((format!("http://localhost:{port}"), hits))
    }

    /// A local server that answers every path with `text` as plain text.
    fn serve_text(text: &'static str) -> Result<String, String> {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let base = format!(
            "http://{}",
            listener.local_addr().map_err(|e| e.to_string())?
        );
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut stream = stream;
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                    text.len()
                );
            }
        });
        Ok(base)
    }

    fn flt_05() -> Outcome {
        use std::cell::RefCell;
        use std::rc::Rc;
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        // One server answers the page, its scripts and the list itself.
        let page = r#"<!doctype html><title>hosts</title><p>news</p>"#;
        let (base, hits) = serve_counting(page)?;
        let port = base.rsplit(':').next().unwrap_or_default().to_owned();
        let list_base = serve_text(
            "# Pi-hole style\n127.0.0.1 localhost\n0.0.0.0 blocked.localhost\n*.wild.localhost\n",
        )?;
        let set = vec![browser_core::filters::FilterList {
            url: format!("{list_base}/"),
            enabled: true,
        }];
        let downloader = rusty_browser::net::UreqDownloader::default();
        let report = browser_core::adblock::refresh(
            &dir.path().join("adblock"),
            &downloader,
            1,
            &set,
            browser_core::adblock::Fetch::MissingOnly,
            false,
        )?;
        let row = report.rows.first().ok_or("no row")?;
        if row.rules != Some(2) {
            return Err(format!("the list was read as {row:?}"));
        }
        let mut blocker = browser_core::adblock::AdBlocker::default();
        blocker.load(&report.engine.ok_or("no engine")?)?;
        let (mut engine, rx) = engine_with_events(&dir.path().join("profile"))?;
        engine.set_blocker(Rc::new(RefCell::new(blocker)));
        let view = ViewId(1);
        engine.create(view, ViewKind::Tab, &format!("{base}/"));
        wait_for(&rx, view, "load", |e| {
            matches!(e, EngineEvent::LoadFinished { ok: true })
        })?;
        let probe = format!(
            "Promise.all(['http://blocked.localhost:{port}/a.js', 'http://x.wild.localhost:{port}/b.js', '/c.js'].map(u => fetch(u).then(r => 'ok', e => 'blocked'))).then(r => window.ipc.postMessage(r.join('|')))"
        );
        engine.eval(view, &probe);
        let (_, result) = wait_ipc(&rx, view, "the probe")?;
        expect(result, "blocked|blocked|ok")?;
        let asked = hits.lock().map_err(|e| e.to_string())?.clone();
        if asked.iter().any(|p| p == "/a.js" || p == "/b.js") {
            return Err(format!("a blocked host reached the server: {asked:?}"));
        }
        Ok(())
    }

    /// A local server answering each path with its page, and 404 otherwise.
    fn serve_pages(pages: Vec<(&'static str, &'static str)>) -> Result<u16, String> {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut stream = stream;
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]);
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_owned();
                let (status, body) = pages
                    .iter()
                    .find(|(p, _)| *p == path)
                    .map_or(("404 Not Found", ""), |(_, b)| ("200 OK", *b));
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        Ok(port)
    }

    fn flt_17() -> Outcome {
        use browser_core::{JobResult, ProfileOps};
        use rusty_browser::engine::profile::Profile;
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (tx, rx) = mpsc::channel();
        let controls = win::create_main_window(tx.clone()).map_err(|e| e.to_string())?;
        let environment = engine::create_muted_environment(&dir.path().join("Profile"))
            .map_err(|e| e.to_string())?;
        let sink = EventSink::new(tx, controls.main);
        let mut engine = WebEngine::new(environment, controls.main, sink.clone());
        engine.set_bounds(win::content_rect(&controls));
        let mut profile = Profile::new(engine.shared_profile(), sink);
        // A scriptlet in uBlock Origin's layout (synthetic, not uBO's code).
        let copy = dir.path().join("copy");
        std::fs::create_dir_all(copy.join("js/resources")).map_err(|e| e.to_string())?;
        std::fs::write(
            copy.join("js/resources/scriptlets.js"),
            "function setFlag(name, value) {\n    window[name] = value;\n}\nregisterScriptlet(setFlag, {\n    name: 'set-flag.js',\n});\n",
        )
        .map_err(|e| e.to_string())?;
        let json =
            serde_json::to_vec(&browser_core::ubo::convert(&copy)).map_err(|e| e.to_string())?;
        let rules = "site.localhost##+js(set-flag, adFlag, 1)\nsite.localhost##.ad-banner\n";
        let mut blocker = browser_core::adblock::AdBlocker::from_default_rules(rules);
        blocker.set_resources(&json)?;
        let keys = browser_core::companion::keys([rules]);
        let code = |url: &str| blocker.host_code(url);
        let paused = std::collections::BTreeSet::new();
        let adblock_dir = dir.path().join("adblock");
        std::fs::create_dir_all(&adblock_dir).map_err(|e| e.to_string())?;
        let generated = browser_core::companion::write(
            &adblock_dir,
            &browser_core::companion::Input {
                keys: &keys,
                code: &code,
                paused: &paused,
                generic: &Default::default(),
                library: &|n| blocker.scriptlet_library(n),
            },
        )?;
        let main = r#"<!doctype html><html><head><script>window.early = String(window.adFlag);</script></head>
<body><div class="ad-banner">AD</div><div id="content">news</div><iframe src="/frame"></iframe></body></html>"#;
        let frame = r#"<!doctype html><script>parent.frameFlag = String(window.adFlag);</script>"#;
        let port = serve_pages(vec![("/", main), ("/frame", frame)])?;
        // The profile is reached through a loaded tab.
        let other = ViewId(2);
        engine.create(
            other,
            ViewKind::Tab,
            &format!("http://other.localhost:{port}/"),
        );
        wait_for(&rx, other, "first load", |e| {
            matches!(e, EngineEvent::LoadFinished { ok: true })
        })?;
        profile.add(&browser_core::companion::id(), &generated);
        match wait_job(&rx, "the companion", |j| {
            matches!(j, JobResult::Added { .. })
        })? {
            JobResult::Added { result: Ok(()), id } if id == browser_core::companion::id() => {}
            other => return Err(format!("companion add: {other:?}")),
        }
        // Hiding arrives from the worker shortly after load: wait for it, at most 3 s.
        let probe = "const until = (done) => new Promise((ok) => { const t0 = Date.now(); const tick = () => (done() || Date.now() - t0 > 3000) ? ok() : setTimeout(tick, 20); tick(); }); until(() => getComputedStyle(document.querySelector('.ad-banner')).display === 'none').then(() => window.ipc.postMessage(JSON.stringify({early: window.early, frame: window.frameFlag, banner: getComputedStyle(document.querySelector('.ad-banner')).display, content: getComputedStyle(document.getElementById('content')).display, sheets: document.styleSheets.length, styles: document.querySelectorAll('style').length, attrs: [...document.querySelectorAll('*')].map(e => e.attributes.length).join(','), globals: Object.keys(window).filter(k => !['adFlag', 'early', 'frameFlag'].includes(k)).sort().join(',')})))";
        let mut seen = Vec::new();
        for (view, host) in [(ViewId(1), "site.localhost"), (other, "other.localhost")] {
            let url = format!("http://{host}:{port}/");
            if view == other {
                engine.navigate(view, &url);
            } else {
                engine.create(view, ViewKind::Tab, &url);
            }
            wait_for(&rx, view, "load", |e| {
                matches!(e, EngineEvent::LoadFinished { ok: true })
            })?;
            engine.eval(view, probe);
            let (_, state) = wait_ipc(&rx, view, "the page state")?;
            let state: serde_json::Value =
                serde_json::from_str(&state).map_err(|e| e.to_string())?;
            seen.push(state);
        }
        let (on, off) = (&seen[0], &seen[1]);
        // FLT-17: before the page's first script, in the top frame and in the iframe.
        if on["early"] != "1" || on["frame"] != "1" {
            return Err(format!("the scriptlet did not run first everywhere: {on}"));
        }
        if off["early"] != "undefined" || off["frame"] != "undefined" {
            return Err(format!("a scriptlet ran on another host: {off}"));
        }
        // ADB-02: the host's ad element is hidden; content and other hosts are not.
        expect(
            format!("{}|{}|{}", on["banner"], on["content"], off["banner"]).replace('"', ""),
            "none|block|block",
        )?;
        // FLT-19: nothing a page can read differs from a host with no rules.
        for field in ["sheets", "styles", "attrs", "globals"] {
            if on[field] != off[field] {
                return Err(format!("{field} differs: {} vs {}", on[field], off[field]));
            }
        }
        Ok(())
    }

    fn flt_18() -> Outcome {
        use browser_core::{JobResult, ProfileOps};
        use rusty_browser::engine::profile::Profile;
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (tx, rx) = mpsc::channel();
        let controls = win::create_main_window(tx.clone()).map_err(|e| e.to_string())?;
        let environment = engine::create_muted_environment(&dir.path().join("Profile"))
            .map_err(|e| e.to_string())?;
        let sink = EventSink::new(tx, controls.main);
        let mut engine = WebEngine::new(environment, controls.main, sink.clone());
        engine.set_bounds(win::content_rect(&controls));
        let mut profile = Profile::new(engine.shared_profile(), sink);
        let copy = dir.path().join("copy");
        std::fs::create_dir_all(copy.join("js/resources")).map_err(|e| e.to_string())?;
        std::fs::write(
            copy.join("js/resources/scriptlets.js"),
            "function setFlag(name, value) {\n    window[name] = value;\n}\nregisterScriptlet(setFlag, {\n    name: 'set-flag.js',\n});\n",
        )
        .map_err(|e| e.to_string())?;
        let json =
            serde_json::to_vec(&browser_core::ubo::convert(&copy)).map_err(|e| e.to_string())?;
        let rules = "##.generic-ad\nquiet.localhost#@#.generic-ad\n@@||nohide.localhost^$generichide\nsite.localhost,paused.localhost##+js(set-flag, adFlag, 1)\n";
        let mut blocker = browser_core::adblock::AdBlocker::from_default_rules(rules);
        blocker.set_resources(&json)?;
        let keys = browser_core::companion::keys([rules]);
        let generic = browser_core::companion::generic([rules]);
        let code = |url: &str| blocker.host_code(url);
        let paused = std::collections::BTreeSet::from(["paused.localhost".to_owned()]);
        let adblock_dir = dir.path().join("adblock");
        std::fs::create_dir_all(&adblock_dir).map_err(|e| e.to_string())?;
        let generated = browser_core::companion::write(
            &adblock_dir,
            &browser_core::companion::Input {
                keys: &keys,
                code: &code,
                paused: &paused,
                generic: &generic,
                library: &|n| blocker.scriptlet_library(n),
            },
        )?;
        let page = r#"<!doctype html><body><div class="generic-ad" id="first">AD</div><div id="content">news</div></body>"#;
        let port = serve_pages(vec![("/", page)])?;
        let first = ViewId(1);
        engine.create(
            first,
            ViewKind::Tab,
            &format!("http://other.localhost:{port}/"),
        );
        wait_for(&rx, first, "first load", |e| {
            matches!(e, EngineEvent::LoadFinished { ok: true })
        })?;
        profile.add(&browser_core::companion::id(), &generated);
        match wait_job(&rx, "the companion", |j| {
            matches!(j, JobResult::Added { .. })
        })? {
            JobResult::Added { result: Ok(()), .. } => {}
            other => return Err(format!("companion add: {other:?}")),
        }
        // The probe adds an ad after load, then reads what is shown.
        // Hiding arrives from the worker: wait for the late ad to hide, at most 3 s.
        let probe = "const late = document.createElement('div'); late.className = 'generic-ad'; document.body.appendChild(late); const until = (done) => new Promise((ok) => { const t0 = Date.now(); const tick = () => (done() || Date.now() - t0 > 3000) ? ok() : setTimeout(tick, 20); tick(); }); until(() => getComputedStyle(late).display === 'none').then(() => window.ipc.postMessage([getComputedStyle(document.getElementById('first')).display, getComputedStyle(late).display, getComputedStyle(document.getElementById('content')).display, String(window.adFlag)].join('|')))";
        let mut seen = Vec::new();
        for host in ["site", "quiet", "nohide", "paused"] {
            engine.navigate(first, &format!("http://{host}.localhost:{port}/"));
            wait_for(&rx, first, host, |e| {
                matches!(e, EngineEvent::LoadFinished { ok: true })
            })?;
            engine.eval(first, probe);
            let (_, state) = wait_ipc(&rx, first, host)?;
            seen.push(format!("{host}:{state}"));
        }
        expect(
            seen.join(" "),
            "site:none|none|block|1 quiet:block|block|block|undefined nohide:block|block|block|undefined paused:block|block|block|undefined",
        )
    }

    /// A window, engine and profile with a companion hiding `.ad-slot`, wired to a fresh
    /// noise channel; one blank tab is open (`ViewId(1)`).
    fn noise_rig(
        dir: &std::path::Path,
    ) -> Result<
        (
            WebEngine,
            Receiver<Msg>,
            rusty_browser::noise_server::Channel,
            rusty_browser::engine::profile::Profile,
        ),
        String,
    > {
        use browser_core::{JobResult, ProfileOps};
        use rusty_browser::engine::profile::Profile;
        let (tx, rx) = mpsc::channel();
        let controls = win::create_main_window(tx.clone()).map_err(|e| e.to_string())?;
        let environment =
            engine::create_muted_environment(&dir.join("Profile")).map_err(|e| e.to_string())?;
        let sink = EventSink::new(tx, controls.main);
        let mut engine = WebEngine::new(environment, controls.main, sink.clone());
        engine.set_bounds(win::content_rect(&controls));
        let mut profile = Profile::new(engine.shared_profile(), sink.clone());
        let channel = rusty_browser::noise_server::start(dir, sink).map_err(|e| e.to_string())?;
        let rules = "##.ad-slot\n";
        let blocker = browser_core::adblock::AdBlocker::from_default_rules(rules);
        let keys = browser_core::companion::keys([rules]);
        let generic = browser_core::companion::generic([rules]);
        let code = |url: &str| blocker.host_code(url);
        let paused = std::collections::BTreeSet::new();
        let adblock_dir = dir.join("adblock");
        std::fs::create_dir_all(&adblock_dir).map_err(|e| e.to_string())?;
        let generated = browser_core::companion::write(
            &adblock_dir,
            &browser_core::companion::Input {
                keys: &keys,
                code: &code,
                paused: &paused,
                generic: &generic,
                library: &|n| blocker.scriptlet_library(n),
            },
        )?;
        std::fs::write(
            generated.join(browser_core::noise::CHANNEL_FILE),
            channel.json(),
        )
        .map_err(|e| e.to_string())?;
        engine.create(ViewId(1), ViewKind::Tab, "about:blank");
        profile.add(&browser_core::companion::id(), &generated);
        match wait_job(&rx, "the companion", |j| {
            matches!(j, JobResult::Added { .. })
        })? {
            JobResult::Added { result: Ok(()), .. } => {}
            other => return Err(format!("companion add: {other:?}")),
        }

        Ok((engine, rx, channel, profile))
    }

    /// Revisits for a test: their own profile under `dir`, and a proxy that lets through only
    /// the noise channel and the test's own `ports` on 127.0.0.1, where `*.localhost` names
    /// point. Every other local address is refused, as in the browser.
    fn set_revisits(
        engine: &mut WebEngine,
        dir: &std::path::Path,
        channel: &rusty_browser::noise_server::Channel,
        ports: &[u16],
        names: &[&str],
    ) {
        use std::net::{IpAddr, Ipv4Addr, SocketAddr};
        let local = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let names = names.iter().map(|n| ((*n).to_owned(), local)).collect();
        let allow = ports
            .iter()
            .chain(std::iter::once(&channel.port))
            .map(|p| SocketAddr::new(local, *p))
            .collect();
        engine.set_revisit(engine::revisit::RevisitSetup {
            profile: dir.join("Profile-revisit"),
            adblock: dir.join("adblock"),
            policy: std::sync::Arc::new(rusty_browser::proxy::Policy::for_tests(names, allow)),
            channel: Some(channel.revisit_json()),
        });
    }

    /// The requests a test server saw, one line each.
    type RequestLog = std::sync::Arc<std::sync::Mutex<Vec<String>>>;

    /// A server that logs each request as `<path> [<cookie>]`, `(upgrade)` for WebSockets, and
    /// answers with `route(path)`: (extra headers, content type, body).
    fn serve_logged(
        route: fn(&str, u16) -> (String, &'static str, String),
    ) -> Result<(u16, RequestLog), String> {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = std::sync::Arc::clone(&log);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let seen = std::sync::Arc::clone(&seen);
                std::thread::spawn(move || {
                    let Ok(reader) = stream.try_clone() else {
                        return;
                    };
                    let mut reader = BufReader::new(reader);
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let (mut cookie, mut upgrade) = (String::new(), false);
                    loop {
                        let mut h = String::new();
                        if reader.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
                            break;
                        }
                        let lower = h.to_ascii_lowercase();
                        if lower.starts_with("cookie:") {
                            cookie = h[7..].trim().to_owned();
                        } else if lower.starts_with("upgrade:") {
                            upgrade = true;
                        }
                    }
                    let path = line.split_whitespace().nth(1).unwrap_or("/").to_owned();
                    if path == "/favicon.ico" {
                        return;
                    }
                    seen.lock()
                        .map(|mut l| {
                            l.push(if upgrade {
                                format!("{path} (upgrade)")
                            } else {
                                format!("{path} [{cookie}]")
                            })
                        })
                        .ok();
                    let (headers, kind, body) = route(&path, port);
                    let mut out = &stream;
                    let _ = write!(
                        out,
                        "HTTP/1.1 {}\r\nContent-Type: {kind}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        if headers.starts_with("Location:") {
                            "302 Found"
                        } else {
                            "200 OK"
                        },
                        body.len()
                    );
                });
            }
        });
        Ok((port, log))
    }

    fn noise_19() -> Outcome {
        use browser_core::JobResult;
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (mut engine, rx, channel, _profile) = noise_rig(dir.path())?;
        // A local service the revisit must never reach.
        let (target, local) =
            serve_logged(|path, _| (String::new(), "text/plain", format!("local {path}")))?;
        let (port, site) = serve_logged(|path, _| match path {
            "/set" => (
                "Set-Cookie: seen=1; Path=/; Max-Age=3600\r\n".into(),
                "text/html",
                "set".into(),
            ),
            "/logout" => (
                "Set-Cookie: seen=; Path=/; Max-Age=0\r\n".into(),
                "text/html",
                "out".into(),
            ),
            "/redir" => (
                format!(
                    "Location: http://127.0.0.1:{}/redirected\r\n",
                    TARGET.load(std::sync::atomic::Ordering::SeqCst)
                ),
                "text/plain",
                String::new(),
            ),
            "/ad.js" => (
                String::new(),
                "text/javascript",
                "document.title = 'ad ran';".into(),
            ),
            "/story" => {
                let t = TARGET.load(std::sync::atomic::Ordering::SeqCst);
                (
                    "Set-Cookie: fromrevisit=1; Path=/; Max-Age=3600\r\n".into(),
                    "text/html",
                    format!(
                        "<!doctype html><body><div class=\"ad-slot\"><a href=\"https://ads.example/r\">Ad</a></div>\
                         <script src=\"http://ads.localhost:{p}/ad.js\"></script>\
                         <img src=\"http://127.0.0.1:{t}/img\"><img src=\"/redir\"><img src=\"http://rebind.localhost:{t}/rebind\">\
                         <iframe src=\"http://127.0.0.1:{t}/frame\"></iframe>\
                         <script>fetch('http://127.0.0.1:{t}/fetch').catch(() => 0); try {{ new WebSocket('ws://127.0.0.1:{t}/ws'); }} catch (e) {{}}\
                         const rtc = (P) => {{ try {{ const pc = new P({{ iceServers: [{{ urls: 'stun:127.0.0.1:{u}' }}] }}); pc.createDataChannel('x'); pc.createOffer().then((o) => pc.setLocalDescription(o)); }} catch (e) {{}} }};\
                         rtc(window.RTCPeerConnection); const blank = document.body.appendChild(document.createElement('iframe')); rtc(blank.contentWindow.RTCPeerConnection);</script></body>",
                        p = PAGE.load(std::sync::atomic::Ordering::SeqCst),
                        u = UDP.load(std::sync::atomic::Ordering::SeqCst),
                    ),
                )
            }
            _ => (String::new(), "text/plain", "ok".into()),
        })?;
        TARGET.store(target, std::sync::atomic::Ordering::SeqCst);
        PAGE.store(port, std::sync::atomic::Ordering::SeqCst);
        // A local UDP service: WebRTC's STUN must never reach it from a revisit (NOISE-20).
        let udp = std::net::UdpSocket::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        UDP.store(
            udp.local_addr().map_err(|e| e.to_string())?.port(),
            std::sync::atomic::Ordering::SeqCst,
        );
        udp.set_nonblocking(true).map_err(|e| e.to_string())?;
        // Tabs block the ad script; revisits do not ask the blocker (NOISE-19).
        let blocker =
            browser_core::adblock::AdBlocker::from_default_rules("||ads.localhost^\n##.ad-slot\n");
        engine.set_blocker(std::rc::Rc::new(std::cell::RefCell::new(blocker)));
        set_revisits(
            &mut engine,
            dir.path(),
            &channel,
            &[port],
            &["news.localhost", "ads.localhost", "rebind.localhost"],
        );
        // The user's own cookie, set in a tab.
        engine.navigate(ViewId(1), &format!("http://news.localhost:{port}/set"));
        pump_until("the tab's cookie", || {
            site.lock()
                .map(|l| l.iter().any(|e| e.starts_with("/set")))
                .unwrap_or(false)
        })?;
        let view = ViewId(2);
        let story = format!("http://news.localhost:{port}/story");
        engine.create(view, ViewKind::Revisit, &story);
        let found = wait_job(&rx, "ads from the revisit", |j| {
            matches!(j, JobResult::AdsFound { .. })
        })?;
        let JobResult::AdsFound { ads, .. } = found else {
            return Err("not an ad".into());
        };
        expect(ads[0].link.clone(), "https://ads.example/r")?;
        pump_until("the ad script in the revisit", || {
            site.lock()
                .map(|l| l.iter().any(|e| e.starts_with("/ad.js")))
                .unwrap_or(false)
        })?;
        // Give the frame, fetch, WebSocket and redirect time to be tried.
        let settle = Instant::now() + Duration::from_secs(4);
        pump_until("the page to settle", || Instant::now() > settle).ok();
        let revisit_log = site.lock().map_err(|e| e.to_string())?.clone();
        expect(
            revisit_log
                .iter()
                .find(|e| e.starts_with("/story"))
                .cloned()
                .unwrap_or_default(),
            "/story [seen=1]",
        )?;
        expect(local.lock().map_err(|e| e.to_string())?.join(" | "), "")?;
        let mut datagram = [0u8; 2048];
        expect(
            udp.recv_from(&mut datagram)
                .map(|(n, from)| format!("{n} bytes from {from}"))
                .unwrap_or_default(),
            "",
        )?;
        engine.destroy(view);
        expect(engine.revisit_running().to_string(), "false")?;
        // The revisit's cookie came back; a tab blocks the ad script and still reaches the
        // local service, which tabs are allowed to.
        let before = site.lock().map_err(|e| e.to_string())?.len();
        // A tab made after the blocker was set, so its requests go through it.
        engine.create(ViewId(3), ViewKind::Tab, &story);
        pump_until("the tab reaching the local service", || {
            local
                .lock()
                .map(|l| l.iter().any(|e| e.starts_with("/img")))
                .unwrap_or(false)
        })?;
        let tab_log: Vec<String> = site.lock().map_err(|e| e.to_string())?[before..].to_vec();
        expect(
            tab_log
                .iter()
                .find(|e| e.starts_with("/story"))
                .cloned()
                .unwrap_or_default(),
            "/story [seen=1; fromrevisit=1]",
        )?;
        expect(
            tab_log.iter().any(|e| e.starts_with("/ad.js")).to_string(),
            "false",
        )?;
        // The user logs out in a tab; the next revisit must not bring the cookie back.
        let count = |p: &str| {
            site.lock()
                .map(|l| l.iter().filter(|e| e.starts_with(p)).count())
                .unwrap_or(0)
        };
        engine.navigate(ViewId(3), &format!("http://news.localhost:{port}/logout"));
        pump_until("the logout", || count("/logout") == 1)?;
        let stories = count("/story");
        engine.create(ViewId(4), ViewKind::Revisit, &story);
        pump_until("the second revisit's page", || count("/story") > stories)?;
        let second = site
            .lock()
            .map_err(|e| e.to_string())?
            .iter()
            .rfind(|e| e.starts_with("/story"))
            .cloned()
            .unwrap_or_default();
        engine.destroy(ViewId(4));
        expect(second, "/story [fromrevisit=1]")?;
        engine.navigate(ViewId(3), &format!("http://news.localhost:{port}/check"));
        pump_until("the tab after the revisit", || count("/check") == 1)?;
        expect(
            site.lock()
                .map_err(|e| e.to_string())?
                .iter()
                .find(|e| e.starts_with("/check"))
                .cloned()
                .unwrap_or_default(),
            "/check [fromrevisit=1]",
        )?;
        // The user closes the first tab, whose cookie store revisits were reading, and logs in
        // again in another; the next revisit still carries the user's cookie.
        engine.destroy(ViewId(1));
        engine.navigate(ViewId(3), &format!("http://news.localhost:{port}/set"));
        pump_until("the login after closing the first tab", || {
            count("/set") == 2
        })?;
        let stories = count("/story");
        engine.create(ViewId(5), ViewKind::Revisit, &story);
        pump_until("the revisit after closing the first tab", || {
            count("/story") > stories
        })?;
        let third = site
            .lock()
            .map_err(|e| e.to_string())?
            .iter()
            .rfind(|e| e.starts_with("/story"))
            .cloned()
            .unwrap_or_default();
        engine.destroy(ViewId(5));
        expect(third.contains("seen=1").to_string(), "true").map_err(|e| format!("{e}: {third}"))
    }

    fn noise_25() -> Outcome {
        use browser_core::JobResult;
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (mut engine, rx, channel, _profile) = noise_rig(dir.path())?;
        let (port, _site) = serve_logged(|path, _| match path {
            "/frame" => (
                String::new(),
                "text/html",
                "<!doctype html><body><a href=\"https://shop.example/offer\">Shop now</a>\
                 <a href=\"/same\">Same site</a></body>"
                    .into(),
            ),
            "/widget" => (
                String::new(),
                "text/html",
                "<!doctype html><body><a href=\"https://adclick.example/c?id=7\">Shop</a></body>"
                    .into(),
            ),
            "/story" => (
                String::new(),
                "text/html",
                format!(
                    "<!doctype html><body><p>News</p><iframe width=\"300\" height=\"250\" \
                     src=\"http://ads.localhost:{p}/frame\"></iframe></body>",
                    p = PAGE.load(std::sync::atomic::Ordering::SeqCst),
                ),
            ),
            "/tab-story" => (
                String::new(),
                "text/html",
                format!(
                    "<!doctype html><body><p>News</p><iframe width=\"300\" height=\"250\" \
                     src=\"http://ads.localhost:{p}/frame\"></iframe><iframe width=\"300\" \
                     height=\"250\" src=\"http://embed.localhost:{p}/widget\"></iframe></body>",
                    p = PAGE.load(std::sync::atomic::Ordering::SeqCst),
                ),
            ),
            _ => (String::new(), "text/plain", "ok".into()),
        })?;
        PAGE.store(port, std::sync::atomic::Ordering::SeqCst);
        let blocker = browser_core::adblock::AdBlocker::from_default_rules("||ads.localhost^\n");
        engine.set_blocker(std::rc::Rc::new(std::cell::RefCell::new(blocker)));
        set_revisits(
            &mut engine,
            dir.path(),
            &channel,
            &[port],
            &["news.localhost", "ads.localhost"],
        );
        let story = format!("http://news.localhost:{port}/story");
        // A tab blocks the ad frame, and a link in a frame it allows is never sent from a tab.
        engine.create(
            ViewId(3),
            ViewKind::Tab,
            &format!("http://news.localhost:{port}/tab-story"),
        );
        pump_until("the tab's allowed frame", || {
            _site
                .lock()
                .map(|l| l.iter().any(|e| e.starts_with("/widget")))
                .unwrap_or(false)
        })?;
        let settle = Instant::now() + Duration::from_secs(5);
        pump_until("the tab to settle", || Instant::now() > settle).ok();
        while let Ok(msg) = rx.try_recv() {
            if let Msg::Core(AppEvent::Job(job @ JobResult::AdsFound { .. })) = msg {
                return Err(format!("a tab sent ads: {job:?}"));
            }
        }
        engine.destroy(ViewId(3));
        let view = ViewId(2);
        engine.create(view, ViewKind::Revisit, &story);
        let found = wait_job(&rx, "ads from the revisit's frame", |j| {
            matches!(j, JobResult::AdsFound { .. })
        })?;
        engine.destroy(view);
        let JobResult::AdsFound { page, ads } = found else {
            return Err("not an ad".into());
        };
        expect(page, &story)?;
        expect(
            ads.iter()
                .map(|a| {
                    format!(
                        "{} {} {}",
                        a.link,
                        a.text.as_deref().unwrap_or("-"),
                        a.frame.as_deref().unwrap_or("-")
                    )
                })
                .collect::<Vec<_>>()
                .join(" | "),
            &format!("https://shop.example/offer Shop now http://ads.localhost:{port}/frame"),
        )
    }

    static TARGET: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);
    static PAGE: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);
    static UDP: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);

    /// The ad network for NOISE-05: `/set` gives the user a cookie in their own tab, `/c` is
    /// the ad's link (it sets `adid` and redirects to the advertiser), `/landing` is the
    /// advertiser, and `/check` shows which cookies the user's profile holds afterwards. Each
    /// request is logged as `<host><path> [<cookie>] <referer> <sec-fetch-user>`.
    fn click_server() -> Result<(u16, RequestLog), String> {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = std::sync::Arc::clone(&log);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let Ok(reader) = stream.try_clone() else {
                    continue;
                };
                let mut reader = BufReader::new(reader);
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    continue;
                }
                let mut headers = std::collections::BTreeMap::new();
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
                        break;
                    }
                    if let Some((k, v)) = h.split_once(':') {
                        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
                    }
                }
                let path = line.split_whitespace().nth(1).unwrap_or("/").to_owned();
                if path == "/favicon.ico" {
                    continue;
                }
                let host = headers
                    .get("host")
                    .and_then(|h| h.split(':').next())
                    .unwrap_or_default()
                    .to_owned();
                let get = |k: &str| headers.get(k).cloned().unwrap_or_else(|| "-".into());
                seen.lock()
                    .map(|mut l| {
                        l.push(format!(
                            "{host}{path} [{}] {} {}",
                            headers.get("cookie").cloned().unwrap_or_default(),
                            get("referer"),
                            get("sec-fetch-user")
                        ))
                    })
                    .ok();
                let extra = match path.as_str() {
                    "/set" => "Set-Cookie: uid=1; Path=/; Max-Age=3600\r\n".to_owned(),
                    "/c" => format!(
                        "Location: http://shop.localhost:{port}/landing\r\nSet-Cookie: adid=7; Path=/; Max-Age=3600\r\n"
                    ),
                    _ => String::new(),
                };
                let status = if path == "/c" { "302 Found" } else { "200 OK" };
                // A news page with an ad in a cross-site frame; the ad opens in a new window.
                // Another ad of the same network comes first, in a frame of the same origin.
                let body = match path.as_str() {
                    "/story" => format!(
                        "<!doctype html><body style='margin:0'><p>News</p><iframe src='http://adframe.localhost:{port}/other' width='300' height='250' style='border:0'></iframe><iframe src='http://adframe.localhost:{port}/frame' width='300' height='250' style='border:0'></iframe></body>"
                    ),
                    "/other" => format!(
                        "<!doctype html><body style='margin:0'><a href='http://ads.localhost:{port}/decoy' target='_blank' style='display:block;width:300px;height:250px'>Other ad</a></body>"
                    ),
                    "/frame" => format!(
                        "<!doctype html><body style='margin:0'><a href='http://ads.localhost:{port}/c' target='_blank' style='display:block;width:300px;height:250px'>Ad</a></body>"
                    ),
                    // Ad tags write the creative into a same-origin frame with no address.
                    "/friendly" => format!(
                        "<!doctype html><body style='margin:0'><p>News</p><iframe width='300' height='250' style='border:0' srcdoc=\"<body style='margin:0'><a href='http://ads.localhost:{port}/c' target='_blank' style='display:block;width:300px;height:250px'>Ad</a></body>\"></iframe></body>"
                    ),
                    _ => "ok".to_owned(),
                };
                let mut out = &stream;
                let _ = write!(
                    out,
                    "HTTP/1.1 {status}\r\n{extra}Content-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        Ok((port, log))
    }

    fn noise_05() -> Outcome {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (mut engine, rx, channel, _profile) = noise_rig(dir.path())?;
        let (port, log) = click_server()?;
        let lines = || log.lock().map(|l| l.clone()).unwrap_or_default();
        // The user's own tab holds a cookie for the ad network.
        engine.navigate(ViewId(1), &format!("http://ads.localhost:{port}/set"));
        pump_until("the user's cookie", || {
            lines().iter().any(|l| l.starts_with("ads.localhost/set"))
        })?;
        set_revisits(
            &mut engine,
            dir.path(),
            &channel,
            &[port],
            &["ads.localhost", "shop.localhost"],
        );
        let click = ViewId(2);
        engine.create_click(
            click,
            &format!("http://ads.localhost:{port}/c"),
            &format!("http://news.localhost:{port}/story"),
        );
        // The controller learns where the click went from the view's address.
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut landed = None;
        while landed.is_none() && Instant::now() < deadline {
            while let Ok(msg) = rx.try_recv() {
                if let Msg::Core(AppEvent::Engine(view, EngineEvent::UrlChanged(url))) = msg {
                    if view == click && url.contains("/landing") {
                        landed = Some(url);
                    }
                }
            }
            pump_once();
        }
        expect(
            landed.unwrap_or_default(),
            &format!("http://shop.localhost:{port}/landing"),
        )?;
        engine.destroy(click);
        // The cookie the ad network set during the click is the user's now.
        engine.navigate(ViewId(1), &format!("http://ads.localhost:{port}/check"));
        pump_until("the check", || {
            lines().iter().any(|l| l.starts_with("ads.localhost/check"))
        })?;
        let referrer = format!("http://news.localhost:{port}/");
        let got: Vec<String> = lines()
            .into_iter()
            .filter(|l| !l.starts_with("ads.localhost/set"))
            .map(|l| {
                l.replace(&referrer, "<page>")
                    .replace(&format!("http://ads.localhost:{port}/"), "<ads>")
            })
            .collect();
        expect(
            got.join(" | "),
            "ads.localhost/c [uid=1] <page> ?1 | shop.localhost/landing [] <page> ?1 | ads.localhost/check [uid=1; adid=7] - ?1",
        )
    }

    fn noise_28_friendly_frame() -> Outcome {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (mut engine, rx, channel, _profile) = noise_rig(dir.path())?;
        let (port, log) = click_server()?;
        let lines = || log.lock().map(|l| l.clone()).unwrap_or_default();
        set_revisits(
            &mut engine,
            dir.path(),
            &channel,
            &[port],
            &["news.localhost", "ads.localhost", "shop.localhost"],
        );
        let view = ViewId(2);
        engine.create(
            view,
            ViewKind::Revisit,
            &format!("http://news.localhost:{port}/friendly"),
        );
        pump_until("the page", || {
            lines()
                .iter()
                .any(|l| l.starts_with("news.localhost/friendly"))
        })?;
        let settle = Instant::now() + Duration::from_secs(2);
        while Instant::now() < settle {
            pump_once();
        }
        let link = format!("http://ads.localhost:{port}/c");
        engine.revisit_click(view, None, &link);
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut opened = None;
        while opened.is_none() && Instant::now() < deadline {
            while let Ok(msg) = rx.try_recv() {
                if let Msg::Core(AppEvent::Engine(v, EngineEvent::NewWindowRequested(url))) = msg {
                    if v == view {
                        opened = Some(url);
                    }
                }
            }
            pump_once();
        }
        engine.destroy(view);
        expect(opened.ok_or("the click opened nothing")?, &link)
    }

    fn noise_28() -> Outcome {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (mut engine, rx, channel, _profile) = noise_rig(dir.path())?;
        let (port, log) = click_server()?;
        let lines = || log.lock().map(|l| l.clone()).unwrap_or_default();
        set_revisits(
            &mut engine,
            dir.path(),
            &channel,
            &[port],
            &[
                "news.localhost",
                "adframe.localhost",
                "ads.localhost",
                "shop.localhost",
            ],
        );
        let view = ViewId(2);
        let frame = format!("http://adframe.localhost:{port}/frame");
        engine.create(
            view,
            ViewKind::Revisit,
            &format!("http://news.localhost:{port}/story"),
        );
        pump_until("the ad frame", || {
            lines()
                .iter()
                .any(|l| l.starts_with("adframe.localhost/frame"))
        })?;
        let settle = Instant::now() + Duration::from_secs(1);
        while Instant::now() < settle {
            pump_once();
        }
        engine.revisit_click(
            view,
            Some(&frame),
            &format!("http://ads.localhost:{port}/c"),
        );
        // The ad opens a new window; the controller loads it in the same view, from the frame.
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut opened = None;
        while opened.is_none() && Instant::now() < deadline {
            while let Ok(msg) = rx.try_recv() {
                if let Msg::Core(AppEvent::Engine(v, EngineEvent::NewWindowRequested(url))) = msg {
                    if v == view {
                        opened = Some(url);
                    }
                }
            }
            pump_once();
        }
        let opened = opened.ok_or("the click opened nothing")?;
        expect(opened.clone(), &format!("http://ads.localhost:{port}/c"))?;
        engine.navigate_from(view, &opened, &frame);
        pump_until("the advertiser", || {
            lines()
                .iter()
                .any(|l| l.starts_with("shop.localhost/landing"))
        })?;
        engine.destroy(view);
        let got: Vec<String> = lines()
            .into_iter()
            .filter(|l| l.starts_with("ads.localhost") || l.starts_with("shop.localhost"))
            .map(|l| l.replace(&format!("http://adframe.localhost:{port}/"), "<frame>"))
            .collect();
        expect(
            got.join(" | "),
            "ads.localhost/c [] <frame> ?1 | shop.localhost/landing [] <frame> ?1",
        )
    }

    fn noise_13() -> Outcome {
        use browser_core::JobResult;
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (mut engine, rx, _channel, _profile) = noise_rig(dir.path())?;
        let page = r#"<!doctype html><body><div class="ad-slot"><a href="https://ads.example/again">Again</a></div></body>"#;
        let port = serve_pages(vec![("/story", page)])?;
        let url = format!("http://news.localhost:{port}/story");
        set_revisits(
            &mut engine,
            dir.path(),
            &_channel,
            &[port],
            &["news.localhost"],
        );
        let view = ViewId(2);
        engine.create(view, ViewKind::Revisit, &url);
        let found = wait_job(&rx, "ads from the revisit", |j| {
            matches!(j, JobResult::AdsFound { .. })
        })?;
        let JobResult::AdsFound { page, ads } = found else {
            return Err("not an ad".into());
        };
        expect(
            format!("{page} {}", ads[0].link),
            &format!("{url} https://ads.example/again"),
        )?;
        expect(
            format!("{:?}", engine.shown_and_muted(view)),
            "Some((false, true))",
        )?;
        engine.destroy(view);
        expect(format!("{:?}", engine.shown_and_muted(view)), "None")?;
        // The next due site right after: WebView2 refuses a new environment on the revisit
        // profile while the last one's browser is still exiting, so this one must still load.
        let next = ViewId(3);
        engine.create(next, ViewKind::Revisit, &url);
        wait_job(&rx, "ads from the back-to-back revisit", |j| {
            matches!(j, JobResult::AdsFound { .. })
        })?;
        engine.destroy(next);
        Ok(())
    }

    fn noise_01_frames() -> Outcome {
        use browser_core::JobResult;
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (mut engine, rx, _channel, _profile) = noise_rig(dir.path())?;
        let top = r#"<!doctype html><body><iframe src="/frame"></iframe><div class="ad-slot" id="late"></div><div class="ad-slot"><a href="https://ads.example/twice">Same</a></div><div class="ad-slot"><a href="https://ads.example/twice">Same</a></div><script>setTimeout(() => { const a = document.createElement('a'); a.href = 'https://ads.example/late'; a.textContent = 'Late'; document.getElementById('late').appendChild(a); }, 1500);</script></body>"#;
        let frame = r#"<!doctype html><body><div class="ad-slot"><a href="https://ads.example/framed">In a frame</a></div></body>"#;
        let port = serve_pages(vec![("/story", top), ("/frame", frame)])?;
        let url = format!("http://news.localhost:{port}/story");
        engine.navigate(ViewId(1), &url);
        let mut seen = std::collections::BTreeMap::new();
        while seen.len() < 3 {
            let JobResult::AdsFound { page, ads } = wait_job(&rx, "collected ads", |j| {
                matches!(j, JobResult::AdsFound { .. })
            })?
            else {
                continue;
            };
            for ad in ads {
                *seen
                    .entry(format!(
                        "{} on {}",
                        ad.link,
                        if page == url { "top" } else { &page }
                    ))
                    .or_insert(0) += 1;
            }
        }
        let shown: Vec<String> = seen.iter().map(|(k, n)| format!("{k} x{n}")).collect();
        expect(
            shown.join(", "),
            "https://ads.example/framed on top x1, https://ads.example/late on top x1, https://ads.example/twice on top x1",
        )
    }

    fn noise_01() -> Outcome {
        use browser_core::{JobResult, ProfileOps};
        use rusty_browser::engine::profile::Profile;
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (tx, rx) = mpsc::channel();
        let controls = win::create_main_window(tx.clone()).map_err(|e| e.to_string())?;
        let environment = engine::create_muted_environment(&dir.path().join("Profile"))
            .map_err(|e| e.to_string())?;
        let sink = EventSink::new(tx, controls.main);
        let mut engine = WebEngine::new(environment, controls.main, sink.clone());
        engine.set_bounds(win::content_rect(&controls));
        let mut profile = Profile::new(engine.shared_profile(), sink.clone());
        let channel =
            rusty_browser::noise_server::start(dir.path(), sink).map_err(|e| e.to_string())?;
        let rules = "##.ad-slot\n";
        let blocker = browser_core::adblock::AdBlocker::from_default_rules(rules);
        let keys = browser_core::companion::keys([rules]);
        let generic = browser_core::companion::generic([rules]);
        let code = |url: &str| blocker.host_code(url);
        let paused = std::collections::BTreeSet::new();
        let adblock_dir = dir.path().join("adblock");
        std::fs::create_dir_all(&adblock_dir).map_err(|e| e.to_string())?;
        let generated = browser_core::companion::write(
            &adblock_dir,
            &browser_core::companion::Input {
                keys: &keys,
                code: &code,
                paused: &paused,
                generic: &generic,
                library: &|n| blocker.scriptlet_library(n),
            },
        )?;
        std::fs::write(
            generated.join(browser_core::noise::CHANNEL_FILE),
            channel.json(),
        )
        .map_err(|e| e.to_string())?;
        let view = ViewId(1);
        engine.create(view, ViewKind::Tab, "about:blank");
        profile.add(&browser_core::companion::id(), &generated);
        match wait_job(&rx, "the companion", |j| {
            matches!(j, JobResult::Added { .. })
        })? {
            JobResult::Added { result: Ok(()), .. } => {}
            other => return Err(format!("companion add: {other:?}")),
        }
        // A second box is a widget of several ads, its disclosure link first.
        let page = r#"<!doctype html><body><div class="ad-slot"><a href="https://ads.example/click?id=1">Buy  now</a></div><p>news</p><div class="ad-slot"><a href="https://widgets.example/what-is">What is</a><a href="https://ads.example/click?id=2">Shoes</a><a href="https://ads.example/click?id=3">Hats</a></div></body>"#;
        let port = serve_pages(vec![("/story", page)])?;
        let url = format!("http://news.localhost:{port}/story");
        engine.navigate(view, &url);
        let found = wait_job(&rx, "the collected ad", |j| {
            matches!(j, JobResult::AdsFound { .. })
        })?;
        let JobResult::AdsFound { page, ads } = found else {
            return Err("not an ad".into());
        };
        expect(
            format!("{page} {} {:?}", ads[0].link, ads[0].text),
            &format!("{url} https://ads.example/click?id=1 Some(\"Buy now\")"),
        )?;
        expect(
            ads.iter()
                .map(|a| format!("{} {:?}", a.link, a.text))
                .collect::<Vec<_>>()
                .join(" | "),
            "https://ads.example/click?id=1 Some(\"Buy now\") | https://widgets.example/what-is Some(\"What is\") | https://ads.example/click?id=2 Some(\"Shoes\") | https://ads.example/click?id=3 Some(\"Hats\")",
        )?;
        // A post without the secret: refused, and nothing reaches the controller.
        use std::io::{Read, Write};
        let mut forged =
            std::net::TcpStream::connect(("127.0.0.1", channel.port)).map_err(|e| e.to_string())?;
        let body = r#"{"page":"https://evil.example/","ads":[{"link":"https://ads.example/x"}]}"#;
        write!(
            forged,
            "POST /ads HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .map_err(|e| e.to_string())?;
        let mut answer = String::new();
        forged
            .read_to_string(&mut answer)
            .map_err(|e| e.to_string())?;
        expect(
            answer.lines().next().unwrap_or_default().to_owned(),
            "HTTP/1.1 404 Not Found",
        )?;
        match wait_job(&rx, "no forged ad", |j| {
            matches!(j, JobResult::AdsFound { .. })
        }) {
            Ok(j) => Err(format!("a forged post got through: {j:?}")),
            Err(_) => Ok(()),
        }
    }

    fn flt_16() -> Outcome {
        use std::cell::RefCell;
        use std::rc::Rc;
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        // A copy in uBlock Origin's layout with one stand-in (synthetic, not uBO's code).
        let copy = dir.path().join("copy");
        let war = copy.join("web_accessible_resources");
        std::fs::create_dir_all(copy.join("js")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&war).map_err(|e| e.to_string())?;
        std::fs::write(
            copy.join("js/redirect-resources.js"),
            "export default new Map([\n    [ 'googlesyndication_adsbygoogle.js', {\n    } ],\n]);\n",
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(
            war.join("googlesyndication_adsbygoogle.js"),
            "window.adsbygoogle = { standIn: true, push() {} };",
        )
        .map_err(|e| e.to_string())?;
        let json =
            serde_json::to_vec(&browser_core::ubo::convert(&copy)).map_err(|e| e.to_string())?;
        let mut blocker = browser_core::adblock::AdBlocker::from_rules(
            "/ads/adsbygoogle.js$script,redirect=googlesyndication_adsbygoogle.js\n/ads/plain.js\n",
        );
        blocker.set_resources(&json)?;
        let (mut engine, rx) = engine_with_events(&dir.path().join("profile"))?;
        engine.set_blocker(Rc::new(RefCell::new(blocker)));
        let page = r#"<!doctype html><title>stand-in</title>
<script src="/ads/adsbygoogle.js"></script><script src="/ads/plain.js" onerror="window.plainFailed = true"></script>"#;
        let (base, hits) = serve_counting(page)?;
        let view = ViewId(1);
        engine.create(view, ViewKind::Tab, &format!("{base}/"));
        wait_for(&rx, view, "load", |e| {
            matches!(e, EngineEvent::LoadFinished { ok: true })
        })?;
        engine.eval(
            view,
            "window.ipc.postMessage(JSON.stringify([window.adsbygoogle && window.adsbygoogle.standIn, window.plainFailed === true, window.loaded === true]))",
        );
        let (_, seen) = wait_ipc(&rx, view, "the page state")?;
        expect(seen, "[true,true,false]")?;
        let asked = hits.lock().map_err(|e| e.to_string())?.clone();
        if asked.iter().any(|p| p.starts_with("/ads/")) {
            return Err(format!("the server saw {asked:?}"));
        }
        Ok(())
    }

    fn adb_01() -> Outcome {
        use std::cell::RefCell;
        use std::rc::Rc;
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (mut engine, rx) = engine_with_events(dir.path())?;
        let rules = "/ads/blocked.js\nlocalhost##.ad-banner\n";
        let blocker = Rc::new(RefCell::new(browser_core::adblock::AdBlocker::from_rules(
            rules,
        )));
        engine.set_blocker(Rc::clone(&blocker));
        let page = r#"<!doctype html><title>ads</title><div class="ad-banner">AD</div><div id="content">news</div>
<script src="/ads/blocked.js"></script><script src="/app.js"></script>"#;
        let (base, hits) = serve_counting(page)?;
        let view = ViewId(1);
        let url = format!("{base}/");
        engine.create(view, ViewKind::Tab, &url);
        wait_for(&rx, view, "load", |e| {
            matches!(e, EngineEvent::LoadFinished { ok: true })
        })?;
        engine.eval(view, "fetch('/ads/blocked.js').then(r => r.status + ':' + r.statusText, e => 'error:' + e).then(s => window.ipc.postMessage(s + '|' + (window.loaded === true)))");
        let (_, status) = wait_ipc(&rx, view, "the blocked fetch")?;
        expect(status, "error:TypeError: Failed to fetch|true")?;
        let asked = hits.lock().map_err(|e| e.to_string())?.clone();
        if asked.iter().any(|p| p.starts_with("/ads/")) || !asked.iter().any(|p| p == "/app.js") {
            return Err(format!("the server saw {asked:?}"));
        }
        Ok(())
    }

    fn noise_23() -> Outcome {
        use rusty_browser::win::popup::{Anchor, button_rect};
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (mut engine, rx) = engine_with_events(dir.path())?;
        engine.set_activate_popups(false);
        let view = ViewId(5);
        engine.create(view, ViewKind::Widget, &Page::Shield.serve_url());
        let window = engine.popup_window(view).ok_or("no widget window")?;
        let mut rect = windows::Win32::Foundation::RECT::default();
        // SAFETY: a valid out-pointer and our own live window.
        unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowRect(window, &mut rect) }
            .map_err(|e| e.to_string())?;
        let shield = button_rect(Anchor::Shield);
        expect(
            format!("{} {}", rect.left, rect.top),
            &format!("{} {}", shield.left, shield.bottom),
        )?;
        // It asks for its data and reports its size, as an internal page.
        let mut asked = false;
        let mut sized = false;
        while !(asked && sized) {
            let (source, body) = wait_ipc(&rx, view, "the widget's query and size")?;
            expect(
                source
                    .starts_with(browser_core::internal::ORIGIN)
                    .to_string(),
                "true",
            )?;
            asked |= body == r#"{"cmd":"getShield"}"#;
            sized |= body.contains("popupSize");
        }
        let reply = ipc::Reply::Shield {
            site: "news.example".into(),
            paused: false,
            page: ipc::Counts {
                blocked: 9,
                clicked: 1,
            },
            today: ipc::Counts {
                blocked: 40,
                clicked: 3,
            },
            all: ipc::Counts {
                blocked: 1200,
                clicked: 77,
            },
            top: vec![
                ipc::TopRow {
                    host: "ads.example".into(),
                    count: 3,
                },
                ipc::TopRow {
                    host: "t.example".into(),
                    count: 2,
                },
            ],
            clicking: true,
            waiting: 2,
            next_click_at: Some(1_700_000_090_000),
            sites_due: 1,
            lists: vec![
                ipc::ListRow {
                    title: "EasyList".into(),
                    updated_at: 1_700_000_000_000,
                },
                ipc::ListRow {
                    title: "Mine".into(),
                    updated_at: 0,
                },
            ],
        };
        engine.eval(view, &ipc::reply_script(&reply));
        engine.eval(
            view,
            "const q = (id) => document.getElementById(id); window.ipc.postMessage([q('site').textContent, ...['page', 'today', 'all'].map(s => q(s + '-blocked').textContent + '/' + q(s + '-clicked').textContent), [...q('top').children].map(li => li.textContent).join(','), q('noise').textContent.replace(/next click [^·]+/, 'next click <time>'), q('pause').checked, q('click').checked, [...q('lists').children].map(li => li.children[0].textContent + (li.children[1].textContent === 'not downloaded yet' ? ' (none)' : '')).join(',')].join('|'))",
        );
        let shown = loop {
            let (_, body) = wait_ipc(&rx, view, "the shown widget")?;
            if !body.contains("popupSize") {
                break body;
            }
        };
        expect(
            shown,
            "news.example|9/1|40/3|1200/77|ads.example3,t.example2|Clicking on · 2 ads waiting · next click <time>· 1 site due for a revisit|false|true|EasyList,Mine (none)",
        )?;
        // The switches and links send their commands.
        // Its size reports come and go as it redraws; commands are what is checked here.
        let command = |what: &str| -> Result<String, String> {
            loop {
                let (_, body) = wait_ipc(&rx, view, what)?;
                if !body.contains("popupSize") {
                    return Ok(body);
                }
            }
        };
        engine.eval(view, "document.getElementById('pause').click()");
        expect(command("pause")?, r#"{"cmd":"togglePause"}"#)?;
        engine.eval(view, "document.getElementById('click').click()");
        expect(
            command("click ads")?,
            r#"{"cmd":"setNoise","key":"click","value":"false"}"#,
        )?;
        engine.eval(view, "document.getElementById('open-vault').click()");
        expect(
            command("vault link")?,
            r#"{"cmd":"openFromWidget","page":"vault"}"#,
        )?;
        engine.destroy(view);
        expect(engine.popup_window(view).is_none().to_string(), "true")
    }

    fn noise_22() -> Outcome {
        use std::cell::RefCell;
        use std::rc::Rc;
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (mut engine, rx) = engine_with_events(dir.path())?;
        let blocker = browser_core::adblock::AdBlocker::from_rules("/ads/\n");
        engine.set_blocker(Rc::new(RefCell::new(blocker)));
        let page = r#"<!doctype html><title>ads</title><script src="/ads/a.js"></script><img src="/ads/b.png"><img src="/ads/c.png"><iframe src="/ads/slot.html"></iframe><script src="/app.js"></script>"#;
        let (base, _hits) = serve_counting(page)?;
        let view = ViewId(1);
        engine.create(view, ViewKind::Tab, &format!("{base}/"));
        // Sum every report until the next navigation starts; then nothing more may come.
        let (mut total, mut framed) = (0u32, 0u32);
        let mut hosts = std::collections::BTreeSet::new();
        wait_for(&rx, view, "load", |e| {
            matches!(e, EngineEvent::LoadFinished { ok: true })
        })?;
        engine.navigate(view, &format!("{base}/next"));
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if Instant::now() > deadline {
                return Err("the next navigation never started".into());
            }
            let event = wait_for(&rx, view, "a block report or the next load", |e| {
                matches!(e, EngineEvent::Blocked { .. } | EngineEvent::LoadStarted)
            })?;
            match event {
                EngineEvent::Blocked { counts, frames } => {
                    framed += frames;
                    for (host, n) in counts {
                        hosts.insert(host);
                        total += n;
                    }
                }
                _ => break,
            }
        }
        expect(
            format!("{total} {hosts:?} {framed} frame"),
            "4 {\"localhost\"} 1 frame",
        )
    }

    /// Load superadblocktest.com and return its final percentage text.
    fn score(engine: &mut WebEngine, rx: &Receiver<Msg>, view: ViewId) -> Result<String, String> {
        engine.create(view, ViewKind::Tab, "https://superadblocktest.com/");
        wait_for(rx, view, "load", |e| {
            matches!(e, EngineEvent::LoadFinished { .. })
        })?;
        // The page runs its checks when its start button is pressed.
        engine.eval(view, "document.getElementById('retest').click()");
        let deadline = Instant::now() + Duration::from_secs(120);
        while Instant::now() < deadline {
            engine.eval(view, "window.ipc.postMessage('score|' + document.getElementById('scoreState').textContent.trim() + '|' + document.getElementById('percentage').textContent.trim())");
            let (_, reply) = wait_ipc(rx, view, "the score")?;
            let parts: Vec<&str> = reply.split('|').collect();
            if parts.len() == 3
                && parts[1].to_lowercase().contains("complete")
                && !parts[2].is_empty()
            {
                println!("    {}: {}", parts[1], parts[2]);
                return Ok(parts[2].to_owned());
            }
            let until = Instant::now() + Duration::from_secs(2);
            while Instant::now() < until {
                pump_once();
            }
        }
        Err("the test page never finished".into())
    }

    /// Wait `secs` while pumping messages, then return the page's visible text.
    fn page_text(
        engine: &mut WebEngine,
        rx: &Receiver<Msg>,
        view: ViewId,
        secs: u64,
    ) -> Result<String, String> {
        let until = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < until {
            pump_once();
        }
        engine.eval(view, "window.ipc.postMessage(document.body.innerText)");
        Ok(wait_ipc(rx, view, "the page text")?.1)
    }

    fn flt_online() -> Outcome {
        use browser_core::{JobResult, ProfileOps};
        use rusty_browser::engine::profile::Profile;
        use std::cell::RefCell;
        use std::rc::Rc;
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        println!(
            "    youtube.com without the blocker: {}",
            youtube_plain(&dir.path().join("plain"))?
        );
        let downloader = rusty_browser::net::UreqDownloader::default();
        let lists = dir.path().join("adblock");
        let set = browser_core::settings::Settings::default().filter_lists();
        let built = browser_core::adblock::refresh_all(
            &lists,
            &downloader,
            1,
            &set,
            browser_core::adblock::Fetch::All,
            false,
            &Default::default(),
        )?;
        let (Some(bytes), Some(resources), Some(generation)) =
            (built.engine, built.resources, built.companion)
        else {
            return Err("the refresh built no engine, resources or companion".into());
        };
        let mut blocker = browser_core::adblock::AdBlocker::default();
        blocker.set_resources(&resources)?;
        blocker.load(&bytes)?;
        let (tx, rx) = mpsc::channel();
        let controls = win::create_main_window(tx.clone()).map_err(|e| e.to_string())?;
        let environment = engine::create_muted_environment(&dir.path().join("Profile"))
            .map_err(|e| e.to_string())?;
        let sink = EventSink::new(tx, controls.main);
        let mut engine = WebEngine::new(environment, controls.main, sink.clone());
        engine.set_bounds(win::content_rect(&controls));
        engine.set_blocker(Rc::new(RefCell::new(blocker)));
        let mut profile = Profile::new(engine.shared_profile(), sink);
        let view = ViewId(1);
        engine.create(
            view,
            ViewKind::Tab,
            "https://testyourbrowser.com/ad-blocker-test",
        );
        wait_for(&rx, view, "first load", |e| {
            matches!(e, EngineEvent::LoadFinished { .. })
        })?;
        profile.add(&browser_core::companion::id(), &generation);
        match wait_job(&rx, "the companion", |j| {
            matches!(j, JobResult::Added { .. })
        })? {
            JobResult::Added { result: Ok(()), .. } => {}
            other => return Err(format!("companion add: {other:?}")),
        }
        engine.reload(view);
        wait_for(&rx, view, "testyourbrowser", |e| {
            matches!(e, EngineEvent::LoadFinished { .. })
        })?;
        // testyourbrowser.com: each signal's row is its name, a description, then the result.
        let tyb = page_text(&mut engine, &rx, view, 20)?;
        let result = |text: &str, row: &str| -> String {
            let lines: Vec<&str> = text
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect();
            lines
                .iter()
                .position(|l| *l == row)
                .and_then(|i| lines.get(i + 2))
                .map_or_else(|| "missing".to_owned(), |l| (*l).to_owned())
        };
        let signals = format!(
            "{}|{}",
            result(&tyb, "Page element filtering"),
            result(&tyb, "Advertising network request")
        );
        println!("    testyourbrowser.com: element filtering and ad network request {signals}");
        expect(signals, "Blocked|Blocked")?;
        // adblockbench.com: run its tests, then read the cosmetic results.
        engine.navigate(view, "https://adblockbench.com/");
        wait_for(&rx, view, "adblockbench", |e| {
            matches!(e, EngineEvent::LoadFinished { .. })
        })?;
        page_text(&mut engine, &rx, view, 5)?;
        engine.eval(view, "[...document.querySelectorAll('button, a')].find((b) => b.textContent.trim() === 'Run the test').click()");
        let abb = page_text(&mut engine, &rx, view, 60)?;
        let cosmetic: Vec<&str> = abb
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with("Cosmetic: "))
            .collect();
        let score = abb
            .lines()
            .map(str::trim)
            .find(|l| l.starts_with("Test complete."))
            .unwrap_or("no score");
        println!("    adblockbench.com: {score} Cosmetic results: {cosmetic:?}");
        if cosmetic.is_empty() {
            return Err("adblockbench.com showed no cosmetic results".into());
        }
        expect(
            cosmetic
                .iter()
                .filter(|c| **c != "Cosmetic: Blocked")
                .count()
                .to_string(),
            "0",
        )?;
        // YouTube: the player data a watch page starts with carries no ad slots.
        engine.navigate(view, YOUTUBE);
        wait_for(&rx, view, "youtube", |e| {
            matches!(e, EngineEvent::LoadFinished { .. })
        })?;
        let ads = youtube_ads(&mut engine, &rx, view)?;
        println!("    youtube.com with the blocker: {ads}");
        // No ad plays on the loaded video or on the clicked one, which YouTube loads in the page
        // and which plays an ad without the blocker. The ad fields are printed, not asserted:
        // YouTube's responses vary between runs while no ad plays.
        let clean = ads.contains(" | click /watch") && !ads.contains("ad-showing=true");
        // weather.com: printed, not asserted. Its Admiral loader shows an "ad blocker" message
        // when its servers are blocked, and Admiral itself detects blocked ads when they are not;
        // a known limitation, not a FLT-19 trace (2026-12-29 diagnosis).
        engine.navigate(view, "https://weather.com/");
        wait_for(&rx, view, "weather.com", |e| {
            matches!(e, EngineEvent::LoadFinished { .. })
        })?;
        let walls = ad_block_walls(&page_text(&mut engine, &rx, view, 20)?);
        println!("    weather.com ad-blocker messages: {walls:?}");
        expect(clean.to_string(), "true")
    }

    /// The lines of a page's text that ask about an ad blocker.
    fn ad_block_walls(text: &str) -> Vec<String> {
        text.lines()
            .map(str::trim)
            .filter(|l| {
                let l = l.to_lowercase();
                [
                    "ad block",
                    "adblock",
                    "ad-block",
                    "ad blocker",
                    "disable your ad",
                    "allowlist",
                    "whitelist",
                ]
                .iter()
                .any(|k| l.contains(k))
            })
            .map(|l| l.chars().take(160).collect())
            .collect()
    }

    const YOUTUBE: &str = "https://www.youtube.com/watch?v=dQw4w9WgXcQ";

    /// What the watch page shows: ad fields in the player's current data, and whether the player
    /// is showing an ad, first on the loaded page, then after clicking a suggested video, which
    /// YouTube loads in the page with a fetch.
    fn youtube_ads(
        engine: &mut WebEngine,
        rx: &Receiver<Msg>,
        view: ViewId,
    ) -> Result<String, String> {
        const READ: &str = "(() => { const p = document.getElementById('movie_player'); \
            const r = (p && p.getPlayerResponse && p.getPlayerResponse()) || window.ytInitialPlayerResponse || {}; \
            const f = ['adPlacements', 'playerAds', 'adSlots'].filter((k) => r[k] !== undefined && !(Array.isArray(r[k]) && r[k].length === 0)); \
            const showing = !!(p && p.classList.contains('ad-showing')); \
            window.ipc.postMessage(location.pathname + location.search + ' fields=[' + f.join(' ') + '] ad-showing=' + showing); })()";
        let mut out = Vec::new();
        page_text(engine, rx, view, 12)?;
        engine.eval(view, READ);
        out.push(wait_ipc(rx, view, "the player data")?.1);
        engine.eval(
            view,
            "(() => { const a = document.querySelector('ytd-watch-next-secondary-results-renderer a[href^=\"/watch\"], #related a[href^=\"/watch\"]'); \
             window.ipc.postMessage(a ? 'click ' + a.getAttribute('href') : 'no suggestion'); if (a) a.click(); })()",
        );
        out.push(wait_ipc(rx, view, "the click")?.1);
        page_text(engine, rx, view, 12)?;
        engine.eval(view, READ);
        out.push(wait_ipc(rx, view, "the player data")?.1);
        Ok(out.join(" | "))
    }

    /// The same check without the blocker, printed to show the page does carry ads there.
    fn youtube_plain(profile: &Path) -> Result<String, String> {
        let (mut engine, rx) = engine_with_events(profile)?;
        engine.create(ViewId(1), ViewKind::Tab, YOUTUBE);
        wait_for(&rx, ViewId(1), "youtube", |e| {
            matches!(e, EngineEvent::LoadFinished { .. })
        })?;
        youtube_ads(&mut engine, &rx, ViewId(1))
    }

    fn adb_online() -> Outcome {
        use std::cell::RefCell;
        use std::rc::Rc;
        let percent = |s: &str| {
            s.trim_end_matches('%')
                .trim()
                .parse::<f64>()
                .map_err(|e| format!("{s:?}: {e}"))
        };
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let (mut plain, rx) = engine_with_events(&dir.path().join("plain"))?;
        let without = percent(&score(&mut plain, &rx, ViewId(1))?)?;
        drop(plain);
        let downloader = rusty_browser::net::UreqDownloader::default();
        let lists = dir.path().join("adblock");
        let set = browser_core::settings::Settings::default().filter_lists();
        let built = browser_core::adblock::refresh_all(
            &lists,
            &downloader,
            1,
            &set,
            browser_core::adblock::Fetch::All,
            false,
            &Default::default(),
        )?;
        let Some(bytes) = built.engine else {
            return Err("no engine built".into());
        };
        let Some(resources) = built.resources else {
            return Err("no uBlock Origin resources".into());
        };
        let count = serde_json::from_slice::<Vec<serde_json::Value>>(&resources)
            .map_err(|e| e.to_string())?
            .len();
        let tag = browser_core::ubo::current_copy(&lists)
            .map(|(t, _)| t)
            .unwrap_or_default();
        println!("    uBlock Origin {tag}: {count} scriptlets and stand-ins");
        let failed: Vec<&browser_core::adblock::ListStatus> =
            built.rows.iter().filter(|r| r.error.is_some()).collect();
        if !failed.is_empty() {
            return Err(format!("lists failed: {failed:?}"));
        }
        let mut blocker = browser_core::adblock::AdBlocker::default();
        blocker.set_resources(&resources)?;
        blocker.load(&bytes)?;
        let (mut engine, rx) = engine_with_events(&dir.path().join("blocking"))?;
        engine.set_blocker(Rc::new(RefCell::new(blocker)));
        let with = percent(&score(&mut engine, &rx, ViewId(1))?)?;
        println!("    without the blocker {without}%, with the default lists {with}%");
        if with > without {
            Ok(())
        } else {
            Err(format!("{with}% is not above {without}%"))
        }
    }

    /// A local site: `/login` sets a cookie for an hour; every page's title is the Cookie header
    /// it was sent.
    fn serve_cookies() -> Result<String, String> {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut stream = stream;
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]).into_owned();
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_owned();
                let cookie = request
                    .lines()
                    .find_map(|l| {
                        l.strip_prefix("Cookie: ")
                            .or_else(|| l.strip_prefix("cookie: "))
                    })
                    .unwrap_or("none")
                    .to_owned();
                let set = if path == "/login" {
                    "Set-Cookie: session=signed-in; Max-Age=3600; Path=/\r\n"
                } else {
                    ""
                };
                let html = format!("<!doctype html><title>cookie={cookie}</title>");
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n{set}Content-Length: {}\r\nConnection: close\r\n\r\n{html}",
                    html.len()
                );
            }
        });
        Ok(format!("http://localhost:{port}"))
    }

    fn sess_02() -> Outcome {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let base = serve_cookies()?;
        {
            let (mut engine, rx) = engine_with_events(dir.path())?;
            let view = ViewId(1);
            engine.create(view, ViewKind::Tab, &format!("{base}/login"));
            wait_for(&rx, view, "signed in", |e| {
                *e == EngineEvent::TitleChanged("cookie=none".into())
            })?;
            engine.navigate(view, &format!("{base}/inbox"));
            wait_for(&rx, view, "cookie sent before the restart", |e| {
                *e == EngineEvent::TitleChanged("cookie=session=signed-in".into())
            })?;
            engine.destroy(view);
            // Dropping the engine shuts the browser down, as closing the window does.
        }
        // Give the old browser process time to exit and write its profile.
        let until = Instant::now() + Duration::from_secs(3);
        while Instant::now() < until {
            pump_once();
        }
        let (mut engine, rx) = engine_with_events(dir.path())?;
        let view = ViewId(1);
        engine.create(view, ViewKind::Tab, &format!("{base}/inbox"));
        wait_for(&rx, view, "cookie sent after the restart", |e| {
            *e == EngineEvent::TitleChanged("cookie=session=signed-in".into())
        })?;
        Ok(())
    }
}
