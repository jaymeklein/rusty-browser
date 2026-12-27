//! Crash-safe files: whole-file atomic replacement and quarantine of unreadable files
//! (DATA-01, DATA-02).

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;

/// Replace `path` with `bytes` so that a crash at any point leaves either the complete old file
/// or the complete new one (DATA-01): write a temporary file in the same folder, flush it to
/// disk, then rename it over the target.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("path has no parent folder"))?;
    fs::create_dir_all(dir)?;
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("path has no file name"))?;
    let mut tmp_name = name.to_os_string();
    tmp_name.push(format!(".tmp-{}", std::process::id()));
    let tmp = dir.join(tmp_name);
    let result = (|| {
        let mut file = File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        // On Windows `rename` replaces an existing target (MoveFileExW, REPLACE_EXISTING).
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// A store loaded at startup.
#[derive(Debug)]
pub struct Loaded<T> {
    pub value: T,
    /// Where an unreadable file was moved, if it was (DATA-02).
    pub quarantined: Option<PathBuf>,
}

/// Read `path` as JSON. A missing file gives the default. A file that cannot be parsed is
/// renamed to `<name>.corrupt-<unix_secs>` and the default is returned (DATA-02).
pub fn load_json<T: DeserializeOwned + Default>(path: &Path, unix_secs: u64) -> Loaded<T> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Loaded {
                value: T::default(),
                quarantined: None,
            };
        }
        Err(e) => {
            tracing::error!("reading {} failed: {e}", path.display());
            return quarantine(path, unix_secs);
        }
    };
    match serde_json::from_slice(&bytes) {
        Ok(value) => Loaded {
            value,
            quarantined: None,
        },
        Err(e) => {
            tracing::error!("{} is damaged: {e}", path.display());
            quarantine(path, unix_secs)
        }
    }
}

fn quarantine<T: Default>(path: &Path, unix_secs: u64) -> Loaded<T> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".corrupt-{unix_secs}"));
    let target = path.with_file_name(name);
    match fs::rename(path, &target) {
        Ok(()) => Loaded {
            value: T::default(),
            quarantined: Some(target),
        },
        Err(e) => {
            tracing::error!("moving the damaged {} aside failed: {e}", path.display());
            Loaded {
                value: T::default(),
                quarantined: None,
            }
        }
    }
}

/// The DATA-02 message for a store that was reset.
pub fn damaged_message(store: &str) -> String {
    format!("{store} was damaged and has been reset; the old file was kept")
}

/// The DATA-04 message for a store that cannot be saved.
pub fn save_failed_message(store: &str) -> String {
    format!("{store} could not be saved; retrying")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Debug, Default, PartialEq, Deserialize)]
    struct Doc {
        n: u32,
    }

    fn leftovers(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .expect("read dir")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(".tmp-"))
            .collect()
    }

    #[test]
    fn data_01_atomic_write_replaces_the_whole_file_and_leaves_no_temporary_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("data").join("history.json");
        atomic_write(&path, b"{\"n\":1}").expect("first write");
        atomic_write(&path, b"{\"n\":2}").expect("second write");
        assert_eq!(fs::read(&path).expect("read"), b"{\"n\":2}");
        assert!(leftovers(path.parent().expect("dir")).is_empty());
    }

    #[test]
    fn data_01_a_crash_before_the_rename_leaves_the_complete_old_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("bookmarks.json");
        atomic_write(&path, b"{\"n\":1}").expect("write");
        // A crash mid-write leaves a partial temporary file behind; the target is untouched.
        fs::write(dir.path().join("bookmarks.json.tmp-999"), b"{\"n\":").expect("partial");
        let loaded: Loaded<Doc> = load_json(&path, 0);
        assert_eq!(loaded.value, Doc { n: 1 });
        assert!(loaded.quarantined.is_none());
    }

    #[test]
    fn data_01_a_failed_write_keeps_the_old_file_and_removes_its_temporary_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("settings.json");
        atomic_write(&path, b"{\"n\":1}").expect("write");
        // A directory at the target makes the rename fail after the temporary file is written.
        let blocked = dir.path().join("blocked.json");
        fs::create_dir(&blocked).expect("dir");
        fs::write(blocked.join("x"), b"x").expect("fill");
        assert!(atomic_write(&blocked, b"{\"n\":2}").is_err());
        assert!(leftovers(dir.path()).is_empty());
        assert_eq!(fs::read(&path).expect("read"), b"{\"n\":1}");
    }

    #[test]
    fn data_02_an_unparsable_file_is_moved_aside_and_the_store_starts_empty() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("history.json");
        fs::write(&path, b"{not json").expect("write");
        let loaded: Loaded<Doc> = load_json(&path, 1_700_000_000);
        assert_eq!(loaded.value, Doc::default());
        let kept = dir.path().join("history.json.corrupt-1700000000");
        assert_eq!(loaded.quarantined.as_deref(), Some(kept.as_path()));
        assert_eq!(fs::read(&kept).expect("kept"), b"{not json");
        assert!(!path.exists());
        assert_eq!(
            damaged_message("History"),
            "History was damaged and has been reset; the old file was kept"
        );
    }

    #[test]
    fn data_02_a_missing_file_starts_empty_without_quarantine() {
        let dir = tempfile::tempdir().expect("tempdir");
        let loaded: Loaded<Doc> = load_json(&dir.path().join("none.json"), 0);
        assert_eq!(loaded.value, Doc::default());
        assert!(loaded.quarantined.is_none());
    }
}
