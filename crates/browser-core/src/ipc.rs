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
    /// The Ad Vault (NOISE-10, NOISE-11).
    GetVault,
    /// Empty the Ad Vault after the user confirms (NOISE-12).
    ClearVault,
    /// The ad noise settings (NOISE-17).
    GetNoise,
    /// Change one ad noise setting, as typed or ticked (NOISE-17).
    SetNoise { key: String, value: String },
    /// The filter lists and their state (FLT-01).
    ListFilters,
    /// Add a filter list by the URL the user typed (FLT-03).
    AddFilterList { url: String },
    /// Switch a filter list on or off (FLT-06).
    SetFilterListEnabled { url: String, enabled: bool },
    /// Remove a filter list the user added (FLT-07).
    RemoveFilterList { url: String },
    /// Check every enabled list now (FLT-10).
    UpdateFilterLists,
    /// Install from a store link or ID (EXT-02, EXT-03).
    InstallExtension { input: String },
    /// List installed extensions (EXTM-01, EXTM-02).
    ListExtensions,
    /// Switch an extension on or off (EXTM-03).
    SetExtensionEnabled { id: String, enabled: bool },
    /// Remove an extension; the browser asks the user to confirm (EXTM-04).
    RemoveExtension { id: String },
    /// What the shield widget shows (NOISE-23, NOISE-24).
    GetShield,
    /// Pause or resume blocking on the widget's site, then close the widget (ADB-08).
    TogglePause,
    /// Close the widget: Esc in it (NOISE-23).
    CloseWidget,
    /// Open "vault" or "settings" from the widget, which then closes (NOISE-23).
    OpenFromWidget { page: String },
}

/// Requests blocked and ads clicked over one span (NOISE-24).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub blocked: u64,
    pub clicked: u64,
}

/// One blocked domain of the widget's page (NOISE-23).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TopRow {
    pub host: String,
    pub count: u32,
}

/// One enabled filter list, as the widget lists it (NOISE-23).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListRow {
    pub title: String,
    /// Unix milliseconds; 0 when the list has not been downloaded yet.
    pub updated_at: i64,
}

/// One ad as the Ad Vault lists it (NOISE-10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultRow {
    pub site: String,
    pub text: Option<String>,
    pub image: Option<String>,
    pub link: String,
    pub found_at: i64,
    /// "clicked", "waiting", "not clicked", "failed" or "skipped: local address".
    pub state: String,
    pub clicked_at: Option<i64>,
    /// The advertiser's host a clicked ad landed on (NOISE-29).
    pub landing: Option<String>,
}

/// One site due for a revisit, as the vault lists it (NOISE-21).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DueRow {
    pub site: String,
    pub page: String,
    pub due_at: i64,
}

/// One installed extension as the extensions page shows it (EXTM-01).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExtensionRow {
    pub id: String,
    pub name: String,
    pub version: String,
    pub enabled: bool,
    /// False for AdNauseam, which can be switched off but not removed (ADN-04).
    pub removable: bool,
}

/// The only message a popup view may send: its content size (EXTP-02).
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PopupMessage {
    pub popup_size: PopupSize,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct PopupSize {
    pub w: f64,
    pub h: f64,
}

/// Popup bounds in CSS pixels (EXTP-02).
pub const POPUP_MIN: (u32, u32) = (25, 25);
pub const POPUP_MAX: (u32, u32) = (800, 600);

impl PopupSize {
    /// The content size clamped to 25×25 … 800×600; nonsense becomes the minimum.
    pub fn clamped(self) -> (u32, u32) {
        let clamp = |v: f64, lo: u32, hi: u32| {
            if v.is_finite() {
                (v.ceil().max(0.0) as u32).clamp(lo, hi)
            } else {
                lo
            }
        };
        (
            clamp(self.w, POPUP_MIN.0, POPUP_MAX.0),
            clamp(self.h, POPUP_MIN.1, POPUP_MAX.1),
        )
    }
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
    /// The Ad Vault page (NOISE-10, NOISE-11, NOISE-21).
    #[serde(rename_all = "camelCase")]
    Vault {
        rows: Vec<VaultRow>,
        /// The three ASCII maps.
        maps: Vec<String>,
        clicked: usize,
        sites: usize,
        /// "Waiting to be clicked", in click order (NOISE-21).
        waiting: Vec<VaultRow>,
        /// When the next click is due; `None` while clicking is off.
        next_click_at: Option<i64>,
        /// "Sites to revisit", soonest first (NOISE-21).
        due: Vec<DueRow>,
        revisits_on: bool,
    },
    /// The "Ad noise" section of the settings page (NOISE-17).
    /// The shield widget (NOISE-23, NOISE-24).
    #[serde(rename_all = "camelCase")]
    Shield {
        site: String,
        paused: bool,
        page: Counts,
        today: Counts,
        all: Counts,
        top: Vec<TopRow>,
        clicking: bool,
        waiting: usize,
        next_click_at: Option<i64>,
        sites_due: usize,
        lists: Vec<ListRow>,
    },
    Noise {
        settings: crate::noise::NoiseSettings,
        /// Why the last change was refused; the shown values are the kept ones.
        error: Option<String>,
    },
    /// The filter lists section of the settings page (FLT-01).
    #[serde(rename_all = "camelCase")]
    FilterLists {
        rows: Vec<crate::adblock::ListStatus>,
        /// "Filter engine: N MB", in tenths of a MB.
        engine_mb: String,
        /// Why the last add was refused (FLT-03).
        error: Option<String>,
        /// The over-budget warning (FLT-11).
        warning: Option<String>,
        /// A refresh is running (FLT-04).
        updating: bool,
        /// Shown above the section while AdNauseam blocks instead (ADN-06).
        adnauseam: Option<String>,
    },
    /// An install message for the extensions page (EXT-03, EXT-10, EXT-11, EXT-13, EXT-14).
    Notice { text: String },
    Extensions {
        rows: Vec<ExtensionRow>,
        /// Shown instead of rows when none is installed (EXTM-02).
        message: Option<String>,
    },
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
    fn extp_02_popup_sizes_clamp_to_25x25_through_800x600() {
        let size = |w, h| PopupSize { w, h }.clamped();
        assert_eq!(size(f64::NAN, f64::INFINITY), (25, 25));
        assert_eq!(size(24.2, 600.5), (25, 600));
        assert_eq!(size(800.0, 25.0), (800, 25));
        assert_eq!(size(1e12, -1.0), (800, 25));
    }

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
