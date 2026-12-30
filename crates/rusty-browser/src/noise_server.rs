//! The loopback channel the companion's worker posts collected ads to (NOISE-01, NOISE-04).
//! One thread, `127.0.0.1` only; a request without the secret is refused.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::time::Duration;

use browser_core::noise::Found;
use browser_core::{AppEvent, JobResult};

use crate::events::EventSink;

/// The largest request body read (design: Shell).
const MAX_BODY: usize = 64 * 1024;
const TOKEN_FILE: &str = "noise-token";

/// Where the channel listens and the secrets a post must carry: the tabs' companion has
/// `token`, the revisit environment's copy `revisit_token`.
#[derive(Debug, Clone)]
pub struct Channel {
    pub port: u16,
    pub token: String,
    pub revisit_token: String,
}

impl Channel {
    /// `noise.json`'s content for the tabs' companion.
    pub fn json(&self) -> String {
        browser_core::noise::channel_json(self.port, &self.token)
    }

    /// `noise.json`'s content for the revisit environment's companion copy.
    pub fn revisit_json(&self) -> String {
        browser_core::noise::revisit_channel_json(self.port, &self.revisit_token)
    }
}

/// 32 random bytes as hex.
fn random_token() -> std::io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// The secret stored in `data_dir`, made once: 32 random bytes as hex.
pub fn token(data_dir: &Path) -> std::io::Result<String> {
    let path = data_dir.join(TOKEN_FILE);
    if let Ok(text) = std::fs::read_to_string(&path) {
        let text = text.trim();
        if text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(text.to_owned());
        }
    }
    let token = random_token()?;
    browser_core::store::atomic_write(&path, token.as_bytes())?;
    Ok(token)
}

/// Bind the listener and serve it on a thread; each accepted post becomes
/// `JobResult::AdsFound`.
pub fn start(data_dir: &Path, sink: EventSink) -> std::io::Result<Channel> {
    let token = token(data_dir)?;
    // A new one at each start: the revisit copy is rewritten before each revisit.
    let revisit_token = random_token()?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let (secret, revisit_secret) = (token.clone(), revisit_token.clone());
    std::thread::Builder::new()
        .name("noise-channel".into())
        .spawn(move || {
            // Accepts only: this thread never connects anywhere (PRIV-01).
            for stream in listener.incoming().flatten() {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                if let Some((page, ads)) = serve(stream, &secret, &revisit_secret)
                    && !ads.is_empty()
                {
                    // Page and ad addresses are logged at debug level only (OBS-01).
                    tracing::debug!(
                        "noise channel: {} ads from {page}: {:?}",
                        ads.len(),
                        ads.iter()
                            .map(|a| format!("{} <- {}", a.link, a.frame.as_deref().unwrap_or("-")))
                            .collect::<Vec<_>>()
                    );
                    sink.core(AppEvent::Job(JobResult::AdsFound { page, ads }));
                }
            }
        })?;
    Ok(Channel {
        port,
        token,
        revisit_token,
    })
}

fn serve<S: Read + Write>(
    mut stream: S,
    token: &str,
    revisit_token: &str,
) -> Option<(String, Vec<Found>)> {
    let result = read_post(&mut stream)
        .and_then(|(head, body)| accept_either(&head, &body, token, revisit_token));
    let status = if result.is_some() {
        "204 No Content"
    } else {
        "404 Not Found"
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    result
}

/// The request line and headers, and at most `MAX_BODY` bytes of body.
fn read_post<S: Read>(stream: &mut S) -> Option<(Vec<String>, Vec<u8>)> {
    let mut reader = BufReader::new(stream.take(MAX_BODY as u64 + 16 * 1024));
    let mut head = Vec::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end().to_owned();
        if line.is_empty() {
            break;
        }
        head.push(line);
        if head.len() > 100 {
            return None;
        }
    }
    let length = head
        .iter()
        .find_map(|h| {
            let (name, value) = h.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())?
        })
        .unwrap_or(0);
    if length > MAX_BODY {
        return None;
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    Some((head, body))
}

#[derive(serde::Deserialize)]
struct Post {
    page: String,
    ads: Vec<Found>,
}

/// A post to `/ads` carrying the secret (NOISE-04), as the page and its ads.
pub fn accept(head: &[String], body: &[u8], token: &str) -> Option<(String, Vec<Found>)> {
    let line = head.first()?;
    let mut parts = line.split_whitespace();
    if parts.next()? != "POST" || parts.next()? != "/ads" {
        return None;
    }
    let presented = head.iter().skip(1).find_map(|h| {
        let (name, value) = h.split_once(':')?;
        name.trim()
            .eq_ignore_ascii_case("x-rusty-noise")
            .then(|| value.trim().to_owned())
    })?;
    if !same(presented.as_bytes(), token.as_bytes()) {
        return None;
    }
    let post: Post = serde_json::from_slice(body).ok()?;
    Some((post.page, post.ads))
}

/// A post from either companion. Links read in frames are kept only from the revisit
/// environment's: the tabs' companion never files one, whatever page it is on (NOISE-25).
pub fn accept_either(
    head: &[String],
    body: &[u8],
    token: &str,
    revisit_token: &str,
) -> Option<(String, Vec<Found>)> {
    accept(head, body, revisit_token).or_else(|| {
        let (page, ads) = accept(head, body, token)?;
        Some((
            page,
            ads.into_iter().filter(|a| a.frame.is_none()).collect(),
        ))
    })
}

/// Compare without stopping at the first difference.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|l| (*l).to_owned()).collect()
    }

    const BODY: &[u8] = br#"{"page":"https://news.example/","ads":[{"link":"https://ads.example/c","text":"Buy"}]}"#;

    #[test]
    fn noise_04_a_post_with_the_secret_is_accepted() {
        let got = accept(
            &head(&[
                "POST /ads HTTP/1.1",
                "Host: 127.0.0.1",
                "X-Rusty-Noise: s3cret",
            ]),
            BODY,
            "s3cret",
        );
        let (page, ads) = got.expect("accepted");
        assert_eq!(page, "https://news.example/");
        assert_eq!(ads[0].link, "https://ads.example/c");
    }

    #[test]
    fn noise_04_a_post_without_the_secret_or_elsewhere_is_ignored() {
        for h in [
            vec!["POST /ads HTTP/1.1"],
            vec!["POST /ads HTTP/1.1", "X-Rusty-Noise: wrong!"],
            vec!["POST /ads HTTP/1.1", "X-Rusty-Noise: s3cre"],
            vec!["GET /ads HTTP/1.1", "X-Rusty-Noise: s3cret"],
            vec!["POST /other HTTP/1.1", "X-Rusty-Noise: s3cret"],
        ] {
            assert!(accept(&head(&h), BODY, "s3cret").is_none(), "{h:?}");
        }
        assert!(
            accept(
                &head(&["POST /ads HTTP/1.1", "X-Rusty-Noise: s3cret"]),
                b"not json",
                "s3cret"
            )
            .is_none()
        );
    }

    #[test]
    fn noise_04_the_secret_is_made_once_and_kept() {
        let dir = tempfile::tempdir().expect("tempdir");
        let first = token(dir.path()).expect("token");
        assert_eq!(first.len(), 64);
        assert_eq!(token(dir.path()).expect("again"), first);
    }

    #[test]
    fn noise_25_links_read_in_frames_are_kept_only_from_the_revisit_companion() {
        let body = br#"{"page":"https://news.example/a","ads":[{"link":"https://ads.example/c","text":"Buy"},{"link":"https://adclick.example/c?id=7","text":"Shop","frame":"https://embed.example/w"}]}"#;
        let post = |token: &str| head(&["POST /ads HTTP/1.1", &format!("X-Rusty-Noise: {token}")]);
        let (_, from_tab) = accept_either(&post("tabs"), body, "tabs", "revisit").expect("tab");
        assert_eq!(
            from_tab.iter().map(|a| a.link.as_str()).collect::<Vec<_>>(),
            ["https://ads.example/c"],
            "a tab's frame link is dropped"
        );
        let (_, from_revisit) =
            accept_either(&post("revisit"), body, "tabs", "revisit").expect("revisit");
        assert_eq!(from_revisit.len(), 2, "a revisit keeps both");
        assert!(accept_either(&post("other"), body, "tabs", "revisit").is_none());
    }
}
