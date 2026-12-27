//! User settings: the tab memory times (MEM-08, MEM-09), and sites where ad blocking is paused.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::filters::{self, FilterList};
use crate::memory::{DEFAULT_DISCARD_MINUTES, DEFAULT_SUSPEND_MINUTES, MemoryPolicy};

/// Largest accepted time: one day (MEM-09).
pub const MAX_MINUTES: u32 = 1440;

pub const INVALID_MINUTES_MESSAGE: &str = "Enter a number of minutes from 0 to 1440 (0 = never)";

/// The file format of `settings.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub suspend_minutes: u32,
    pub discard_minutes: u32,
    /// Hosts where the user paused the ad blocker.
    pub paused_hosts: BTreeSet<String>,
    /// The user's filter lists; `None` until the set is first changed (FLT-02).
    pub filter_lists: Option<Vec<FilterList>>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            suspend_minutes: DEFAULT_SUSPEND_MINUTES,
            discard_minutes: DEFAULT_DISCARD_MINUTES,
            paused_hosts: BTreeSet::new(),
            filter_lists: None,
        }
    }
}

impl Settings {
    /// Settings read from disk, with out-of-range times replaced by their defaults.
    pub fn sanitized(mut self) -> Self {
        if self.suspend_minutes > MAX_MINUTES {
            self.suspend_minutes = DEFAULT_SUSPEND_MINUTES;
        }
        if self.discard_minutes > MAX_MINUTES {
            self.discard_minutes = DEFAULT_DISCARD_MINUTES;
        }
        self
    }

    /// The list set: the saved one with every default present, or the defaults (FLT-02).
    pub fn filter_lists(&self) -> Vec<FilterList> {
        let mut set = self.filter_lists.clone().unwrap_or_default();
        for (i, (url, _)) in filters::DEFAULTS.iter().enumerate() {
            if !set.iter().any(|l| l.url == *url) {
                set.insert(
                    i.min(set.len()),
                    FilterList {
                        url: (*url).to_owned(),
                        enabled: true,
                    },
                );
            }
        }
        set
    }

    /// Add a list the user typed, enabled (FLT-03).
    pub fn add_list(&mut self, input: &str) -> Result<String, &'static str> {
        let mut set = self.filter_lists();
        let url = filters::parse_list_url(input, &set)?;
        set.push(FilterList {
            url: url.clone(),
            enabled: true,
        });
        self.filter_lists = Some(set);
        Ok(url)
    }

    /// Switch a list on or off; `false` when it is not in the set (FLT-06).
    pub fn set_list_enabled(&mut self, url: &str, enabled: bool) -> bool {
        let mut set = self.filter_lists();
        let Some(list) = set.iter_mut().find(|l| l.url == url) else {
            return false;
        };
        list.enabled = enabled;
        self.filter_lists = Some(set);
        true
    }

    /// Remove a list the user added; a default list is never removed (FLT-02, FLT-07).
    pub fn remove_list(&mut self, url: &str) -> bool {
        if filters::is_default(url) {
            return false;
        }
        let mut set = self.filter_lists();
        let before = set.len();
        set.retain(|l| l.url != url);
        if set.len() == before {
            return false;
        }
        self.filter_lists = Some(set);
        true
    }

    pub fn policy(&self) -> MemoryPolicy {
        MemoryPolicy::from_minutes(self.suspend_minutes, self.discard_minutes)
    }

    /// Apply submitted times. A field that is not a whole number from 0 to 1440 keeps its
    /// previous value, and the error message is returned (MEM-09).
    pub fn apply_minutes(&mut self, suspend: &str, discard: &str) -> Result<(), &'static str> {
        let suspend = parse_minutes(suspend);
        let discard = parse_minutes(discard);
        if let Ok(m) = suspend {
            self.suspend_minutes = m;
        }
        if let Ok(m) = discard {
            self.discard_minutes = m;
        }
        if suspend.is_err() || discard.is_err() {
            Err(INVALID_MINUTES_MESSAGE)
        } else {
            Ok(())
        }
    }
}

/// A whole number of minutes from 0 to 1440 (MEM-09).
pub fn parse_minutes(text: &str) -> Result<u32, &'static str> {
    let text = text.trim();
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(INVALID_MINUTES_MESSAGE);
    }
    match text.parse::<u32>() {
        Ok(m) if m <= MAX_MINUTES => Ok(m),
        _ => Err(INVALID_MINUTES_MESSAGE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mem_09_accepts_whole_minutes_from_0_to_1440() {
        assert_eq!(parse_minutes("0"), Ok(0));
        assert_eq!(parse_minutes(" 15 "), Ok(15));
        assert_eq!(parse_minutes("1440"), Ok(1440));
        assert_eq!(parse_minutes("007"), Ok(7));
    }

    #[test]
    fn mem_09_rejects_everything_else_with_the_message() {
        for bad in [
            "",
            " ",
            "-1",
            "1441",
            "1.5",
            "abc",
            "5m",
            "+5",
            "99999999999",
            "1e2",
        ] {
            assert_eq!(parse_minutes(bad), Err(INVALID_MINUTES_MESSAGE), "{bad:?}");
        }
        assert_eq!(
            INVALID_MINUTES_MESSAGE,
            "Enter a number of minutes from 0 to 1440 (0 = never)"
        );
    }

    #[test]
    fn mem_09_an_invalid_field_keeps_its_previous_value() {
        let mut s = Settings::default();
        assert_eq!(s.apply_minutes("abc", "30"), Err(INVALID_MINUTES_MESSAGE));
        assert_eq!((s.suspend_minutes, s.discard_minutes), (5, 30));
        assert_eq!(s.apply_minutes("2", "2000"), Err(INVALID_MINUTES_MESSAGE));
        assert_eq!((s.suspend_minutes, s.discard_minutes), (2, 30));
        assert_eq!(s.apply_minutes("0", "0"), Ok(()));
        assert_eq!(
            s.policy(),
            MemoryPolicy {
                suspend_after: None,
                discard_after: None
            }
        );
    }

    #[test]
    fn mem_08_defaults_are_5_and_15_minutes_and_old_files_load() {
        let s = Settings::default();
        assert_eq!((s.suspend_minutes, s.discard_minutes), (5, 15));
        let partial: Settings = serde_json::from_str(r#"{"suspend_minutes":7}"#).expect("parse");
        assert_eq!((partial.suspend_minutes, partial.discard_minutes), (7, 15));
        let wild: Settings = serde_json::from_str(r#"{"suspend_minutes":9999}"#).expect("parse");
        assert_eq!(wild.sanitized().suspend_minutes, 5);
    }

    #[test]
    fn flt_02_with_no_saved_set_the_six_defaults_are_on_and_cannot_be_removed() {
        let mut s = Settings::default();
        let set = s.filter_lists();
        let urls: Vec<&str> = set.iter().map(|l| l.url.as_str()).collect();
        assert_eq!(
            urls,
            vec![
                "https://easylist.to/easylist/easylist.txt",
                "https://easylist.to/easylist/easyprivacy.txt",
                "https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/adblock/pro.txt",
                "https://ublockorigin.github.io/uAssets/filters/filters.txt",
                "https://ublockorigin.github.io/uAssets/filters/quick-fixes.txt",
                "https://ublockorigin.github.io/uAssets/filters/unbreak.txt",
            ]
        );
        assert!(set.iter().all(|l| l.enabled));
        let titles: Vec<&str> = filters::DEFAULTS.iter().map(|(_, t)| *t).collect();
        assert_eq!(
            titles,
            [
                "EasyList",
                "EasyPrivacy",
                "HaGeZi Multi PRO",
                "uBlock filters",
                "uBlock filters - Quick fixes",
                "uBlock filters - Unbreak"
            ]
        );
        for url in urls {
            assert!(!s.remove_list(url), "{url}");
        }
        assert_eq!(s.filter_lists, None, "nothing changed");
    }

    #[test]
    fn flt_06_flt_07_lists_switch_and_added_lists_remove() {
        let mut s = Settings::default();
        s.add_list("https://lists.example/a.txt").expect("add");
        assert!(s.set_list_enabled(filters::DEFAULTS[1].0, false));
        assert!(s.set_list_enabled("https://lists.example/a.txt", false));
        assert!(!s.set_list_enabled("https://lists.example/none.txt", true));
        let set = s.filter_lists();
        assert_eq!(set.len(), 7);
        assert!(!set[1].enabled && !set[6].enabled && set[0].enabled);
        assert!(s.remove_list("https://lists.example/a.txt"));
        assert!(!s.remove_list("https://lists.example/a.txt"));
        assert_eq!(s.filter_lists().len(), 6);
        assert!(!s.filter_lists()[1].enabled, "the switch stays");
    }

    #[test]
    fn flt_12_the_set_survives_a_restart_with_each_on_off_state() {
        let mut s = Settings::default();
        s.add_list("https://lists.example/a.txt").expect("add");
        s.set_list_enabled(filters::DEFAULTS[2].0, false);
        let json = serde_json::to_vec(&s).expect("json");
        let back: Settings = serde_json::from_slice(&json).expect("read");
        assert_eq!(back.filter_lists(), s.filter_lists());
        assert!(!back.filter_lists()[2].enabled);
        // A file from before filter lists existed reads as the defaults.
        let old: Settings =
            serde_json::from_str(r#"{"suspend_minutes":5,"discard_minutes":15,"paused_hosts":[]}"#)
                .expect("old file");
        assert_eq!(old.filter_lists(), Settings::default().filter_lists());
    }
}
