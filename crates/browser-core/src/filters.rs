//! The user's filter lists and how each list's text is read (FLT-02, FLT-03, FLT-05).

use serde::{Deserialize, Serialize};

/// One list in the user's set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilterList {
    pub url: String,
    pub enabled: bool,
}

/// The lists every install starts with; they can be switched off, never removed (FLT-02).
pub const DEFAULTS: [(&str, &str); 7] = [
    ("https://easylist.to/easylist/easylist.txt", "EasyList"),
    (
        "https://easylist.to/easylist/easyprivacy.txt",
        "EasyPrivacy",
    ),
    (
        "https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/adblock/ultimate.txt",
        "HaGeZi Multi ULTIMATE",
    ),
    (
        "https://secure.fanboy.co.nz/fanboy-cookiemonster.txt",
        "EasyList Cookie List",
    ),
    (
        "https://ublockorigin.github.io/uAssets/filters/filters.txt",
        "uBlock filters",
    ),
    (
        "https://ublockorigin.github.io/uAssets/filters/quick-fixes.txt",
        "uBlock filters - Quick fixes",
    ),
    (
        "https://ublockorigin.github.io/uAssets/filters/unbreak.txt",
        "uBlock filters - Unbreak",
    ),
];

/// Former defaults and the default that replaced each: a set saved before the change has the
/// old one swapped for the new in place, keeping its on/off state (FLT-22).
pub const RETIRED: [(&str, &str); 1] = [(
    "https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/adblock/pro.txt",
    "https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/adblock/ultimate.txt",
)];

pub fn is_default(url: &str) -> bool {
    DEFAULTS.iter().any(|(u, _)| *u == url)
}

pub const BAD_SCHEME: &str = "Enter an http:// or https:// address";
pub const ALREADY_ADDED: &str = "That list is already added";

/// The URL a user typed, as it is stored, or why it is refused (FLT-03).
pub fn parse_list_url(input: &str, set: &[FilterList]) -> Result<String, &'static str> {
    let url = url::Url::parse(input.trim()).map_err(|_| BAD_SCHEME)?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(BAD_SCHEME);
    }
    let url = url.to_string();
    if set.iter().any(|l| l.url == url) {
        return Err(ALREADY_ADDED);
    }
    Ok(url)
}

/// How a list's text is read by the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Format {
    #[default]
    Adblock,
    Hosts,
}

/// Lines that carry rules: not blank, not a `!` or `#` comment, not a `[Adblock Plus]`
/// header. `##`, `#@#`, `#?#`, `#$#` and `#%#` start hiding rules, not comments.
fn rule_lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines().map(str::trim).filter(|l| {
        !l.is_empty() && !l.starts_with('!') && !l.starts_with('[') && !is_hash_comment(l)
    })
}

fn is_hash_comment(line: &str) -> bool {
    let mut chars = line.chars();
    chars.next() == Some('#') && !matches!(chars.next(), Some('#' | '@' | '?' | '$' | '%'))
}

const LOOPBACK: [&str; 4] = ["0.0.0.0", "127.0.0.1", "::", "::1"];

/// The hostname of a hosts-style line, or `None` when the line is not one (FLT-05). A
/// leading `*.` is dropped, so a Pi-hole wildcard blocks the domain and its subdomains.
fn hosts_entry(line: &str) -> Option<&str> {
    // A comment starts a line or follows whitespace; `host##selector` is a cosmetic rule.
    let end = line
        .char_indices()
        .find(|&(i, c)| c == '#' && (i == 0 || line[..i].ends_with(char::is_whitespace)))
        .map_or(line.len(), |(i, _)| i);
    let line = line[..end].trim();
    let mut words = line.split_whitespace();
    let first = words.next()?;
    let (host, mapped) = if LOOPBACK.contains(&first) {
        (words.next()?, true)
    } else {
        (first, false)
    };
    if words.next().is_some() {
        return None;
    }
    let host = host.strip_prefix("*.").unwrap_or(host);
    let host = host.strip_suffix('.').unwrap_or(host);
    let labels: Vec<&str> = host.split('.').collect();
    // A hosts file maps one-label names such as `localhost` too; they are hosts lines but
    // never rules (see `is_self_name`).
    let valid = (labels.len() >= 2 || mapped)
        && labels.iter().all(|l| {
            !l.is_empty()
                && l.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        });
    valid.then_some(host)
}

/// Hosts when at least 90% of the rule lines are hostnames (FLT-05).
pub fn detect(text: &str) -> Format {
    let (mut hosts, mut total) = (0usize, 0usize);
    for line in rule_lines(text) {
        total += 1;
        if hosts_entry(line).is_some() {
            hosts += 1;
        }
    }
    if total > 0 && hosts * 10 >= total * 9 {
        Format::Hosts
    } else {
        Format::Adblock
    }
}

/// The text the engine is given: hosts lists reduced to one hostname per line.
pub fn prepare(text: &str, format: Format) -> String {
    match format {
        Format::Adblock => text.to_owned(),
        Format::Hosts => {
            let mut out = String::with_capacity(text.len() / 2);
            for host in rule_lines(text).filter_map(hosts_entry) {
                if !is_self_name(host) {
                    out.push_str(host);
                    out.push('\n');
                }
            }
            out
        }
    }
}

/// Names a hosts file maps to the machine itself.
fn is_self_name(host: &str) -> bool {
    !host.contains('.')
        || matches!(
            host,
            "localhost.localdomain" | "broadcasthost" | "local" | "0.0.0.0"
        )
        || host.starts_with("ip6-")
}

/// The number of rules shown on the list's row (FLT-01).
pub fn rule_count(text: &str, format: Format) -> usize {
    match format {
        Format::Adblock => rule_lines(text).count(),
        Format::Hosts => rule_lines(text)
            .filter_map(hosts_entry)
            .filter(|h| !is_self_name(h))
            .count(),
    }
}

/// The list's `! Title:` line, else its URL's host (FLT-01).
pub fn title(text: &str, url: &str) -> String {
    for line in text.lines().take(50) {
        let line = line.trim();
        if let Some(rest) = line
            .strip_prefix('!')
            .or_else(|| line.strip_prefix('#'))
            .map(str::trim)
            .and_then(|r| r.strip_prefix("Title:"))
        {
            let t = rest.trim();
            if !t.is_empty() {
                return t.to_owned();
            }
        }
    }
    DEFAULTS
        .iter()
        .find(|(u, _)| *u == url)
        .map(|(_, t)| (*t).to_owned())
        .or_else(|| url::Url::parse(url).ok()?.host_str().map(str::to_owned))
        .unwrap_or_else(|| url.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flt_05_a_hosts_file_is_read_as_hosts_and_keeps_only_its_hostnames() {
        let text = "# Pi-hole style\n127.0.0.1 localhost\n0.0.0.0 ads.example # trailing\n::  v6.example\n0.0.0.0\ttab.example\n*.wild.example\nplain.example\n";
        assert_eq!(detect(text), Format::Hosts);
        assert_eq!(
            prepare(text, Format::Hosts),
            "ads.example\nv6.example\ntab.example\nwild.example\nplain.example\n"
        );
        assert_eq!(
            rule_count(text, Format::Hosts),
            5,
            "localhost is not a rule"
        );
    }

    #[test]
    fn flt_05_a_list_of_site_cosmetic_rules_is_read_as_adblock() {
        let text = "news.example##.ad\nblog.example##+js(set, a, 1)\nshop.example#@#.x\n";
        assert_eq!(detect(text), Format::Adblock);
        assert_eq!(hosts_entry("news.example##.ad"), None);
        assert_eq!(
            hosts_entry("0.0.0.0 ads.example #comment"),
            Some("ads.example")
        );
        assert_eq!(hosts_entry("ads.example\t# note"), Some("ads.example"));
    }

    #[test]
    fn flt_05_a_plain_domain_list_is_read_as_hosts() {
        let text = "! domains\nads.example\ntracker.example.\nsub.cdn.example\n";
        assert_eq!(detect(text), Format::Hosts);
        assert_eq!(rule_count(text, Format::Hosts), 3);
    }

    #[test]
    fn flt_05_adblock_syntax_and_mixed_lists_are_read_as_adblock() {
        let abp = "[Adblock Plus]\n! Title: Test\n||ads.example^\n##.ad\n@@||ok.example^\n";
        assert_eq!(detect(abp), Format::Adblock);
        assert_eq!(prepare(abp, Format::Adblock), abp);
        assert_eq!(rule_count(abp, Format::Adblock), 3);
        // Below the 90% line: 8 hostnames and 2 adblock rules.
        let mixed: String = (0..8)
            .map(|i| format!("h{i}.example\n"))
            .chain(["||a.example^\n".into(), "##.b\n".into()])
            .collect();
        assert_eq!(detect(&mixed), Format::Adblock);
        // At the line: 9 of 10.
        let nine: String = (0..9)
            .map(|i| format!("h{i}.example\n"))
            .chain(["##.b\n".into()])
            .collect();
        assert_eq!(detect(&nine), Format::Hosts);
        assert_eq!(detect(""), Format::Adblock);
        assert_eq!(
            detect("0.0.0.0 a.example b.example\n"),
            Format::Adblock,
            "several hosts on a line"
        );
    }

    #[test]
    fn flt_05_a_hosts_list_blocks_its_hosts_and_subdomains_and_nothing_else() {
        let text = "0.0.0.0 ads.example\n*.wild.example\n";
        let blocker = crate::adblock::AdBlocker::from_lists(&[(text.to_owned(), detect(text))]);
        let page = crate::adblock::Source::Document("https://news.example/");
        for blocked in [
            "https://ads.example/a.js",
            "https://sub.ads.example/a.js",
            "https://wild.example/a.js",
            "https://x.wild.example/a.js",
        ] {
            assert!(
                blocker.should_block(blocked, page.clone(), "script"),
                "{blocked}"
            );
        }
        for allowed in [
            "https://news.example/ads.example",
            "https://notads.example/a.js",
            "https://example/a.js",
        ] {
            assert!(
                !blocker.should_block(allowed, page.clone(), "script"),
                "{allowed}"
            );
        }
    }

    #[test]
    fn flt_03_only_new_http_and_https_addresses_are_accepted() {
        let set = vec![FilterList {
            url: "https://lists.example/a.txt".into(),
            enabled: true,
        }];
        assert_eq!(
            parse_list_url("  https://lists.example/b.txt ", &set),
            Ok("https://lists.example/b.txt".into())
        );
        assert_eq!(
            parse_list_url("http://lists.example/c.txt", &set),
            Ok("http://lists.example/c.txt".into())
        );
        for bad in [
            "ftp://lists.example/a",
            "file:///C:/a.txt",
            "lists.example/a",
            "",
            "javascript:alert(1)",
        ] {
            assert_eq!(parse_list_url(bad, &set), Err(BAD_SCHEME), "{bad:?}");
        }
        assert_eq!(
            parse_list_url("https://lists.example/a.txt", &set),
            Err(ALREADY_ADDED)
        );
        assert_eq!(BAD_SCHEME, "Enter an http:// or https:// address");
        assert_eq!(ALREADY_ADDED, "That list is already added");
    }

    #[test]
    fn flt_01_a_list_is_titled_by_its_title_line_else_its_host() {
        assert_eq!(
            title(
                "[Adblock Plus]\n! Title: HaGeZi's Multi PRO\n",
                "https://cdn.example/x"
            ),
            "HaGeZi's Multi PRO"
        );
        assert_eq!(title("# Title: Hosts\n", "https://h.example/x"), "Hosts");
        assert_eq!(
            title("ads.example\n", "https://lists.example/x.txt"),
            "lists.example"
        );
        assert_eq!(title("", DEFAULTS[0].0), "EasyList");
    }
}
