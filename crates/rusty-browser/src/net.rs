//! The browser's own downloads (PRIV-02, EXT-10).

use std::time::Duration;

use browser_core::install::{Downloader, Fetched, NetError};

/// What the browser sends as its user agent on its own downloads (PRIV-02).
pub fn user_agent() -> String {
    format!("RustyBrowser/{}", env!("CARGO_PKG_VERSION"))
}

/// Downloads with ureq: no cookie store, a 60-second budget for the whole request, and the
/// size limit enforced while reading (EXT-10).
#[derive(Debug, Clone)]
pub struct UreqDownloader {
    agent: ureq::Agent,
}

impl Default for UreqDownloader {
    fn default() -> Self {
        Self::new(Duration::from_secs(60))
    }
}

impl UreqDownloader {
    pub fn new(timeout: Duration) -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(timeout))
            .user_agent(user_agent())
            .build();
        Self {
            agent: config.into(),
        }
    }
}

impl Downloader for UreqDownloader {
    fn fetch(
        &self,
        url: &str,
        if_none_match: Option<&str>,
        max_bytes: u64,
    ) -> Result<Fetched, NetError> {
        let mut request = self.agent.get(url);
        if let Some(etag) = if_none_match {
            request = request.header("If-None-Match", etag);
        }
        let mut response = request.call().map_err(|e| net_error(e, max_bytes))?;
        let status = response.status().as_u16();
        if status == 304 && if_none_match.is_some() {
            return Ok(Fetched::NotModified);
        }
        if status != 200 {
            return Err(NetError::Status(status));
        }
        let etag = response
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let bytes = response
            .body_mut()
            .with_config()
            .limit(max_bytes)
            .read_to_vec()
            .map_err(|e| net_error(e, max_bytes))?;
        Ok(Fetched::Body { bytes, etag })
    }
}

fn net_error(error: ureq::Error, max_bytes: u64) -> NetError {
    match error {
        ureq::Error::StatusCode(code) => NetError::Status(code),
        ureq::Error::BodyExceedsLimit(_) => NetError::TooLarge {
            limit_mib: max_bytes / (1024 * 1024),
        },
        ureq::Error::Timeout(_) => NetError::Other("timed out".into()),
        other => NetError::Other(other.to_string()),
    }
}

/// Wraps the system resolver: a name that resolves to any local address is refused (NOISE-08).
#[derive(Debug, Default)]
struct PublicOnly(ureq::unversioned::resolver::DefaultResolver);

impl ureq::unversioned::resolver::Resolver for PublicOnly {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let addrs = self.0.resolve(uri, config, timeout)?;
        if addrs.iter().any(|a| browser_core::noise::local_ip(a.ip())) {
            return Err(ureq::Error::Io(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "rusty-noise: local address",
            )));
        }
        Ok(addrs)
    }
}

/// Whether `url`'s host resolves, and only to public addresses, as the system resolver
/// sees it; run off the UI thread before a revisit (design R8).
pub fn resolves_public(url: &str) -> bool {
    let Ok(uri) = url.parse::<ureq::http::Uri>() else {
        return false;
    };
    let config = ureq::Agent::config_builder().build();
    // On its own thread, so the system resolver's own timeout bounds it.
    use ureq::unversioned::resolver::Resolver;
    PublicOnly::default()
        .resolve(
            &uri,
            &config,
            ureq::unversioned::transport::NextTimeout::default(),
        )
        .is_ok()
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;

    use super::*;

    #[test]
    fn noise_13_a_revisit_page_whose_name_resolves_locally_is_not_public() {
        assert!(!resolves_public("http://localhost:8080/"));
        assert!(!resolves_public("http://127.0.0.1/"));
        assert!(!resolves_public("not a url"));
    }

    /// Serve one HTTP response and return the request's header lines.
    fn serve_once(response: Vec<u8>) -> (String, mpsc::Receiver<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://{}/crx", listener.local_addr().expect("addr"));
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let Ok((stream, _)) = listener.accept() else {
                return;
            };
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut headers = Vec::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                headers.push(line.trim_end().to_owned());
            }
            let _ = tx.send(headers);
            let mut stream = stream;
            let _ = stream.write_all(&response);
        });
        (url, rx)
    }

    fn http(status: &str, body: &[u8]) -> Vec<u8> {
        let mut out = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nSet-Cookie: a=b\r\nConnection: close\r\n\r\n", body.len()).into_bytes();
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn priv_02_downloads_send_the_browser_user_agent_and_no_cookies() {
        let downloader = UreqDownloader::default();
        for _ in 0..2 {
            let (url, headers) = serve_once(http("200 OK", b"body"));
            assert_eq!(downloader.get(&url, 1024), Ok(b"body".to_vec()));
            let headers = headers.recv().expect("headers");
            let ua = format!("user-agent: rustybrowser/{}", env!("CARGO_PKG_VERSION"));
            assert!(
                headers.iter().any(|h| h.to_ascii_lowercase() == ua),
                "{headers:?}"
            );
            assert!(
                !headers
                    .iter()
                    .any(|h| h.to_ascii_lowercase().starts_with("cookie")),
                "{headers:?}"
            );
        }
    }

    #[test]
    fn flt_14_a_list_download_requests_exactly_its_url_without_cookies() {
        use browser_core::install::Downloader as _;
        let downloader = UreqDownloader::default();
        // The first answer sets a cookie; the second request must not send it back.
        for _ in 0..2 {
            let (base, headers) = serve_once(http("200 OK", b"||ads.example^\n"));
            let url = base.replace("/crx", "/lists/pro.txt?v=1");
            let fetched = downloader.fetch(&url, None, 16 * 1024 * 1024);
            assert!(matches!(fetched, Ok(Fetched::Body { .. })), "{fetched:?}");
            let headers = headers.recv().expect("headers");
            assert_eq!(
                headers.first().map(String::as_str),
                Some("GET /lists/pro.txt?v=1 HTTP/1.1")
            );
            assert!(
                !headers
                    .iter()
                    .any(|h| h.to_ascii_lowercase().starts_with("cookie")),
                "{headers:?}"
            );
        }
    }

    #[test]
    fn adb_04_sends_the_stored_etag_and_reads_304_and_the_new_etag() {
        let downloader = UreqDownloader::default();
        let (url, headers) =
            serve_once(b"HTTP/1.1 304 Not Modified\r\nConnection: close\r\n\r\n".to_vec());
        assert_eq!(
            downloader.fetch(&url, Some("\"v1\""), 1024),
            Ok(Fetched::NotModified)
        );
        let headers = headers.recv().expect("headers");
        assert!(
            headers
                .iter()
                .any(|h| h.eq_ignore_ascii_case("if-none-match: \"v1\"")),
            "{headers:?}"
        );
        let mut ok = http("200 OK", b"list");
        let at = ok
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("end of headers");
        ok.splice(at..at, b"\r\nETag: \"v2\"".iter().copied());
        let (url, _h) = serve_once(ok);
        assert_eq!(
            downloader.fetch(&url, Some("\"v1\""), 1024),
            Ok(Fetched::Body {
                bytes: b"list".to_vec(),
                etag: Some("\"v2\"".into())
            })
        );
    }

    #[test]
    fn ext_10_other_statuses_and_oversized_bodies_fail_with_the_reason() {
        let downloader = UreqDownloader::default();
        let (url, _h) = serve_once(http("404 Not Found", b""));
        assert_eq!(downloader.get(&url, 1024), Err(NetError::Status(404)));
        let (url, _h) = serve_once(http("204 No Content", b""));
        assert_eq!(downloader.get(&url, 1024), Err(NetError::Status(204)));
        let (url, _h) = serve_once(http("200 OK", &vec![0u8; 3 * 1024 * 1024]));
        let err = downloader
            .get(&url, 2 * 1024 * 1024)
            .expect_err("too large");
        assert_eq!(err, NetError::TooLarge { limit_mib: 2 });
        assert_eq!(err.to_string(), "package larger than 2 MiB");
    }

    #[test]
    fn ext_10_a_stalled_server_times_out() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://{}/crx", listener.local_addr().expect("addr"));
        let hold = std::thread::spawn(move || {
            listener.accept().map(|(s, _)| {
                std::thread::sleep(Duration::from_secs(3));
                drop(s);
            })
        });
        let downloader = UreqDownloader::new(Duration::from_millis(500));
        assert_eq!(
            downloader.get(&url, 1024),
            Err(NetError::Other("timed out".into()))
        );
        let _ = hold.join();
    }

    /// The browser's own network requests go through `UreqDownloader` only, and it is used for
    /// extension installs and filter lists only (PRIV-01). An ad click is not a request the
    /// shell makes: it is a navigation in the revisit environment, behind the revisit proxy,
    /// which only carries a revisit or click page's own requests (ad-noise N4, NOISE-20).
    #[test]
    fn priv_01_only_the_downloader_makes_network_requests() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let read = |p: &str| std::fs::read_to_string(src.join(p)).expect("source");
        let mut users = Vec::new();
        for entry in walk(&src) {
            let text = std::fs::read_to_string(&entry).expect("source");
            let name = entry
                .strip_prefix(&src)
                .expect("under src")
                .to_string_lossy()
                .replace('\\', "/");
            for needle in ["ureq::", "TcpStream", "UdpSocket", "UreqDownloader::"] {
                if name != "net.rs" && text.contains(needle) {
                    users.push(format!("{name}: {needle}"));
                }
            }
        }
        assert_eq!(
            users,
            vec![
                "app.rs: UreqDownloader::",
                "helper.rs: UreqDownloader::",
                "proxy.rs: TcpStream",
            ],
            "unexpected network use"
        );
        // The revisit proxy connects only where a revisit page asked, to the address its
        // policy checked (NOISE-20), and to itself to stop.
        let proxy = read("proxy.rs");
        assert_eq!(
            proxy.matches("TcpStream::connect").count(),
            2,
            "the proxy connects in two places"
        );
        assert!(proxy.contains("let addr = match policy.resolve(&host, port)"));
        assert!(proxy.contains("TcpStream::connect_timeout(&addr,"));
        assert!(proxy.contains("TcpStream::connect((\"127.0.0.1\", self.port))"));
        assert_eq!(
            read("engine/mod.rs").matches("\"Page.navigate\"").count(),
            2,
            "a click is a navigation in the revisit environment: its link, and what it opens"
        );
        let app = read("app.rs");
        assert_eq!(
            app.matches("UreqDownloader::").count(),
            1,
            "one downloader, given to the jobs"
        );
        let jobs = read("jobs.rs");
        assert_eq!(
            jobs.matches("downloader.as_ref()").count(),
            2,
            "store installs and the pinned AdNauseam only; filter lists run in the helper"
        );
        // The pinned install fetches one constant URL (adnauseam spec N3).
        let pinned = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../browser-core/src/adnauseam.rs"),
        )
        .expect("source");
        assert_eq!(pinned.matches(".get(self.url,").count(), 1);
        // The ad-block helper process makes one downloader, the same one, for the refresh only.
        let helper = read("helper.rs");
        assert_eq!(helper.matches("UreqDownloader::default()").count(), 1);
        assert_eq!(
            helper.matches("downloader").count(),
            2,
            "taken once, used once"
        );
        let core = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../browser-core/src");
        for entry in walk(&core) {
            let text = std::fs::read_to_string(&entry).expect("source");
            assert!(
                !text.contains("ureq") && !text.contains("TcpStream::connect"),
                "{}",
                entry.display()
            );
        }
    }

    fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
        let mut files = Vec::new();
        for entry in std::fs::read_dir(dir).expect("dir").flatten() {
            let path = entry.path();
            if path.is_dir() {
                files.extend(walk(&path));
            } else if path.extension().is_some_and(|e| e == "rs") {
                files.push(path);
            }
        }
        files
    }
}
