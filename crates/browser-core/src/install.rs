//! Installing an extension from the Chrome Web Store: download, verify, unpack (EXT-04…EXT-10).
//! [`prepare`] runs on a worker thread; the controller adds the result to the engine.

use std::fmt;
use std::path::Path;

use crx::unpack::Unpacked;
use crx::{ExtensionId, crx3, store};

/// Largest package downloaded (EXT-10).
pub const MAX_CRX_BYTES: u64 = 256 * 1024 * 1024;

/// Why a download failed (EXT-10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetError {
    /// An HTTP status other than 200.
    Status(u16),
    /// The body passed the size limit while it was read.
    TooLarge { limit_mib: u64 },
    /// A network error or the 60-second timeout.
    Other(String),
}

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NetError::Status(code) => write!(f, "HTTP {code}"),
            NetError::TooLarge { limit_mib } => write!(f, "package larger than {limit_mib} MiB"),
            NetError::Other(reason) => f.write_str(reason),
        }
    }
}

/// The answer to a conditional download (ADB-04).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fetched {
    /// 304: the copy named by the ETag is still current.
    NotModified,
    Body {
        bytes: Vec<u8>,
        etag: Option<String>,
    },
}

/// The browser's own downloads: no cookies, its own user agent (PRIV-02).
pub trait Downloader {
    /// GET `url`, sending `If-None-Match` when an ETag is given, and refusing bodies over
    /// `max_bytes` while reading.
    fn fetch(
        &self,
        url: &str,
        if_none_match: Option<&str>,
        max_bytes: u64,
    ) -> Result<Fetched, NetError>;

    /// GET `url` unconditionally.
    fn get(&self, url: &str, max_bytes: u64) -> Result<Vec<u8>, NetError> {
        match self.fetch(url, None, max_bytes)? {
            Fetched::Body { bytes, .. } => Ok(bytes),
            Fetched::NotModified => Err(NetError::Status(304)),
        }
    }
}

/// Download, verify and unpack `id` into `extensions_dir/<id>`. Nothing is written before the
/// package verifies (design N4). The error is the message the user sees.
pub fn prepare(
    id: &ExtensionId,
    prodversion: &str,
    downloader: &dyn Downloader,
    extensions_dir: &Path,
) -> Result<Unpacked, String> {
    let url = store::download_url(id, prodversion);
    let bytes = downloader
        .get(&url, MAX_CRX_BYTES)
        .map_err(|e| format!("Download failed: {e}"))?;
    let parsed = crx3::parse(&bytes).map_err(|e| e.to_string())?;
    let verified = crx3::verify(parsed, id).map_err(|e| e.to_string())?;
    crx::unpack::unpack(&verified, extensions_dir).map_err(|e| e.to_string())
}

/// The message after an install succeeded (EXT-11).
pub fn installed_message(name: &str, version: &str) -> String {
    format!("{name} {version} installed")
}

/// The message when the engine refuses an extension (EXT-14).
pub fn refused_message(error: &str) -> String {
    format!("The engine refused this extension: {error}")
}

pub const ALREADY_INSTALLING: &str = "Already installing";

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crx::testing::{Package, developer_id};

    /// Answers every URL with one response and records what was asked.
    struct FakeDownloader {
        response: Result<Vec<u8>, NetError>,
        asked: RefCell<Vec<(String, u64)>>,
    }

    impl FakeDownloader {
        fn new(response: Result<Vec<u8>, NetError>) -> Self {
            Self {
                response,
                asked: RefCell::new(Vec::new()),
            }
        }
    }

    impl Downloader for FakeDownloader {
        fn fetch(&self, url: &str, _: Option<&str>, max_bytes: u64) -> Result<Fetched, NetError> {
            self.asked.borrow_mut().push((url.to_owned(), max_bytes));
            self.response
                .clone()
                .map(|bytes| Fetched::Body { bytes, etag: None })
        }
    }

    fn entries(dir: &Path) -> usize {
        std::fs::read_dir(dir).map(|r| r.count()).unwrap_or(0)
    }

    #[test]
    fn ext_04_downloads_from_the_store_with_the_runtime_version_and_size_cap() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dl = FakeDownloader::new(Ok(Package::new().build()));
        prepare(&developer_id(), "159.0.4402.78", &dl, dir.path()).expect("prepare");
        let asked = dl.asked.borrow();
        assert_eq!(asked.len(), 1);
        assert_eq!(
            asked[0].0,
            store::download_url(&developer_id(), "159.0.4402.78")
        );
        assert!(
            asked[0]
                .0
                .starts_with("https://clients2.google.com/service/update2/crx?response=redirect")
        );
        assert_eq!(asked[0].1, 256 * 1024 * 1024);
    }

    #[test]
    fn ext_08_a_verified_package_is_unpacked_into_its_id_folder() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dl = FakeDownloader::new(Ok(Package::new().build()));
        let unpacked = prepare(&developer_id(), "159.0", &dl, dir.path()).expect("prepare");
        assert_eq!(unpacked.dir, dir.path().join(developer_id().as_str()));
        assert_eq!(unpacked.info.name, "Test Extension");
    }

    #[test]
    fn ext_10_download_failures_name_the_reason_and_write_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        for (error, message) in [
            (NetError::Status(404), "Download failed: HTTP 404"),
            (
                NetError::TooLarge { limit_mib: 256 },
                "Download failed: package larger than 256 MiB",
            ),
            (
                NetError::Other("timed out".into()),
                "Download failed: timed out",
            ),
        ] {
            let dl = FakeDownloader::new(Err(error));
            assert_eq!(
                prepare(&developer_id(), "159.0", &dl, dir.path()).map(|_| ()),
                Err(message.into())
            );
        }
        assert_eq!(entries(dir.path()), 0);
    }

    #[test]
    fn ext_05_ext_06_ext_07_refused_packages_write_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut tampered = Package::new().build();
        let at = tampered.len() - 40;
        tampered[at] ^= 1;
        for (bytes, message) in [
            (
                b"PK\x03\x04".to_vec(),
                "Not a valid extension package (CRX3 required)",
            ),
            (tampered, "Signature check failed"),
        ] {
            let dl = FakeDownloader::new(Ok(bytes));
            assert_eq!(
                prepare(&developer_id(), "1", &dl, dir.path()).map(|_| ()),
                Err(message.into())
            );
        }
        let other = ExtensionId::from_raw(&[9; 16]);
        let dl = FakeDownloader::new(Ok(Package::new().build()));
        assert_eq!(
            prepare(&other, "1", &dl, dir.path()).map(|_| ()),
            Err("Extension ID does not match its signing key".into())
        );
        assert_eq!(entries(dir.path()), 0);
    }

    #[test]
    fn ext_11_ext_14_messages() {
        assert_eq!(
            installed_message("uBlock Origin Lite", "2025.1"),
            "uBlock Origin Lite 2025.1 installed"
        );
        assert_eq!(
            refused_message("E_INVALIDARG"),
            "The engine refused this extension: E_INVALIDARG"
        );
    }
}
