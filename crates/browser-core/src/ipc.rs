//! The privileged command channel between internal pages and the browser (SEC-01).

use serde::{Deserialize, Serialize};

use crate::internal;

/// Whether a message from the document at `source` may use the command channel: only pages
/// served from the exact internal origin (SEC-01).
pub fn authorize(source: &str) -> bool {
    internal::is_internal(source)
}

/// A command an internal page sends.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "cmd", rename_all = "camelCase")]
pub enum Command {
    /// List history matching `text` (HIST-04, HIST-06).
    QueryHistory { text: String },
    /// Delete all history; the page asked the user to confirm first (HIST-05).
    ClearHistory,
    /// List bookmarks (BOOK-04, BOOK-05).
    ListBookmarks,
    /// Delete one bookmark (BOOK-04).
    RemoveBookmark { url: String },
    /// Show the settings (MEM-08).
    GetSettings,
    /// Save the tab memory times as typed; the browser validates them (MEM-08, MEM-09).
    SaveSettings { suspend: String, discard: String },
    /// Install from a store link or ID (EXT-02, EXT-03).
    InstallExtension { input: String },
}

/// One bookmark row as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BookmarkRow {
    pub url: String,
    pub title: String,
}

/// One history row as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HistoryRow {
    pub url: String,
    pub title: String,
    pub last_visit: i64,
}

/// A message the browser sends back to an internal page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Reply {
    History {
        text: String,
        rows: Vec<HistoryRow>,
        message: Option<String>,
    },
    Bookmarks {
        rows: Vec<BookmarkRow>,
        message: Option<String>,
    },
    Settings {
        suspend: u32,
        discard: u32,
        /// The validation error, if the last save had one (MEM-09).
        error: Option<String>,
        /// The last save was applied.
        saved: bool,
    },
    /// An install message for the extensions page (EXT-03, EXT-10, EXT-11, EXT-13, EXT-14).
    Notice { text: String },
}

/// The script that delivers `reply` to the page. It checks the origin again in the document
/// the view holds when it runs, so a page that navigated away never receives it (design R7).
pub fn reply_script(reply: &Reply) -> String {
    let json = serde_json::to_string(reply).unwrap_or_else(|_| "null".to_owned());
    // A JSON string literal is also a valid JavaScript string literal.
    let literal = serde_json::to_string(&json).unwrap_or_else(|_| "\"null\"".to_owned());
    format!(
        "if (location.origin === '{}' && window.rusty) {{ window.rusty.receive({literal}); }}",
        internal::ORIGIN
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sec_01_authorizes_only_the_exact_internal_origin() {
        assert!(authorize("https://rusty-internal.localhost/history"));
        assert!(authorize("https://rusty-internal.localhost/settings?x=1"));
        for source in [
            "https://example.com/",
            "http://rusty-internal.localhost/history",
            "https://rusty-internal.localhost:1234/history",
            "https://rusty-internal.localhost.example.com/",
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/popup.html",
            "",
        ] {
            assert!(!authorize(source), "{source}");
        }
    }

    #[test]
    fn sec_01_commands_parse_strictly() {
        let q: Command =
            serde_json::from_str(r#"{"cmd":"queryHistory","text":"rust"}"#).expect("parse");
        assert_eq!(
            q,
            Command::QueryHistory {
                text: "rust".into()
            }
        );
        assert!(serde_json::from_str::<Command>(r#"{"cmd":"formatDisk"}"#).is_err());
        assert!(serde_json::from_str::<Command>(r#"{"text":"no command"}"#).is_err());
    }

    #[test]
    fn sec_01_replies_check_the_origin_where_they_run() {
        let script = reply_script(&Reply::History {
            text: "</script>'\"".into(),
            rows: vec![],
            message: Some("No history yet".into()),
        });
        assert!(script.starts_with(
            "if (location.origin === 'https://rusty-internal.localhost' && window.rusty) {"
        ));
        // The payload is one escaped string literal: quotes inside cannot end it.
        let start = script.find("receive(").expect("call") + "receive(".len();
        let end = script.rfind("); }").expect("end");
        let literal: String = serde_json::from_str(&script[start..end]).expect("literal");
        let value: serde_json::Value = serde_json::from_str(&literal).expect("json");
        assert_eq!(value["kind"], "history");
        assert_eq!(value["text"], "</script>'\"");
    }
}
