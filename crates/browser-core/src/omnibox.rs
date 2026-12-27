//! Turns address-bar text into the URL to load (NAV-01..NAV-05, NAV-10).

use std::net::Ipv4Addr;

/// The search URL prefix for text that is not an address (NAV-03).
pub const SEARCH_PREFIX: &str = "https://duckduckgo.com/?q=";

/// Schemes whose URLs are loaded exactly as typed (NAV-01).
const DIRECT_PREFIXES: [&str; 5] = [
    "http://",
    "https://",
    "file://",
    "about:",
    "chrome-extension://",
];

/// Schemes that are never run or loaded from the address bar (NAV-05).
const REFUSED_PREFIXES: [&str; 2] = ["javascript:", "data:"];

/// Resolve submitted address-bar text to the URL to navigate to.
///
/// Returns `None` for empty or whitespace-only input, which leaves the page unchanged (NAV-04).
pub fn resolve(input: &str) -> Option<String> {
    let text = input.trim();
    if text.is_empty() {
        return None;
    }
    if let Some(page) = crate::internal::parse_typed(text) {
        return Some(page.serve_url());
    }
    let lower = text.to_ascii_lowercase();
    if REFUSED_PREFIXES.iter().any(|p| lower.starts_with(p)) {
        return Some(search_url(text));
    }
    if DIRECT_PREFIXES.iter().any(|p| lower.starts_with(p)) {
        return Some(text.to_owned());
    }
    if looks_like_host(text) {
        return Some(format!("https://{text}"));
    }
    Some(search_url(text))
}

/// The DuckDuckGo search URL for `text`, percent-encoded (NAV-03).
pub fn search_url(text: &str) -> String {
    let mut out = String::from(SEARCH_PREFIX);
    for byte in text.trim().bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// True for text without a scheme or spaces whose host part is `localhost`, an IPv4 address,
/// or contains a dot, optionally followed by `:port` and a path (NAV-02).
fn looks_like_host(text: &str) -> bool {
    if text.chars().any(char::is_whitespace) {
        return false;
    }
    let authority = text.split(['/', '?', '#']).next().unwrap_or_default();
    let host = match authority.rsplit_once(':') {
        Some((host, port)) => {
            if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                return false;
            }
            host
        }
        None => authority,
    };
    if host.is_empty() {
        return false;
    }
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<Ipv4Addr>().is_ok()
        || (host.contains('.')
            && !host.starts_with('.')
            && !host.ends_with('.')
            && host
                .chars()
                .all(|c| c.is_alphanumeric() || c == '-' || c == '.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some(s: &str) -> Option<String> {
        Some(s.to_owned())
    }

    #[test]
    fn nav_01_loads_supported_schemes_unchanged() {
        for url in [
            "http://example.com/a?b=c",
            "https://example.com",
            "file:///C:/Users/me/page.html",
            "about:blank",
            "chrome-extension://ddkjiahejlhfcafbddmgiahcphecmpfh/popup.html",
            "HTTPS://Example.com/Path",
        ] {
            assert_eq!(resolve(url), some(url), "{url}");
        }
    }

    #[test]
    fn nav_01_trims_surrounding_whitespace_only() {
        assert_eq!(
            resolve("  https://example.com/x  "),
            some("https://example.com/x")
        );
    }

    #[test]
    fn nav_02_prepends_https_to_host_like_text() {
        for (input, expected) in [
            ("example.com", "https://example.com"),
            (
                "sub.example.co.uk/path?q=1",
                "https://sub.example.co.uk/path?q=1",
            ),
            ("localhost", "https://localhost"),
            ("localhost:8080/app", "https://localhost:8080/app"),
            ("192.168.0.1", "https://192.168.0.1"),
            ("10.0.0.2:3000", "https://10.0.0.2:3000"),
        ] {
            assert_eq!(resolve(input), some(expected), "{input}");
        }
    }

    #[test]
    fn nav_03_searches_duckduckgo_for_other_text() {
        assert_eq!(resolve("rust"), some("https://duckduckgo.com/?q=rust"));
        assert_eq!(
            resolve("rust lang"),
            some("https://duckduckgo.com/?q=rust%20lang")
        );
        assert_eq!(
            resolve("what is c++?"),
            some("https://duckduckgo.com/?q=what%20is%20c%2B%2B%3F")
        );
        assert_eq!(
            resolve("example.com is down"),
            some("https://duckduckgo.com/?q=example.com%20is%20down")
        );
        assert_eq!(resolve("café"), some("https://duckduckgo.com/?q=caf%C3%A9"));
    }

    #[test]
    fn nav_03_does_not_treat_malformed_hosts_as_addresses() {
        for input in [".com", "example.", "foo:bar", "localhost:", "a..b:x"] {
            assert!(
                resolve(input).is_some_and(|u| u.starts_with(SEARCH_PREFIX)),
                "{input}"
            );
        }
    }

    #[test]
    fn nav_04_ignores_empty_and_whitespace_input() {
        assert_eq!(resolve(""), None);
        assert_eq!(resolve("   \t \n"), None);
    }

    #[test]
    fn nav_05_searches_javascript_and_data_text_instead_of_running_it() {
        assert_eq!(
            resolve("javascript:alert(1)"),
            some("https://duckduckgo.com/?q=javascript%3Aalert%281%29")
        );
        assert_eq!(
            resolve("JavaScript:alert(1)"),
            some("https://duckduckgo.com/?q=JavaScript%3Aalert%281%29")
        );
        assert_eq!(
            resolve("data:text/html,<b>x</b>"),
            some("https://duckduckgo.com/?q=data%3Atext%2Fhtml%2C%3Cb%3Ex%3C%2Fb%3E")
        );
    }
}
