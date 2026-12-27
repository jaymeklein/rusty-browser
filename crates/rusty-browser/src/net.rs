//! The browser's own downloads (PRIV-02, EXT-10).

use std::time::Duration;

use browser_core::install::{Downloader, NetError};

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
    fn get(&self, url: &str, max_bytes: u64) -> Result<Vec<u8>, NetError> {
        let mut response = self
            .agent
            .get(url)
            .call()
            .map_err(|e| net_error(e, max_bytes))?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(NetError::Status(status));
        }
        response
            .body_mut()
            .with_config()
            .limit(max_bytes)
            .read_to_vec()
            .map_err(|e| net_error(e, max_bytes))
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

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;

    use super::*;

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
}
