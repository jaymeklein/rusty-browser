//! Extensions as the browser tracks them: the installs in progress (EXT-12, EXT-13) and what the
//! engine profile holds. The folder `Extensions\<id>` is the record of an extension installed
//! through the browser; there is no registry file (design R9).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crx::ExtensionId;
use crx::unpack::Unpacked;

/// One extension in the engine profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileExtension {
    pub id: String,
    pub name: String,
    pub enabled: bool,
}

/// An install between its start and the engine's answer.
#[derive(Debug, Clone)]
struct Pending {
    /// Whether the extension was enabled before this install replaced it (EXT-12).
    was_enabled: Option<bool>,
    unpacked: Option<Unpacked>,
}

/// What the controller should do after an install step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    /// Add the unpacked folder to the profile.
    Add(ExtensionId, PathBuf),
    /// Tell the user; the install is over.
    Done(String),
    /// The engine took it; disable it again when it was disabled before (EXT-12).
    Installed {
        message: String,
        disable: Option<String>,
    },
}

#[derive(Debug, Default)]
pub struct Extensions {
    dir: PathBuf,
    installing: BTreeMap<ExtensionId, Pending>,
    profile: Vec<ProfileExtension>,
    listed_once: bool,
}

impl Extensions {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            ..Self::default()
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn profile(&self) -> &[ProfileExtension] {
        &self.profile
    }

    pub fn is_installing(&self, id: &str) -> bool {
        self.installing.keys().any(|k| k.as_str() == id)
    }

    /// Start installing `id`. Returns false when it is already being installed (EXT-13).
    pub fn begin(&mut self, id: &ExtensionId) -> bool {
        if self.installing.contains_key(id) {
            return false;
        }
        let was_enabled = self
            .profile
            .iter()
            .find(|e| e.id == id.as_str())
            .map(|e| e.enabled);
        self.installing.insert(
            id.clone(),
            Pending {
                was_enabled,
                unpacked: None,
            },
        );
        true
    }

    /// The worker finished downloading, verifying and unpacking.
    pub fn prepared(&mut self, id: &ExtensionId, result: Result<Box<Unpacked>, String>) -> Next {
        match result {
            Ok(unpacked) => {
                let dir = unpacked.dir.clone();
                if let Some(pending) = self.installing.get_mut(id) {
                    pending.unpacked = Some(*unpacked);
                }
                Next::Add(id.clone(), dir)
            }
            Err(message) => {
                self.installing.remove(id);
                Next::Done(message)
            }
        }
    }

    /// The engine accepted or refused the unpacked folder (EXT-11, EXT-12, EXT-14).
    pub fn added(&mut self, id: &ExtensionId, result: Result<(), String>) -> Next {
        let Some(pending) = self.installing.remove(id) else {
            return Next::Done(String::new());
        };
        let Some(unpacked) = pending.unpacked else {
            return Next::Done(String::new());
        };
        match result {
            Ok(()) => {
                crx::unpack::finish(&unpacked);
                let message =
                    crate::install::installed_message(&unpacked.info.name, &unpacked.info.version);
                let disable = (pending.was_enabled == Some(false)).then(|| id.to_string());
                Next::Installed { message, disable }
            }
            Err(error) => {
                if let Err(e) = crx::unpack::restore(&unpacked) {
                    tracing::error!("restoring {} failed: {e}", unpacked.dir.display());
                }
                Next::Done(crate::install::refused_message(&error))
            }
        }
    }

    /// The profile's extensions. The first listing after startup also returns the folders the
    /// profile lacks, so an install interrupted before the engine took it is completed.
    pub fn listed(&mut self, list: Vec<ProfileExtension>) -> Vec<(ExtensionId, PathBuf)> {
        self.profile = list;
        if std::mem::replace(&mut self.listed_once, true) {
            return Vec::new();
        }
        self.folders()
            .into_iter()
            .filter(|id| !self.profile.iter().any(|e| e.id == id.as_str()))
            .map(|id| {
                let dir = self.dir.join(id.as_str());
                (id, dir)
            })
            .collect()
    }

    /// The IDs with a folder in the extensions directory.
    pub fn folders(&self) -> Vec<ExtensionId> {
        let Ok(read) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut ids: Vec<ExtensionId> = read
            .flatten()
            .filter(|e| e.path().is_dir())
            .filter_map(|e| ExtensionId::parse(e.file_name().to_str()?).ok())
            .collect();
        ids.sort();
        ids
    }
}

#[cfg(test)]
mod tests {
    use crx::testing::{Package, developer_id};

    use crate::browser::{MENU_ADD_THIS, MENU_INSTALL, MENU_MANAGE};
    use crate::fakes::Rig;
    use crate::internal::{self, Page};
    use crate::{Action, AppEvent, Browser, EngineEvent, JobResult};

    use super::*;

    const STORE_PAGE: &str = "https://chromewebstore.google.com/detail/test-extension/";

    fn started(dir: &Path) -> (Browser, Rig) {
        let mut rig = Rig::default();
        let mut browser = Browser::new();
        browser.set_extensions_dir(dir.to_path_buf());
        browser.start(&mut rig.ports());
        (browser, rig)
    }

    fn job(browser: &mut Browser, rig: &mut Rig, result: JobResult) {
        browser.handle(AppEvent::Job(result), &mut rig.ports());
    }

    fn ipc_install(browser: &mut Browser, rig: &mut Rig, input: &str) {
        let source = Page::Extensions.serve_url();
        let view = rig.engine.views.keys().next().copied().expect("a view");
        let body = serde_json::json!({ "cmd": "installExtension", "input": input }).to_string();
        browser.handle(AppEvent::Ipc { view, source, body }, &mut rig.ports());
    }

    /// Run the worker step for real against `bytes`, as the app's job thread would.
    fn prepared(dir: &Path, bytes: Vec<u8>) -> JobResult {
        struct Serve(Vec<u8>);
        impl crate::install::Downloader for Serve {
            fn get(&self, _: &str, _: u64) -> Result<Vec<u8>, crate::install::NetError> {
                Ok(self.0.clone())
            }
        }
        let id = developer_id();
        let result = crate::install::prepare(&id, "159.0", &Serve(bytes), dir).map(Box::new);
        JobResult::Prepared { id, result }
    }

    fn listed(id: &str, enabled: bool) -> JobResult {
        JobResult::Listed(vec![ProfileExtension {
            id: id.into(),
            name: "Test Extension".into(),
            enabled,
        }])
    }

    #[test]
    fn ext_01_store_pages_offer_add_to_rusty_browser_which_installs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut browser, mut rig) = started(dir.path());
        act(&mut browser, &mut rig, Action::OpenExtensionsMenu);
        assert_eq!(rig.shell.menu, vec![MENU_INSTALL, MENU_MANAGE]);
        let url = format!("{STORE_PAGE}{}", developer_id());
        act(&mut browser, &mut rig, Action::Submit(url));
        let view = rig.engine.views.keys().next().copied().expect("view");
        browser.handle(
            AppEvent::Engine(
                view,
                EngineEvent::UrlChanged(format!("{STORE_PAGE}{}?hl=en", developer_id())),
            ),
            &mut rig.ports(),
        );
        rig.shell.menu_pick = Some(MENU_ADD_THIS.into());
        act(&mut browser, &mut rig, Action::OpenExtensionsMenu);
        assert_eq!(
            rig.shell.menu,
            vec![MENU_INSTALL, MENU_MANAGE, MENU_ADD_THIS]
        );
        assert_eq!(rig.jobs.installs, vec![developer_id()]);
    }

    #[test]
    fn ext_02_install_from_the_store_opens_the_extensions_page_and_submits_links_or_ids() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut browser, mut rig) = started(dir.path());
        rig.shell.menu_pick = Some(MENU_INSTALL.into());
        act(&mut browser, &mut rig, Action::OpenExtensionsMenu);
        let shown: Vec<_> = rig.shell.tabs.iter().map(|t| t.label.clone()).collect();
        assert_eq!(shown.len(), 2, "{shown:?}");
        assert!(
            rig.engine
                .views
                .values()
                .any(|v| v.loads.last() == Some(&Page::Extensions.serve_url()))
        );
        let id = developer_id();
        ipc_install(
            &mut browser,
            &mut rig,
            &format!("https://chrome.google.com/webstore/detail/x/{id}?hl=de"),
        );
        assert_eq!(rig.jobs.installs, vec![id.clone()]);
        let other = crx::ExtensionId::from_raw(&[1; 16]);
        ipc_install(&mut browser, &mut rig, other.as_str());
        assert_eq!(rig.jobs.installs, vec![id, other]);
        assert!(internal::is_internal(&Page::Extensions.serve_url()));
    }

    #[test]
    fn ext_03_other_text_is_refused_and_nothing_downloads() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut browser, mut rig) = started(dir.path());
        ipc_install(&mut browser, &mut rig, "https://example.com/detail/abc");
        assert_eq!(
            rig.shell.status,
            "Not a Chrome Web Store extension link or ID"
        );
        assert!(rig.jobs.installs.is_empty());
    }

    #[test]
    fn ext_13_a_second_install_of_the_same_id_is_refused_while_the_first_runs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut browser, mut rig) = started(dir.path());
        ipc_install(&mut browser, &mut rig, developer_id().as_str());
        ipc_install(&mut browser, &mut rig, developer_id().as_str());
        assert_eq!(rig.shell.status, "Already installing");
        assert_eq!(rig.jobs.installs.len(), 1);
        // Once it finishes, the same ID can be installed again.
        job(
            &mut browser,
            &mut rig,
            prepared(dir.path(), b"junk".to_vec()),
        );
        ipc_install(&mut browser, &mut rig, developer_id().as_str());
        assert_eq!(rig.jobs.installs.len(), 2);
    }

    #[test]
    fn ext_08_ext_11_a_verified_package_is_added_to_the_profile_and_reported() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut browser, mut rig) = started(dir.path());
        ipc_install(&mut browser, &mut rig, developer_id().as_str());
        rig.profile.calls.clear();
        job(
            &mut browser,
            &mut rig,
            prepared(dir.path(), Package::new().build()),
        );
        let folder = dir.path().join(developer_id().as_str());
        assert_eq!(
            rig.profile.calls,
            vec![format!("add {} {}", developer_id(), folder.display())]
        );
        job(
            &mut browser,
            &mut rig,
            JobResult::Added {
                id: developer_id(),
                result: Ok(()),
            },
        );
        assert_eq!(rig.shell.status, "Test Extension 1.2.3 installed");
        assert!(folder.join("manifest.json").exists());
    }

    #[test]
    fn ext_10_failures_before_the_engine_are_shown_and_end_the_install() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut browser, mut rig) = started(dir.path());
        ipc_install(&mut browser, &mut rig, developer_id().as_str());
        let failed = JobResult::Prepared {
            id: developer_id(),
            result: Err("Download failed: HTTP 404".into()),
        };
        job(&mut browser, &mut rig, failed);
        assert_eq!(rig.shell.status, "Download failed: HTTP 404");
        assert!(!browser.extensions().is_installing(developer_id().as_str()));
    }

    #[test]
    fn ext_14_a_refused_extension_is_deleted_and_the_error_shown() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut browser, mut rig) = started(dir.path());
        ipc_install(&mut browser, &mut rig, developer_id().as_str());
        job(
            &mut browser,
            &mut rig,
            prepared(dir.path(), Package::new().build()),
        );
        let refused = JobResult::Added {
            id: developer_id(),
            result: Err("0x80070057".into()),
        };
        job(&mut browser, &mut rig, refused);
        assert_eq!(
            rig.shell.status,
            "The engine refused this extension: 0x80070057"
        );
        assert_eq!(std::fs::read_dir(dir.path()).expect("dir").count(), 0);
    }

    #[test]
    fn ext_12_reinstalling_replaces_files_and_keeps_a_disabled_extension_disabled() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut browser, mut rig) = started(dir.path());
        let id = developer_id();
        job(&mut browser, &mut rig, listed(id.as_str(), false));
        ipc_install(&mut browser, &mut rig, id.as_str());
        job(
            &mut browser,
            &mut rig,
            prepared(dir.path(), Package::new().file("v2.txt", b"2").build()),
        );
        rig.profile.calls.clear();
        job(
            &mut browser,
            &mut rig,
            JobResult::Added {
                id: id.clone(),
                result: Ok(()),
            },
        );
        assert!(
            rig.profile.calls.contains(&format!("enable {id} false")),
            "{:?}",
            rig.profile.calls
        );
        let folder = dir.path().join(id.as_str());
        assert!(folder.join("v2.txt").exists());
        assert_eq!(
            std::fs::read_dir(dir.path()).expect("dir").count(),
            1,
            "old version removed"
        );
    }

    #[test]
    fn ext_12_an_enabled_extension_stays_enabled_and_a_refused_update_restores_the_old_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut browser, mut rig) = started(dir.path());
        let id = developer_id();
        // Version 1 installed.
        ipc_install(&mut browser, &mut rig, id.as_str());
        job(
            &mut browser,
            &mut rig,
            prepared(dir.path(), Package::new().file("v1.txt", b"1").build()),
        );
        job(
            &mut browser,
            &mut rig,
            JobResult::Added {
                id: id.clone(),
                result: Ok(()),
            },
        );
        job(&mut browser, &mut rig, listed(id.as_str(), true));
        // Version 2 refused by the engine: version 1 comes back.
        ipc_install(&mut browser, &mut rig, id.as_str());
        job(
            &mut browser,
            &mut rig,
            prepared(dir.path(), Package::new().file("v2.txt", b"2").build()),
        );
        rig.profile.calls.clear();
        job(
            &mut browser,
            &mut rig,
            JobResult::Added {
                id: id.clone(),
                result: Err("E_FAIL".into()),
            },
        );
        let folder = dir.path().join(id.as_str());
        assert!(folder.join("v1.txt").exists());
        assert!(!folder.join("v2.txt").exists());
        assert!(!rig.profile.calls.iter().any(|c| c.starts_with("enable")));
    }

    #[test]
    fn data_03_folders_the_profile_lacks_are_added_on_the_first_listing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let id = developer_id();
        std::fs::create_dir_all(dir.path().join(id.as_str())).expect("folder");
        std::fs::create_dir_all(dir.path().join("not-an-id")).expect("other");
        let (mut browser, mut rig) = started(dir.path());
        assert_eq!(rig.profile.calls, vec!["list"]);
        job(&mut browser, &mut rig, JobResult::Listed(Vec::new()));
        let folder = dir.path().join(id.as_str());
        assert_eq!(
            rig.profile.calls,
            vec!["list".to_owned(), format!("add {id} {}", folder.display())]
        );
        job(&mut browser, &mut rig, JobResult::Listed(Vec::new()));
        assert_eq!(rig.profile.calls.len(), 2, "only the first listing re-adds");
    }

    fn act(browser: &mut Browser, rig: &mut Rig, action: Action) {
        browser.handle(AppEvent::Action(action), &mut rig.ports());
    }
}
