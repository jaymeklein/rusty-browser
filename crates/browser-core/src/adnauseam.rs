//! AdNauseam, installed by default from one pinned GitHub release (ADN-01, ADN-02, ADN-07).
//!
//! It is not on the Chrome Web Store, so there is no store signature: the download is accepted
//! only when its SHA-256 is the pinned one and its manifest `key` gives the pinned ID.

use std::path::Path;

use crx::ExtensionId;
use crx::unpack::Unpacked;
use sha2::{Digest, Sha256};

use crate::install::{Downloader, MAX_CRX_BYTES};

/// One release of one extension, pinned by URL and checksum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pin {
    pub id: &'static str,
    pub version: &'static str,
    pub url: &'static str,
    /// Lower-case hex SHA-256 of the file at `url`.
    pub sha256: &'static str,
    /// The zip's top folder that holds the extension.
    pub root: &'static str,
}

/// AdNauseam v3.29.6 for Chromium (spec External behavior).
pub const PIN: Pin = Pin {
    id: "dkoaabhijcomjinndlgbmfnmnjnmdeeb",
    version: "3.29.6",
    url: "https://github.com/dhowe/AdNauseam/releases/download/v3.29.6/adnauseam-v3.29.6.chromium.zip",
    sha256: "a8aa9c2ffa9ea20cfd78bb8af5c09c92783e01f3dc305195663d6ea1ecf32b7b",
    root: "adnauseam.chromium",
};

impl Pin {
    pub fn extension_id(&self) -> ExtensionId {
        ExtensionId::parse(self.id).expect("a pinned ID is valid")
    }

    /// Whether `extensions_dir` lacks this release: no folder, an unreadable manifest, or
    /// another version (ADN-01, ADN-07).
    pub fn needs_install(&self, extensions_dir: &Path) -> bool {
        crx::manifest::read(&extensions_dir.join(self.id))
            .map_or(true, |m| m.version != self.version)
    }

    /// Download the pinned file, check its SHA-256 and unpack it to `extensions_dir/<id>`.
    /// The error is the reason shown in [`failed`] (ADN-02).
    pub fn prepare(
        &self,
        downloader: &dyn Downloader,
        extensions_dir: &Path,
    ) -> Result<Unpacked, String> {
        let bytes = downloader
            .get(self.url, MAX_CRX_BYTES)
            .map_err(|e| format!("Download failed: {e}"))?;
        let digest: String = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if digest != self.sha256 {
            return Err("the download does not match the pinned checksum".into());
        }
        crx::unpack::unpack_zip_folder(&bytes, self.root, &self.extension_id(), extensions_dir)
            .map_err(|e| e.to_string())
    }
}

/// How long both blockers run after a start or an AdNauseam install, while AdNauseam gets
/// ready (spec Q7; it took 1.5-2.0 s in the spike).
pub const HANDOVER_MS: u32 = 5_000;

/// The shield's tooltip while AdNauseam blocks (ADN-06).
pub const SHIELD_TIP: &str = "AdNauseam is blocking ads. Use its menu (🧩) to pause it on a site.";

/// Shown above the settings page's filter lists while AdNauseam blocks (ADN-06).
pub const SETTINGS_NOTE: &str =
    "AdNauseam is blocking ads; these lists apply while it is switched off.";

/// The status-bar message for a failed install (ADN-02).
pub fn failed(reason: &str) -> String {
    format!("AdNauseam could not be installed: {reason}. Trying again at the next start.")
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::install::{Fetched, NetError};
    use crx::testing::{developer_id, release_zip};

    struct Served {
        response: Result<Vec<u8>, NetError>,
        asked: RefCell<Vec<(String, u64)>>,
    }

    impl Downloader for Served {
        fn fetch(&self, url: &str, _: Option<&str>, max: u64) -> Result<Fetched, NetError> {
            self.asked.borrow_mut().push((url.to_owned(), max));
            self.response
                .clone()
                .map(|bytes| Fetched::Body { bytes, etag: None })
        }
    }

    fn served(response: Result<Vec<u8>, NetError>) -> Served {
        Served {
            response,
            asked: RefCell::new(Vec::new()),
        }
    }

    fn hex(bytes: &[u8]) -> &'static str {
        let s: String = Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Box::leak(s.into_boxed_str())
    }

    fn test_pin(zip: &[u8]) -> Pin {
        Pin {
            id: Box::leak(developer_id().to_string().into_boxed_str()),
            version: "3.29.6",
            url: "https://example.test/ext.zip",
            sha256: hex(zip),
            root: "ext.chromium",
        }
    }

    #[test]
    fn adn_01_the_pin_names_the_v3_29_6_chromium_release_and_a_valid_id() {
        assert_eq!(
            PIN.url,
            "https://github.com/dhowe/AdNauseam/releases/download/v3.29.6/adnauseam-v3.29.6.chromium.zip"
        );
        assert_eq!(
            PIN.extension_id().as_str(),
            "dkoaabhijcomjinndlgbmfnmnjnmdeeb"
        );
        assert_eq!(PIN.sha256.len(), 64);
        assert_eq!(PIN.root, "adnauseam.chromium");
    }

    #[test]
    fn adn_01_prepare_downloads_only_the_pinned_url_capped_and_unpacks_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let zip = release_zip("ext.chromium", "3.29.6", true);
        let pin = test_pin(&zip);
        let dl = served(Ok(zip));
        let unpacked = pin.prepare(&dl, dir.path()).expect("prepared");
        assert_eq!(
            *dl.asked.borrow(),
            vec![(pin.url.to_owned(), MAX_CRX_BYTES)]
        );
        assert_eq!(unpacked.dir, dir.path().join(pin.id));
        assert!(!pin.needs_install(dir.path()));
    }

    #[test]
    fn adn_01_adn_07_needs_install_when_missing_or_another_version() {
        let dir = tempfile::tempdir().expect("tempdir");
        let old = release_zip("ext.chromium", "3.29.5", true);
        let pin = test_pin(&old);
        assert!(pin.needs_install(dir.path()), "missing");
        pin.prepare(&served(Ok(old)), dir.path()).expect("old");
        assert!(
            pin.needs_install(dir.path()),
            "3.29.5 is not the pinned 3.29.6"
        );
    }

    #[test]
    fn adn_02_a_failed_or_tampered_download_installs_nothing_and_names_the_reason() {
        let zip = release_zip("ext.chromium", "3.29.6", true);
        let pin = test_pin(&zip);
        let mut tampered = zip.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 1;
        for (response, reason) in [
            (Err(NetError::Status(404)), "Download failed: HTTP 404"),
            (
                Err(NetError::TooLarge { limit_mib: 256 }),
                "Download failed: package larger than 256 MiB",
            ),
            (
                Ok(tampered),
                "the download does not match the pinned checksum",
            ),
        ] {
            let dir = tempfile::tempdir().expect("tempdir");
            assert_eq!(
                pin.prepare(&served(response), dir.path())
                    .expect_err("refused"),
                reason
            );
            assert_eq!(std::fs::read_dir(dir.path()).map_or(0, |r| r.count()), 0);
        }
        assert_eq!(
            failed("Download failed: HTTP 404"),
            "AdNauseam could not be installed: Download failed: HTTP 404. Trying again at the next start."
        );
    }
}
