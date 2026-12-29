//! The embedded internal pages and how the `rusty-internal` protocol serves them (SEC-02).

/// Sent with every internal page so no website can frame it, and so pages load only their own
/// files (SEC-02).
pub const CSP: &str = "frame-ancestors 'none'; default-src 'self'";

/// The protocol name. wry serves it at `https://rusty-internal.<host>/` and hands the handler
/// `rusty-internal://<host>/<path>` (design R13).
pub const PROTOCOL: &str = "rusty-internal";

/// An answer of the protocol handler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Served {
    pub status: u16,
    pub content_type: &'static str,
    pub body: &'static [u8],
}

const NOT_FOUND: Served = Served {
    status: 404,
    content_type: "text/plain",
    body: b"Not found",
};

const HTML: &str = "text/html; charset=utf-8";
const JS: &str = "text/javascript; charset=utf-8";

#[rustfmt::skip]
const FILES: [(&str, &str, &[u8]); 15] = [
    ("shield", HTML, include_bytes!("../pages/shield.html")),
    ("shield.js", JS, include_bytes!("../pages/shield.js")),
    ("vault", HTML, include_bytes!("../pages/vault.html")),
    ("vault.js", JS, include_bytes!("../pages/vault.js")),
    ("history", HTML, include_bytes!("../pages/history.html")),
    ("extensions", HTML, include_bytes!("../pages/extensions.html")),
    ("extensions.js", JS, include_bytes!("../pages/extensions.js")),
    ("history.js", JS, include_bytes!("../pages/history.js")),
    ("bookmarks", HTML, include_bytes!("../pages/bookmarks.html")),
    ("bookmarks.js", JS, include_bytes!("../pages/bookmarks.js")),
    ("settings", HTML, include_bytes!("../pages/settings.html")),
    ("settings.js", JS, include_bytes!("../pages/settings.js")),
    ("rusty.js", JS, include_bytes!("../pages/rusty.js")),
    ("rusty.css", "text/css; charset=utf-8", include_bytes!("../pages/rusty.css")),
    ("favicon.ico", "image/x-icon", b""),
];

/// Answer a request for `uri` (`rusty-internal://localhost/<file>`). Any other host is refused,
/// so the protocol never captures a real site (design R13).
pub fn respond(uri: &str) -> Served {
    let Some(rest) = uri.strip_prefix("rusty-internal://") else {
        return NOT_FOUND;
    };
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    if host != "localhost" {
        return NOT_FOUND;
    }
    let file = path
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .trim_end_matches('/');
    FILES
        .iter()
        .find(|(name, _, _)| *name == file)
        .map_or(NOT_FOUND, |&(_, content_type, body)| Served {
            status: 200,
            content_type,
            body,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sec_02_serves_internal_pages_with_their_type() {
        let page = respond("rusty-internal://localhost/history");
        assert_eq!(page.status, 200);
        assert_eq!(page.content_type, "text/html; charset=utf-8");
        assert!(
            std::str::from_utf8(page.body)
                .expect("utf-8")
                .contains("<title>History</title>")
        );
        assert_eq!(
            respond("rusty-internal://localhost/rusty.js?v=1").status,
            200
        );
        assert_eq!(respond("rusty-internal://localhost/history/").status, 200);
    }

    #[test]
    fn sec_02_the_policy_forbids_framing_and_foreign_resources() {
        assert_eq!(CSP, "frame-ancestors 'none'; default-src 'self'");
    }

    #[test]
    fn sec_02_pages_have_no_inline_script_the_policy_would_block() {
        for (name, content_type, body) in FILES {
            if content_type.starts_with("text/html") {
                let html = std::str::from_utf8(body).expect("utf-8");
                for tag in html.split("<script").skip(1) {
                    assert!(
                        tag.trim_start().starts_with("src="),
                        "{name} has an inline script"
                    );
                }
                assert!(!html.contains(" on"), "{name} has an inline event handler");
            }
        }
    }

    #[test]
    fn sec_02_every_internal_page_is_served() {
        for page in browser_core::internal::Page::ALL {
            if page == browser_core::internal::Page::Extensions {
                continue; // served from S8
            }
            let uri = format!("rusty-internal://localhost/{}", page.name());
            assert_eq!(respond(&uri).status, 200, "{uri}");
        }
    }

    #[test]
    fn sec_02_other_hosts_and_unknown_files_get_404() {
        assert_eq!(respond("rusty-internal://evil.example/history").status, 404);
        assert_eq!(
            respond("rusty-internal://localhost.evil/history").status,
            404
        );
        assert_eq!(
            respond("rusty-internal://localhost/../Cargo.toml").status,
            404
        );
        assert_eq!(respond("rusty-internal://localhost/").status, 404);
        assert_eq!(
            respond("https://rusty-internal.localhost/history").status,
            404
        );
    }
}
