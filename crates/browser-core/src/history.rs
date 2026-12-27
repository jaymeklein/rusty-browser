//! Browsing history (HIST-01…HIST-07).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// Most entries kept (HIST-03).
pub const MAX_ENTRIES: usize = 10_000;

pub const EMPTY_MESSAGE: &str = "No history yet";
pub const NO_MATCHES_MESSAGE: &str = "No matches";

/// One visited URL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub url: String,
    pub title: String,
    /// Unix time in milliseconds.
    pub last_visit: i64,
    pub visits: u32,
}

/// The file format of `history.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryFile {
    pub version: u32,
    pub entries: Vec<Entry>,
}

impl Default for HistoryFile {
    fn default() -> Self {
        Self {
            version: 1,
            entries: Vec::new(),
        }
    }
}

/// History in memory, with one entry per URL.
#[derive(Debug, Default)]
pub struct History {
    entries: Vec<Entry>,
    index: HashMap<String, usize>,
}

/// Whether a URL belongs in history (HIST-07): only web pages.
pub fn recordable(url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    matches!(parsed.scheme(), "http" | "https") && !crate::internal::is_internal(url)
}

impl History {
    pub fn from_file(file: HistoryFile) -> Self {
        let mut history = Self::default();
        for entry in file.entries {
            if let Some(&i) = history.index.get(&entry.url) {
                history.entries[i] = entry;
            } else {
                history
                    .index
                    .insert(entry.url.clone(), history.entries.len());
                history.entries.push(entry);
            }
        }
        history.cap();
        history
    }

    pub fn to_file(&self) -> HistoryFile {
        HistoryFile {
            version: 1,
            entries: self.entries.clone(),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, url: &str) -> Option<&Entry> {
        self.index.get(url).map(|&i| &self.entries[i])
    }

    /// Record a finished visit (HIST-01, HIST-02). Returns false when the URL is not recorded
    /// (HIST-07).
    pub fn record(&mut self, url: &str, title: &str, at: i64) -> bool {
        if !recordable(url) {
            return false;
        }
        match self.index.get(url) {
            Some(&i) => {
                let entry = &mut self.entries[i];
                entry.visits = entry.visits.saturating_add(1);
                entry.last_visit = at;
                if !title.is_empty() {
                    entry.title = title.to_owned();
                }
            }
            None => {
                self.index.insert(url.to_owned(), self.entries.len());
                self.entries.push(Entry {
                    url: url.to_owned(),
                    title: title.to_owned(),
                    last_visit: at,
                    visits: 1,
                });
                self.cap();
            }
        }
        true
    }

    /// Update the title of an entry already recorded. Returns whether anything changed.
    pub fn retitle(&mut self, url: &str, title: &str) -> bool {
        match self.index.get(url) {
            Some(&i) if !title.is_empty() && self.entries[i].title != title => {
                self.entries[i].title = title.to_owned();
                true
            }
            _ => false,
        }
    }

    /// Drop the entries with the oldest last visit until at most [`MAX_ENTRIES`] remain
    /// (HIST-03).
    fn cap(&mut self) {
        if self.entries.len() <= MAX_ENTRIES {
            return;
        }
        self.entries
            .sort_by_key(|e| std::cmp::Reverse(e.last_visit));
        self.entries.truncate(MAX_ENTRIES);
        self.reindex();
    }

    fn reindex(&mut self) {
        self.index = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| (e.url.clone(), i))
            .collect();
    }

    /// Entries newest first whose title or URL contains `text`, case-insensitively (HIST-04).
    pub fn query(&self, text: &str) -> Vec<&Entry> {
        let needle = text.trim().to_lowercase();
        let mut found: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|e| {
                needle.is_empty()
                    || e.title.to_lowercase().contains(&needle)
                    || e.url.to_lowercase().contains(&needle)
            })
            .collect();
        found.sort_by_key(|e| std::cmp::Reverse(e.last_visit));
        found
    }

    /// The message the history page shows instead of a list, if any (HIST-06).
    pub fn empty_message(&self, text: &str, found: usize) -> Option<&'static str> {
        if self.entries.is_empty() {
            Some(EMPTY_MESSAGE)
        } else if found == 0 && !text.trim().is_empty() {
            Some(NO_MATCHES_MESSAGE)
        } else {
            None
        }
    }

    /// Delete every entry (HIST-05).
    pub fn clear(&mut self) {
        self.entries.clear();
        self.index.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hist_01_records_url_title_and_visit_time() {
        let mut h = History::default();
        assert!(h.record("https://example.com/a", "A page", 1_000));
        let e = h.get("https://example.com/a").expect("entry");
        assert_eq!(
            (e.title.as_str(), e.last_visit, e.visits),
            ("A page", 1_000, 1)
        );
        assert!(h.record("http://plain.example/", "", 2_000));
    }

    #[test]
    fn hist_02_a_second_visit_updates_the_entry_instead_of_adding_one() {
        let mut h = History::default();
        h.record("https://example.com/", "Old", 1_000);
        h.record("https://example.com/", "New", 5_000);
        assert_eq!(h.len(), 1);
        let e = h.get("https://example.com/").expect("entry");
        assert_eq!(
            (e.title.as_str(), e.last_visit, e.visits),
            ("New", 5_000, 2)
        );
        assert!(h.retitle("https://example.com/", "Newer"));
        assert_eq!(
            h.get("https://example.com/").map(|e| e.title.as_str()),
            Some("Newer")
        );
    }

    #[test]
    fn hist_03_keeps_only_the_10000_most_recent_entries() {
        let mut h = History::default();
        for i in 0..=MAX_ENTRIES as i64 {
            h.record(&format!("https://site.example/{i}"), "", i);
        }
        assert_eq!(h.len(), MAX_ENTRIES);
        assert!(
            h.get("https://site.example/0").is_none(),
            "the oldest visit is dropped"
        );
        assert!(h.get("https://site.example/1").is_some());
        assert!(
            h.get(&format!("https://site.example/{MAX_ENTRIES}"))
                .is_some()
        );
        h.record("https://site.example/1", "", 99_999);
        assert_eq!(h.len(), MAX_ENTRIES, "a revisit adds nothing");
    }

    #[test]
    fn hist_03_a_loaded_file_over_the_cap_is_trimmed() {
        let entries = (0..MAX_ENTRIES as i64 + 5)
            .map(|i| Entry {
                url: format!("https://s.example/{i}"),
                title: String::new(),
                last_visit: i,
                visits: 1,
            })
            .collect();
        let h = History::from_file(HistoryFile {
            version: 1,
            entries,
        });
        assert_eq!(h.len(), MAX_ENTRIES);
        assert!(h.get("https://s.example/4").is_none());
        assert!(h.get("https://s.example/5").is_some());
    }

    #[test]
    fn hist_04_lists_newest_first_and_filters_case_insensitively_on_title_or_url() {
        let mut h = History::default();
        h.record("https://rust-lang.org/", "Rust Programming Language", 1);
        h.record("https://news.example/", "Daily NEWS", 3);
        h.record("https://docs.example/rust", "Docs", 2);
        let all: Vec<_> = h.query("").iter().map(|e| e.last_visit).collect();
        assert_eq!(all, vec![3, 2, 1]);
        let rust: Vec<_> = h.query("RUST").iter().map(|e| e.url.as_str()).collect();
        assert_eq!(
            rust,
            vec!["https://docs.example/rust", "https://rust-lang.org/"]
        );
        let news: Vec<_> = h.query("news").iter().map(|e| e.title.as_str()).collect();
        assert_eq!(news, vec!["Daily NEWS"]);
    }

    #[test]
    fn hist_05_clear_deletes_every_entry() {
        let mut h = History::default();
        h.record("https://a.example/", "", 1);
        h.record("https://b.example/", "", 2);
        h.clear();
        assert!(h.is_empty());
        assert!(h.query("").is_empty());
        assert!(
            h.record("https://a.example/", "", 3),
            "recording works after clearing"
        );
        assert_eq!(h.get("https://a.example/").map(|e| e.visits), Some(1));
    }

    #[test]
    fn hist_06_messages_for_empty_history_and_no_matches() {
        let mut h = History::default();
        assert_eq!(h.empty_message("", 0), Some("No history yet"));
        assert_eq!(h.empty_message("x", 0), Some("No history yet"));
        h.record("https://a.example/", "A", 1);
        assert_eq!(
            h.empty_message("zzz", h.query("zzz").len()),
            Some("No matches")
        );
        assert_eq!(h.empty_message("", h.query("").len()), None);
    }

    #[test]
    fn hist_07_internal_extension_about_and_other_schemes_are_not_recorded() {
        let mut h = History::default();
        for url in [
            "https://rusty-internal.localhost/history",
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/popup.html",
            "about:blank",
            "file:///C:/x.html",
            "data:text/html,hi",
            "not a url",
        ] {
            assert!(!h.record(url, "t", 1), "{url} must not be recorded");
        }
        assert!(h.is_empty());
    }
}
