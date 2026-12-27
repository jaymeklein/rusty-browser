//! Where Rusty Browser keeps its files.

use std::io;
use std::path::{Path, PathBuf};

/// The on-disk layout under `%LOCALAPPDATA%\RustyBrowser`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub root: PathBuf,
    /// The WebView2 user data folder. It is never deleted or cleared by the browser (SESS-01).
    pub profile: PathBuf,
    /// History, bookmarks and settings files (DATA-01).
    pub data: PathBuf,
    /// Unpacked extensions, one folder per ID (EXT-08).
    pub extensions: PathBuf,
    /// Filter lists and the cached ad-block engine (ADB-03, ADB-05).
    pub adblock: PathBuf,
    /// `rusty.log` (OBS-01).
    pub logs: PathBuf,
}

impl Paths {
    /// The layout under a given local application data folder.
    pub fn under(local_app_data: &Path) -> Self {
        let root = local_app_data.join("RustyBrowser");
        Self {
            profile: root.join("Profile"),
            data: root.join("data"),
            extensions: root.join("Extensions"),
            adblock: root.join("adblock"),
            logs: root.join("logs"),
            root,
        }
    }

    /// The layout under the user's `%LOCALAPPDATA%`.
    pub fn discover() -> anyhow::Result<Self> {
        let base = std::env::var_os("LOCALAPPDATA")
            .ok_or_else(|| anyhow::anyhow!("LOCALAPPDATA is not set"))?;
        Ok(Self::under(Path::new(&base)))
    }

    /// Create every folder of the layout that does not exist yet.
    pub fn ensure(&self) -> io::Result<()> {
        std::fs::create_dir_all(&self.profile)?;
        std::fs::create_dir_all(&self.extensions)?;
        std::fs::create_dir_all(&self.adblock)?;
        std::fs::create_dir_all(&self.logs)?;
        std::fs::create_dir_all(&self.data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sess_01_keeps_browsing_data_in_rustybrowser_profile_under_local_app_data() {
        let base = Path::new(r"C:\Users\someone\AppData\Local");
        let paths = Paths::under(base);
        assert_eq!(paths.profile, base.join("RustyBrowser").join("Profile"));
    }

    #[test]
    fn ext_08_extensions_live_in_rustybrowser_extensions() {
        let base = Path::new(r"C:\Users\someone\AppData\Local");
        assert_eq!(
            Paths::under(base).extensions,
            base.join("RustyBrowser").join("Extensions")
        );
    }

    #[test]
    fn sess_01_ensure_creates_the_profile_folder_and_keeps_existing_data() {
        let dir = tempfile::tempdir().expect("tempdir");
        let paths = Paths::under(dir.path());
        paths.ensure().expect("ensure");
        let cookie = paths.profile.join("EBWebView").join("Cookies");
        std::fs::create_dir_all(cookie.parent().expect("parent")).expect("mkdir");
        std::fs::write(&cookie, b"session").expect("write");
        paths.ensure().expect("ensure twice");
        assert_eq!(std::fs::read(&cookie).expect("read"), b"session");
    }
}
