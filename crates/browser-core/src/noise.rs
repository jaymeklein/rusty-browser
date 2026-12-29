//! Ad noise: the vault of ads Rusty hid, and the rules for collecting them (NOISE-01..03).
//! Everything here is pure; the shell only carries the I/O.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The most ads the vault keeps (NOISE-03).
pub const MAX_ADS: usize = 1_000;
/// An ad seen again on the same page within this time is not recorded again (NOISE-02).
pub const REPEAT_MS: i64 = 24 * 60 * 60 * 1000;
/// The longest ad text kept (NOISE-01).
pub const TEXT_MAX: usize = 200;
/// The file the companion's worker reads to reach the shell (design: Companion).
pub const CHANNEL_FILE: &str = "noise.json";

/// One ad as the companion reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    pub link: String,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub image: Option<String>,
}

/// Where an ad stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    Waiting,
    NotSelected,
    Excluded,
    Clicked(i64),
    Failed,
    Skipped,
}

/// One recorded ad. Text fields only: no image or page content (N3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ad {
    pub id: u64,
    pub page: String,
    pub site: String,
    pub link: String,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub image: Option<String>,
    pub found_at: i64,
    pub state: State,
    #[serde(default)]
    pub attempts: u8,
}

/// The vault, saved as `vault.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Vault {
    next_id: u64,
    ads: Vec<Ad>,
    /// Each page ads came from, with when it was last loaded or revisited.
    pages: BTreeMap<String, i64>,
}

fn web(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host().is_some())
}

/// The registrable domain of `url`'s host (`news.example.co.uk` -> `example.co.uk`).
pub fn site(url: &str) -> String {
    adblock::url_parser::parse_url(url)
        .map(|u| u.domain().to_owned())
        .unwrap_or_default()
}

fn clipped(text: Option<String>) -> Option<String> {
    let text = text?;
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return None;
    }
    Some(text.chars().take(TEXT_MAX).collect())
}

impl Vault {
    pub fn ads(&self) -> &[Ad] {
        &self.ads
    }

    pub fn pages(&self) -> &BTreeMap<String, i64> {
        &self.pages
    }

    /// Record the ads found on `page` (NOISE-01). Links and pages that are not http(s) are
    /// dropped; the text is clipped to `TEXT_MAX`; the image address is kept only without text.
    /// Returns how many were recorded.
    pub fn record(&mut self, page: &str, found: Vec<Found>, now: i64) -> usize {
        if !web(page) {
            return 0;
        }
        let site = site(page);
        let mut added = 0;
        for f in found {
            if !web(&f.link) {
                continue;
            }
            // Once per page per day (NOISE-02).
            if self
                .ads
                .iter()
                .any(|a| a.page == page && a.link == f.link && now - a.found_at < REPEAT_MS)
            {
                continue;
            }
            // Room for one more: the oldest goes first (NOISE-03).
            while self.ads.len() >= MAX_ADS {
                self.drop_oldest();
            }
            let text = clipped(f.text);
            let image = if text.is_none() {
                f.image.filter(|i| web(i))
            } else {
                None
            };
            self.next_id += 1;
            self.ads.push(Ad {
                id: self.next_id,
                page: page.to_owned(),
                site: site.clone(),
                link: f.link,
                text,
                image,
                found_at: now,
                state: State::Waiting,
                attempts: 0,
            });
            added += 1;
        }
        if added > 0 {
            self.pages.insert(page.to_owned(), now);
        }
        added
    }

    /// Drop the oldest ad, and its page when no other ad came from it (design R9).
    fn drop_oldest(&mut self) {
        if self.ads.is_empty() {
            return;
        }
        let gone = self.ads.remove(0);
        if !self.ads.iter().any(|a| a.page == gone.page) {
            self.pages.remove(&gone.page);
        }
    }
}

/// The channel file's content: where the companion posts and the secret it sends (NOISE-04).
pub fn channel_json(port: u16, token: &str) -> String {
    serde_json::json!({ "port": port, "token": token }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(link: &str, text: Option<&str>, image: Option<&str>) -> Found {
        Found {
            link: link.into(),
            text: text.map(str::to_owned),
            image: image.map(str::to_owned),
        }
    }

    #[test]
    fn noise_01_a_found_ad_is_recorded_with_page_site_link_text_and_time() {
        let mut v = Vault::default();
        let long = "x".repeat(500);
        let n = v.record(
            "https://news.example.co.uk/a?b=1",
            vec![
                found(
                    "https://ads.example/click?id=1",
                    Some("  Buy   now \n cheap "),
                    None,
                ),
                found(
                    "https://ads.example/click?id=2",
                    None,
                    Some("https://img.example/a.png"),
                ),
                found(
                    "https://ads.example/click?id=3",
                    Some(&long),
                    Some("https://img.example/b.png"),
                ),
            ],
            1_000,
        );
        assert_eq!(n, 3);
        let ads = v.ads();
        assert_eq!(ads[0].page, "https://news.example.co.uk/a?b=1");
        assert_eq!(ads[0].site, "example.co.uk");
        assert_eq!(ads[0].link, "https://ads.example/click?id=1");
        assert_eq!(ads[0].text.as_deref(), Some("Buy now cheap"));
        assert_eq!(ads[0].image, None);
        assert_eq!(ads[0].found_at, 1_000);
        assert_eq!(ads[0].state, State::Waiting);
        assert_eq!(ads[1].text, None);
        assert_eq!(ads[1].image.as_deref(), Some("https://img.example/a.png"));
        assert_eq!(
            ads[2].text.as_ref().map(|t| t.chars().count()),
            Some(TEXT_MAX)
        );
        assert_eq!(ads[2].image, None, "text wins over the image");
        assert_eq!(
            v.pages().get("https://news.example.co.uk/a?b=1"),
            Some(&1_000)
        );
    }

    #[test]
    fn noise_01_links_and_pages_that_are_not_web_addresses_are_not_recorded() {
        let mut v = Vault::default();
        assert_eq!(
            v.record(
                "https://news.example/",
                vec![
                    found("javascript:void(0)", Some("x"), None),
                    found("data:text/html,hi", None, None),
                    found(
                        "https://ads.example/",
                        None,
                        Some("data:image/png;base64,AAAA")
                    ),
                ],
                1,
            ),
            1
        );
        assert_eq!(v.ads()[0].image, None, "an inline image is not kept");
        assert_eq!(
            v.record(
                "file:///C:/a.html",
                vec![found("https://ads.example/", None, None)],
                2
            ),
            0
        );
        assert_eq!(v.ads().len(), 1);
    }

    #[test]
    fn noise_02_the_same_ad_on_the_same_page_is_recorded_once_per_day() {
        let mut v = Vault::default();
        let ad = || vec![found("https://ads.example/c?1", Some("ad"), None)];
        assert_eq!(v.record("https://news.example/a", ad(), 0), 1);
        assert_eq!(
            v.record("https://news.example/a", ad(), REPEAT_MS - 1),
            0,
            "within a day"
        );
        assert_eq!(
            v.record("https://news.example/b", ad(), 10),
            1,
            "another page"
        );
        assert_eq!(
            v.record(
                "https://news.example/a",
                vec![
                    found("https://ads.example/c?1", Some("ad"), None),
                    found("https://ads.example/c?1", Some("ad"), None)
                ],
                REPEAT_MS
            ),
            1,
            "a day later, once"
        );
        assert_eq!(v.ads().len(), 3);
    }

    #[test]
    fn noise_03_past_1000_ads_the_oldest_goes_and_its_page_with_it() {
        let mut v = Vault::default();
        v.record(
            "https://old.example/",
            vec![found("https://ads.example/old", None, None)],
            0,
        );
        for i in 0..MAX_ADS - 1 {
            v.record(
                "https://news.example/",
                vec![found(&format!("https://ads.example/{i}"), None, None)],
                1,
            );
        }
        assert_eq!(v.ads().len(), MAX_ADS);
        assert!(v.pages().contains_key("https://old.example/"));
        v.record(
            "https://news.example/",
            vec![found("https://ads.example/new", None, None)],
            2,
        );
        assert_eq!(v.ads().len(), MAX_ADS);
        assert_eq!(v.ads()[0].link, "https://ads.example/0", "the oldest went");
        assert_eq!(
            v.ads().last().map(|a| a.link.as_str()),
            Some("https://ads.example/new")
        );
        assert!(
            !v.pages().contains_key("https://old.example/"),
            "its page went with it"
        );
        assert_eq!(v.pages().len(), 1);
    }

    #[test]
    fn noise_01_the_vault_round_trips_as_text_only_json() {
        let mut v = Vault::default();
        v.record(
            "https://news.example/",
            vec![found("https://ads.example/", Some("ad"), None)],
            5,
        );
        let json = serde_json::to_string(&v).expect("json");
        assert!(!json.contains("base64"));
        let back: Vault = serde_json::from_str(&json).expect("parse");
        assert_eq!(back, v);
        let old: Vault = serde_json::from_str("{}").expect("an empty file");
        assert!(old.ads().is_empty());
    }
}
