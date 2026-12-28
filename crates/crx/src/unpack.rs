//! Safe extraction into the extensions folder (EXT-08, EXT-09, EXT-12, DATA-03).

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use base64::Engine as _;
use serde_json::Value;

use crate::manifest::{self, ManifestInfo};
use crate::{CrxError, ExtensionId, VerifiedCrx};

/// Most bytes an archive may unpack to (EXT-09).
pub const MAX_UNPACKED_BYTES: u64 = 512 * 1024 * 1024;

const STAGING_PREFIX: &str = ".staging-";
const OLD_PREFIX: &str = ".old-";

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// An extension moved into place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unpacked {
    pub id: ExtensionId,
    /// `extensions_dir/<id>`.
    pub dir: PathBuf,
    pub info: ManifestInfo,
    /// The replaced version, kept until the engine accepts the new one (EXT-12, design R8).
    pub previous: Option<PathBuf>,
}

/// Extract a verified package to `extensions_dir/<id>` (EXT-08). Nothing is written outside a
/// staging folder until extraction completes, and a failure removes it (DATA-03).
pub fn unpack(crx: &VerifiedCrx<'_>, extensions_dir: &Path) -> Result<Unpacked, CrxError> {
    unpack_with_limit(crx, extensions_dir, MAX_UNPACKED_BYTES)
}

/// [`unpack`] with another size cap, for tests.
pub fn unpack_with_limit(
    crx: &VerifiedCrx<'_>,
    extensions_dir: &Path,
    limit: u64,
) -> Result<Unpacked, CrxError> {
    fs::create_dir_all(extensions_dir)?;
    let id = crx.id().clone();
    let staging = extensions_dir.join(format!("{STAGING_PREFIX}{id}-{}", unique()));
    let result = extract(crx.archive(), &staging, limit)
        .and_then(|()| prepare(&staging, crx.developer_key()))
        .and_then(|info| swap_in(&staging, extensions_dir, &id).map(|r| (info, r)));
    match result {
        Ok((info, (dir, previous))) => Ok(Unpacked {
            id,
            dir,
            info,
            previous,
        }),
        Err(e) => {
            let _ = fs::remove_dir_all(&staging);
            Err(e)
        }
    }
}

/// Unpack a release zip whose extension sits in its top folder `root` (AdNauseam's GitHub
/// releases, ADN-01) to `extensions_dir/<id>`. The manifest must carry a `key` whose ID is `id`;
/// it is not rewritten. The same extraction checks and staging as [`unpack`] apply (ADN-02).
pub fn unpack_zip_folder(
    archive: &[u8],
    root: &str,
    id: &ExtensionId,
    extensions_dir: &Path,
) -> Result<Unpacked, CrxError> {
    fs::create_dir_all(extensions_dir)?;
    let staging = extensions_dir.join(format!("{STAGING_PREFIX}{id}-{}", unique()));
    let result = extract(archive, &staging, MAX_UNPACKED_BYTES)
        .and_then(|()| keyed_folder(&staging.join(root), id))
        .and_then(|info| swap_in(&staging.join(root), extensions_dir, id).map(|r| (info, r)));
    let _ = fs::remove_dir_all(&staging);
    let (info, (dir, previous)) = result?;
    Ok(Unpacked {
        id: id.clone(),
        dir,
        info,
        previous,
    })
}

/// The folder's manifest info, when its `key` gives `id`; `_metadata` removed.
fn keyed_folder(dir: &Path, id: &ExtensionId) -> Result<ManifestInfo, CrxError> {
    let manifest = manifest::read_json(&dir.join("manifest.json")).ok_or(CrxError::Manifest)?;
    let key = manifest
        .get("key")
        .and_then(Value::as_str)
        .and_then(|k| base64::engine::general_purpose::STANDARD.decode(k).ok())
        .ok_or(CrxError::IdMismatch)?;
    if &ExtensionId::from_public_key(&key) != id {
        return Err(CrxError::IdMismatch);
    }
    let metadata = dir.join("_metadata");
    if metadata.exists() {
        fs::remove_dir_all(&metadata)?;
    }
    manifest::read(dir)
}

fn unique() -> String {
    format!(
        "{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

/// Extract every entry under `dest`, refusing paths that escape it, links, and archives that
/// unpack to more than `limit` bytes, counted while streaming (EXT-09).
fn extract(archive: &[u8], dest: &Path, limit: u64) -> Result<(), CrxError> {
    let mut zip =
        zip::ZipArchive::new(io::Cursor::new(archive)).map_err(|_| CrxError::UnsafeArchive)?;
    fs::create_dir_all(dest)?;
    let mut total = 0u64;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(|_| CrxError::UnsafeArchive)?;
        // The raw name must already be relative: a drive, root or `..` is refused outright
        // rather than rewritten, and `enclosed_name` checks the rest.
        let raw = entry
            .name()
            .map_err(|_| CrxError::UnsafeArchive)?
            .replace('\\', "/");
        if raw.starts_with('/') || raw.split('/').any(|c| c == ".." || c.contains(':')) {
            return Err(CrxError::UnsafeArchive);
        }
        let relative = entry.enclosed_name().ok_or(CrxError::UnsafeArchive)?;
        if entry.is_symlink() || relative.as_os_str().is_empty() {
            return Err(CrxError::UnsafeArchive);
        }
        let path = dest.join(&relative);
        if entry.is_dir() {
            fs::create_dir_all(&path)?;
            continue;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = fs::File::create(&path)?;
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = entry.read(&mut buf).map_err(|_| CrxError::UnsafeArchive)?;
            if n == 0 {
                break;
            }
            total += n as u64;
            if total > limit {
                return Err(CrxError::UnsafeArchive);
            }
            file.write_all(&buf[..n])?;
        }
    }
    Ok(())
}

/// Remove `_metadata`, which WebView2 refuses, and pin the ID by writing the developer key into
/// the manifest (EXT-08).
fn prepare(dir: &Path, developer_key: &[u8]) -> Result<ManifestInfo, CrxError> {
    let metadata = dir.join("_metadata");
    if metadata.exists() {
        fs::remove_dir_all(&metadata)?;
    }
    let manifest_path = dir.join("manifest.json");
    let mut manifest = manifest::read_json(&manifest_path).ok_or(CrxError::Manifest)?;
    let object = manifest.as_object_mut().ok_or(CrxError::Manifest)?;
    let key = base64::engine::general_purpose::STANDARD.encode(developer_key);
    object.insert("key".into(), Value::String(key));
    let bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| CrxError::Io(e.to_string()))?;
    fs::write(&manifest_path, bytes)?;
    manifest::read(dir)
}

/// Move the staged folder to `<id>`. An existing version is renamed aside first and returned,
/// so it can be restored if the engine refuses the new one (EXT-12, DATA-03).
fn swap_in(
    staging: &Path,
    extensions_dir: &Path,
    id: &ExtensionId,
) -> Result<(PathBuf, Option<PathBuf>), CrxError> {
    let target = extensions_dir.join(id.as_str());
    let previous = if target.exists() {
        let old = extensions_dir.join(format!("{OLD_PREFIX}{id}-{}", unique()));
        fs::rename(&target, &old)?;
        Some(old)
    } else {
        None
    };
    if let Err(e) = fs::rename(staging, &target) {
        if let Some(old) = &previous {
            let _ = fs::rename(old, &target);
        }
        return Err(e.into());
    }
    Ok((target, previous))
}

/// Put a replaced version back after the engine refused the new one (EXT-12, EXT-14).
pub fn restore(unpacked: &Unpacked) -> Result<(), CrxError> {
    fs::remove_dir_all(&unpacked.dir)?;
    if let Some(old) = &unpacked.previous {
        fs::rename(old, &unpacked.dir)?;
    }
    Ok(())
}

/// Delete the replaced version once the engine accepted the new one.
pub fn finish(unpacked: &Unpacked) {
    if let Some(old) = &unpacked.previous {
        let _ = fs::remove_dir_all(old);
    }
}

/// What startup recovery did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Recovery {
    /// Extensions whose previous version was put back after an interrupted replace.
    pub restored: Vec<ExtensionId>,
}

/// Clean up after a crash mid-install: put back a replaced version whose new folder never
/// arrived, then delete every staging and old folder (DATA-03, design R4).
pub fn recover(extensions_dir: &Path) -> Recovery {
    let mut recovery = Recovery::default();
    let Ok(read) = fs::read_dir(extensions_dir) else {
        return recovery;
    };
    let mut leftovers: Vec<PathBuf> = read
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            p.is_dir() && (name.starts_with(STAGING_PREFIX) || name.starts_with(OLD_PREFIX))
        })
        .collect();
    // Newest first, so the latest replaced version is the one restored.
    leftovers.sort_by_key(|p| std::cmp::Reverse(fs::metadata(p).and_then(|m| m.modified()).ok()));
    for path in &leftovers {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let Some(rest) = name.strip_prefix(OLD_PREFIX) else {
            continue;
        };
        let Some(id) = rest
            .get(..ExtensionId::LEN)
            .and_then(|s| ExtensionId::parse(s).ok())
        else {
            continue;
        };
        let target = extensions_dir.join(id.as_str());
        if !target.exists() && fs::rename(path, &target).is_ok() {
            recovery.restored.push(id);
        }
    }
    for path in leftovers {
        if path.exists() {
            let _ = fs::remove_dir_all(&path);
        }
    }
    recovery
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Entry, Package, developer_id};
    use crate::{crx3, testing::Signer};

    #[test]
    fn adn_01_a_release_zip_folder_unpacks_to_its_id_keeping_its_key() {
        let dir = tempfile::tempdir().expect("tempdir");
        let zip = crate::testing::release_zip("ext.chromium", "3.29.6", true);
        let id = developer_id();
        let unpacked = unpack_zip_folder(&zip, "ext.chromium", &id, dir.path()).expect("unpack");
        assert_eq!(unpacked.dir, dir.path().join(id.as_str()));
        assert_eq!(unpacked.info.version, "3.29.6");
        assert_eq!(unpacked.info.popup.as_deref(), Some("menu.html"));
        assert!(!unpacked.dir.join("_metadata").exists());
        assert!(unpacked.dir.join("background.html").is_file());
        assert_eq!(names(dir.path()), vec![id.to_string()], "no staging left");
        let manifest = manifest::read_json(&unpacked.dir.join("manifest.json")).expect("json");
        assert!(manifest.get("key").is_some());
    }

    #[test]
    fn adn_02_a_release_zip_with_another_or_no_key_or_unsafe_paths_installs_nothing() {
        let id = developer_id();
        let other = ExtensionId::parse("abcdefghijklmnopabcdefghijklmnop").expect("id");
        let keyed = crate::testing::release_zip("ext.chromium", "1.0", true);
        let unkeyed = crate::testing::release_zip("ext.chromium", "1.0", false);
        let escaping = Package::new()
            .entries(vec![Entry::File("../evil.txt".into(), b"x".to_vec())])
            .archive();
        for (zip, root, want, error) in [
            (&keyed, "ext.chromium", &other, CrxError::IdMismatch),
            (&unkeyed, "ext.chromium", &id, CrxError::IdMismatch),
            (&keyed, "elsewhere", &id, CrxError::Manifest),
            (&escaping, "ext.chromium", &id, CrxError::UnsafeArchive),
            (
                &b"not a zip".to_vec(),
                "ext.chromium",
                &id,
                CrxError::UnsafeArchive,
            ),
        ] {
            let dir = tempfile::tempdir().expect("tempdir");
            let got = unpack_zip_folder(zip, root, want, dir.path()).expect_err("refused");
            assert_eq!(got, error);
            assert!(names(dir.path()).is_empty(), "{:?}", names(dir.path()));
        }
    }

    fn verified(bytes: &[u8]) -> VerifiedCrx<'_> {
        crx3::verify(crx3::parse(bytes).expect("parse"), &developer_id()).expect("verify")
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .expect("read dir")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn ext_08_extracts_to_the_id_folder_without_metadata_and_with_the_developer_key() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bytes = Package::new().build();
        let unpacked = unpack(&verified(&bytes), dir.path()).expect("unpack");
        let id = developer_id();
        assert_eq!(unpacked.dir, dir.path().join(id.as_str()));
        assert_eq!(names(dir.path()), vec![id.to_string()]);
        assert!(!unpacked.dir.join("_metadata").exists());
        assert!(unpacked.dir.join("background.js").exists());
        let manifest = manifest::read_json(&unpacked.dir.join("manifest.json")).expect("json");
        let key = manifest["key"].as_str().expect("key");
        let der = base64::engine::general_purpose::STANDARD
            .decode(key)
            .expect("base64");
        assert_eq!(
            ExtensionId::from_public_key(&der),
            id,
            "the key pins the store ID"
        );
        assert_eq!(der, Signer::developer().public_key());
        assert_eq!(unpacked.info.name, "Test Extension");
        assert_eq!(unpacked.info.version, "1.2.3");
        assert_eq!(manifest["manifest_version"], 3, "other fields are kept");
    }

    #[test]
    fn ext_09_entries_escaping_the_folder_are_refused_and_nothing_is_left() {
        for bad in [
            "../evil.txt",
            "a/../../evil.txt",
            "/abs.txt",
            "C:/evil.txt",
            "a:b.txt",
            "..\\evil.txt",
        ] {
            let dir = tempfile::tempdir().expect("tempdir");
            let ext = dir.path().join("Extensions");
            let bytes = Package::new().file(bad, b"x").build();
            assert_eq!(
                unpack(&verified(&bytes), &ext).map(|_| ()),
                Err(CrxError::UnsafeArchive),
                "{bad}"
            );
            assert!(names(&ext).is_empty(), "{bad}: {:?}", names(&ext));
            assert!(!dir.path().join("evil.txt").exists());
        }
        assert_eq!(
            CrxError::UnsafeArchive.to_string(),
            "Unsafe extension archive"
        );
    }

    #[test]
    fn ext_09_symlinks_are_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bytes = Package::new()
            .entries(vec![
                Entry::File(
                    "manifest.json".into(),
                    br#"{"name":"x","version":"1"}"#.to_vec(),
                ),
                Entry::Symlink("link".into(), "../../outside".into()),
            ])
            .build();
        assert_eq!(
            unpack(&verified(&bytes), dir.path()).map(|_| ()),
            Err(CrxError::UnsafeArchive)
        );
        assert!(names(dir.path()).is_empty());
    }

    #[test]
    fn ext_09_archives_unpacking_past_the_cap_are_refused_while_streaming() {
        assert_eq!(MAX_UNPACKED_BYTES, 512 * 1024 * 1024);
        let dir = tempfile::tempdir().expect("tempdir");
        let bytes = Package::new().file("big.bin", &vec![0u8; 4096]).build();
        let crx = verified(&bytes);
        assert_eq!(
            unpack_with_limit(&crx, dir.path(), 4000).map(|_| ()),
            Err(CrxError::UnsafeArchive)
        );
        assert!(names(dir.path()).is_empty());
        assert!(unpack_with_limit(&crx, dir.path(), 8192).is_ok());
    }

    #[test]
    fn data_03_a_failed_install_leaves_no_partial_folder() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bytes = Package::new().file("manifest.json", b"not json").build();
        assert_eq!(
            unpack(&verified(&bytes), dir.path()).map(|_| ()),
            Err(CrxError::Manifest)
        );
        assert!(names(dir.path()).is_empty());
    }

    #[test]
    fn ext_12_replacing_keeps_the_old_version_aside_until_finished() {
        let dir = tempfile::tempdir().expect("tempdir");
        let v1 = Package::new().file("v1.txt", b"1").build();
        unpack(&verified(&v1), dir.path()).expect("first");
        let v2 = Package::new().file("v2.txt", b"2").build();
        let second = unpack(&verified(&v2), dir.path()).expect("second");
        assert!(second.dir.join("v2.txt").exists());
        assert!(!second.dir.join("v1.txt").exists());
        let old = second.previous.clone().expect("old version kept");
        assert!(old.join("v1.txt").exists());
        finish(&second);
        assert_eq!(names(dir.path()), vec![developer_id().to_string()]);
    }

    #[test]
    fn data_03_restore_puts_the_previous_version_back() {
        let dir = tempfile::tempdir().expect("tempdir");
        unpack(
            &verified(&Package::new().file("v1.txt", b"1").build()),
            dir.path(),
        )
        .expect("v1");
        let v2 = Package::new().file("v2.txt", b"2").build();
        let second = unpack(&verified(&v2), dir.path()).expect("v2");
        restore(&second).expect("restore");
        assert!(second.dir.join("v1.txt").exists());
        assert!(!second.dir.join("v2.txt").exists());
        assert_eq!(names(dir.path()), vec![developer_id().to_string()]);
    }

    #[test]
    fn data_03_recover_restores_an_interrupted_replace_and_clears_leftovers() {
        let dir = tempfile::tempdir().expect("tempdir");
        let id = developer_id();
        let old = dir.path().join(format!(".old-{id}-1-0"));
        fs::create_dir_all(&old).expect("old");
        fs::write(old.join("manifest.json"), b"{}").expect("write");
        let staging = dir.path().join(format!(".staging-{id}-1-1"));
        fs::create_dir_all(staging.join("half")).expect("staging");
        let other = ExtensionId::from_raw(&[3; 16]);
        fs::create_dir_all(dir.path().join(other.as_str())).expect("installed");
        fs::create_dir_all(dir.path().join(format!(".old-{other}-1-2"))).expect("stale old");
        let recovery = recover(dir.path());
        assert_eq!(recovery.restored, vec![id.clone()]);
        assert_eq!(names(dir.path()), {
            let mut v = vec![id.to_string(), other.to_string()];
            v.sort();
            v
        });
        assert!(dir.path().join(id.as_str()).join("manifest.json").exists());
    }
}
