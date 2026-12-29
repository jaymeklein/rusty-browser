//! Internal pages: `rusty://<page>` as the user sees it, `https://rusty-internal.localhost/<page>`
//! as the engine serves it (NAV-10).

/// The origin internal pages are served from. Only this exact origin may send privileged
/// commands (SEC-01).
pub const ORIGIN: &str = "https://rusty-internal.localhost";
/// The scheme the user types and sees.
pub const DISPLAY_SCHEME: &str = "rusty://";

/// An internal page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Page {
    History,
    Bookmarks,
    Settings,
    Extensions,
    /// The Ad Vault (NOISE-10).
    Vault,
    /// The shield widget (NOISE-23). Opened only by the shield, never in a tab or the menu.
    Shield,
}

impl Page {
    pub const ALL: [Page; 5] = [
        Page::History,
        Page::Bookmarks,
        Page::Settings,
        Page::Extensions,
        Page::Vault,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Page::History => "history",
            Page::Bookmarks => "bookmarks",
            Page::Settings => "settings",
            Page::Extensions => "extensions",
            Page::Vault => "vault",
            Page::Shield => "shield",
        }
    }

    pub fn from_name(name: &str) -> Option<Page> {
        Page::ALL
            .into_iter()
            .find(|p| p.name().eq_ignore_ascii_case(name))
    }

    /// The URL the engine loads.
    pub fn serve_url(self) -> String {
        format!("{ORIGIN}/{}", self.name())
    }

    /// The URL the address bar shows.
    pub fn display_url(self) -> String {
        format!("{DISPLAY_SCHEME}{}", self.name())
    }
}

/// The page named by typed `rusty://<page>` text, if any.
pub fn parse_typed(text: &str) -> Option<Page> {
    let rest = text.trim();
    let scheme = rest.get(..DISPLAY_SCHEME.len())?;
    if !scheme.eq_ignore_ascii_case(DISPLAY_SCHEME) {
        return None;
    }
    let name = rest[DISPLAY_SCHEME.len()..].trim_end_matches('/');
    Page::from_name(name)
}

/// The internal page a served URL shows, if it is one.
pub fn page_of(url: &str) -> Option<Page> {
    let parsed = url::Url::parse(url).ok()?;
    if !is_internal_origin(&parsed) {
        return None;
    }
    Page::from_name(parsed.path().trim_start_matches('/').trim_end_matches('/'))
}

/// Whether `url` is served from the internal origin.
pub fn is_internal(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| is_internal_origin(&u))
}

/// Exactly `https://rusty-internal.localhost`: no port, no user info (SEC-01).
pub fn is_internal_origin(url: &url::Url) -> bool {
    url.scheme() == "https"
        && url.host_str() == Some("rusty-internal.localhost")
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
}

/// How a URL is shown in the address bar: internal pages as `rusty://<page>` (NAV-10).
pub fn display(url: &str) -> String {
    page_of(url).map_or_else(|| url.to_owned(), Page::display_url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nav_10_internal_pages_show_as_rusty_urls() {
        assert_eq!(
            display("https://rusty-internal.localhost/history"),
            "rusty://history"
        );
        assert_eq!(
            display("https://rusty-internal.localhost/settings/"),
            "rusty://settings"
        );
        assert_eq!(
            display("https://example.com/history"),
            "https://example.com/history"
        );
        assert_eq!(
            display("https://rusty-internal.localhost:8443/history"),
            "https://rusty-internal.localhost:8443/history"
        );
    }

    #[test]
    fn nav_10_typed_rusty_urls_name_internal_pages() {
        assert_eq!(parse_typed("rusty://history"), Some(Page::History));
        assert_eq!(parse_typed("  RUSTY://Bookmarks/ "), Some(Page::Bookmarks));
        assert_eq!(parse_typed("rusty://settings"), Some(Page::Settings));
        assert_eq!(parse_typed("rusty://extensions"), Some(Page::Extensions));
        assert_eq!(parse_typed("rusty://nope"), None);
        assert_eq!(parse_typed("history"), None);
        assert_eq!(
            Page::History.serve_url(),
            "https://rusty-internal.localhost/history"
        );
    }

    #[test]
    fn sec_01_only_the_exact_internal_origin_counts_as_internal() {
        assert!(is_internal("https://rusty-internal.localhost/history"));
        for url in [
            "http://rusty-internal.localhost/history",
            "https://rusty-internal.localhost:444/history",
            "https://user@rusty-internal.localhost/history",
            "https://rusty-internal.localhost.evil.example/history",
            "https://evil.example/rusty-internal.localhost",
            "https://xrusty-internal.localhost/",
        ] {
            assert!(!is_internal(url), "{url}");
        }
    }
}
