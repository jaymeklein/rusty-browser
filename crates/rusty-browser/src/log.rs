//! Warnings and errors go to `%LOCALAPPDATA%\RustyBrowser\logs\rusty.log` (OBS-01).

use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;
use std::sync::Mutex;

use tracing_subscriber::EnvFilter;

pub const FILE: &str = "rusty.log";

/// A log over this size at startup is moved to `rusty.log.1`, replacing the older one.
pub const ROTATE_BYTES: u64 = 5 * 1024 * 1024;

/// The level written unless `RUST_LOG` says otherwise. Page URLs are logged only at debug
/// level, so they never reach the file by default (OBS-01).
pub const DEFAULT_FILTER: &str = "warn";

/// Open `dir/rusty.log` for appending, rotating it first when it is too big.
pub fn open(dir: &Path) -> io::Result<File> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(FILE);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > ROTATE_BYTES) {
        std::fs::rename(&path, dir.join(format!("{FILE}.1")))?;
    }
    OpenOptions::new().create(true).append(true).open(path)
}

/// The filter: `RUST_LOG` when set, else warnings and errors only.
pub fn filter(rust_log: Option<&str>) -> EnvFilter {
    rust_log
        .and_then(|value| EnvFilter::try_new(value).ok())
        .unwrap_or_else(|| EnvFilter::new(DEFAULT_FILTER))
}

/// A subscriber writing plain lines to `file`.
pub fn subscriber(file: File, filter: EnvFilter) -> impl tracing::Subscriber + Send + Sync {
    tracing_subscriber::fmt()
        .with_writer(Mutex::new(file))
        .with_ansi(false)
        .with_target(false)
        .with_env_filter(filter)
        .finish()
}

/// Start logging for the process. A log that cannot be opened is not fatal.
pub fn init(dir: &Path) {
    let rust_log = std::env::var("RUST_LOG").ok();
    match open(dir) {
        Ok(file) => {
            let _ = tracing::subscriber::set_global_default(subscriber(
                file,
                filter(rust_log.as_deref()),
            ));
        }
        Err(e) => eprintln!("Rusty Browser could not open its log: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn logged(rust_log: Option<&str>) -> String {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = open(dir.path()).expect("open");
        tracing::subscriber::with_default(subscriber(file, filter(rust_log)), || {
            tracing::error!("an error");
            tracing::warn!("a warning");
            tracing::info!("some info");
            tracing::debug!("visited https://secret.example/page");
        });
        std::fs::read_to_string(dir.path().join(FILE)).expect("log")
    }

    #[test]
    fn obs_01_warnings_and_errors_reach_the_log_but_page_urls_do_not() {
        let text = logged(None);
        assert!(
            text.contains("an error") && text.contains("a warning"),
            "{text}"
        );
        assert!(!text.contains("some info"), "{text}");
        assert!(!text.contains("secret.example"), "{text}");
    }

    #[test]
    fn obs_01_rust_log_can_turn_on_debug_lines() {
        let text = logged(Some("debug"));
        assert!(text.contains("secret.example"), "{text}");
        assert!(!logged(Some("not a = valid filter[")).contains("some info"));
    }

    #[test]
    fn obs_01_the_log_is_appended_and_rotated_past_5_mib() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join(FILE), b"old\n").expect("write");
        drop(open(dir.path()).expect("open"));
        assert_eq!(
            std::fs::read(dir.path().join(FILE)).expect("read"),
            b"old\n",
            "appended"
        );
        std::fs::write(dir.path().join(FILE), vec![b'x'; ROTATE_BYTES as usize + 1]).expect("big");
        drop(open(dir.path()).expect("open"));
        assert_eq!(
            std::fs::metadata(dir.path().join(FILE))
                .expect("meta")
                .len(),
            0
        );
        assert_eq!(
            std::fs::metadata(dir.path().join("rusty.log.1"))
                .expect("rotated")
                .len(),
            ROTATE_BYTES + 1
        );
    }

    #[test]
    fn obs_01_logs_live_in_rustybrowser_logs() {
        let base = std::path::Path::new(r"C:\Users\someone\AppData\Local");
        assert_eq!(
            crate::paths::Paths::under(base).logs,
            base.join("RustyBrowser").join("logs")
        );
    }

    /// No warning, error or info line in the sources formats a URL (OBS-01).
    #[test]
    fn obs_01_no_warning_or_error_line_formats_a_url() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut offenders = Vec::new();
        for crate_dir in ["browser-core/src", "crx/src", "rusty-browser/src"] {
            for entry in walk(&root.join(crate_dir)) {
                let text = std::fs::read_to_string(&entry).expect("source");
                for (n, line) in text.lines().enumerate() {
                    let loud = ["warn!(", "error!(", "info!("]
                        .iter()
                        .any(|m| line.contains(m));
                    let url = ["{url", "{origin", "{source", "{page", "url)", "origin)"]
                        .iter()
                        .any(|u| line.contains(u));
                    if loud && url {
                        offenders.push(format!("{}:{}: {}", entry.display(), n + 1, line.trim()));
                    }
                }
            }
        }
        assert!(offenders.is_empty(), "{offenders:#?}");
    }

    fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
        let mut files = Vec::new();
        for entry in std::fs::read_dir(dir).expect("dir").flatten() {
            let path = entry.path();
            if path.is_dir() {
                files.extend(walk(&path));
            } else if path.extension().is_some_and(|e| e == "rs") {
                files.push(path);
            }
        }
        files
    }
}
