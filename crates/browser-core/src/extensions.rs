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

/// An installed extension as the browser shows it (EXTM-01, EXTP-01).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub id: String,
    pub name: String,
    pub version: String,
    pub enabled: bool,
    /// The popup page, relative to the extension folder (EXTP-02).
    pub popup: Option<String>,
    /// The options page, relative to the extension folder (EXTP-04).
    pub options_page: Option<String>,
}

impl Listed {
    /// What choosing it in the Extensions menu opens: its popup, else its options page
    /// (EXTP-02, EXTP-04).
    pub fn opens(&self) -> Option<Opens> {
        let page = |p: &str| {
            format!(
                "chrome-extension://{}/{}",
                self.id,
                p.trim_start_matches('/')
            )
        };
        match (&self.popup, &self.options_page) {
            (Some(popup), _) => Some(Opens::Popup(page(popup))),
            (None, Some(options)) => Some(Opens::Tab(page(options))),
            (None, None) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Opens {
    Popup(String),
    Tab(String),
}

/// The extensions page message when nothing is installed (EXTM-02).
pub const NONE_INSTALLED: &str = "No extensions installed yet. Choose \"Install from Chrome Web Store…\" in the Extensions menu, or open a store page and choose \"Add to Rusty Browser\".";

/// An install between its start and the engine's answer.
#[derive(Debug, Clone)]
struct Pending {
    /// Whether the extension was enabled before this install replaced it (EXT-12).
    was_enabled: Option<bool>,
    unpacked: Option<Unpacked>,
    /// The engine refused an update and the previous version is being added back (EXT-12).
    restoring: bool,
}

/// What the controller should do after an install step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    /// Add the unpacked folder to the profile.
    Add(ExtensionId, PathBuf),
    /// Tell the user; the install is over.
    Done(String),
    /// The engine refused an update: add the restored previous version back, and tell the user
    /// (EXT-12, EXT-14).
    Restore {
        id: ExtensionId,
        dir: PathBuf,
        message: String,
    },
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
                restoring: false,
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
        if pending.restoring {
            // The previous version is back in the engine; it keeps its enabled state.
            return match result {
                Ok(()) => Next::Installed {
                    message: String::new(),
                    disable: (pending.was_enabled == Some(false)).then(|| id.to_string()),
                },
                Err(e) => {
                    tracing::error!("adding back the previous version of {id} failed: {e}");
                    Next::Done(String::new())
                }
            };
        }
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
                let message = crate::install::refused_message(&error);
                let had_previous = unpacked.previous.is_some();
                if let Err(e) = crx::unpack::restore(&unpacked) {
                    tracing::error!("restoring {} failed: {e}", unpacked.dir.display());
                    return Next::Done(message);
                }
                if !had_previous {
                    return Next::Done(message);
                }
                // The old version was removed from the engine to load the new one: add it back.
                self.installing.insert(
                    id.clone(),
                    Pending {
                        was_enabled: pending.was_enabled,
                        unpacked: None,
                        restoring: true,
                    },
                );
                Next::Restore {
                    id: id.clone(),
                    dir: unpacked.dir.clone(),
                    message,
                }
            }
        }
    }

    /// The profile's extensions. The first listing after startup also returns the folders the
    /// profile lacks, so an install interrupted before the engine took it is completed.
    /// Whether the profile was listed since startup.
    pub fn listed_once(&self) -> bool {
        self.listed_once
    }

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

    /// The extensions installed through the browser: profile entries that have a folder,
    /// sorted by name. Component extensions the user never installed have no folder (EXTM-01).
    pub fn installed(&self) -> Vec<Listed> {
        let mut listed: Vec<Listed> = self
            .profile
            .iter()
            .filter_map(|entry| {
                // The ad blocker's own extension is never listed (FLT-21).
                if entry.id == crate::companion::id().as_str() {
                    return None;
                }
                let dir = self.dir.join(&entry.id);
                if !dir.is_dir() || ExtensionId::parse(&entry.id).is_err() {
                    return None;
                }
                let info = crx::manifest::read(&dir).ok();
                Some(Listed {
                    id: entry.id.clone(),
                    name: info
                        .as_ref()
                        .map_or_else(|| entry.name.clone(), |i| i.name.clone()),
                    version: info.as_ref().map(|i| i.version.clone()).unwrap_or_default(),
                    enabled: entry.enabled,
                    popup: info.as_ref().and_then(|i| i.popup.clone()),
                    options_page: info.and_then(|i| i.options_page),
                })
            })
            .collect();
        listed.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then(a.id.cmp(&b.id))
        });
        listed
    }

    /// Delete a removed extension's folder (EXTM-04).
    pub fn delete_folder(&self, id: &str) -> Result<(), String> {
        if ExtensionId::parse(id).is_err() {
            return Ok(());
        }
        let dir = self.dir.join(id);
        if dir.exists() {
            std::fs::remove_dir_all(&dir)
                .map_err(|e| format!("Could not delete {}: {e}", dir.display()))?;
        }
        Ok(())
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
            fn fetch(
                &self,
                _: &str,
                _: Option<&str>,
                _: u64,
            ) -> Result<crate::install::Fetched, crate::install::NetError> {
                Ok(crate::install::Fetched::Body {
                    bytes: self.0.clone(),
                    etag: None,
                })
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
        assert_eq!(texts(&rig), vec![MENU_INSTALL, MENU_MANAGE]);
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
        assert_eq!(texts(&rig), vec![MENU_INSTALL, MENU_MANAGE, MENU_ADD_THIS]);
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
        // Version 1 goes back into the engine, which had removed it to load version 2.
        assert!(
            rig.profile
                .calls
                .contains(&format!("add {id} {}", folder.display())),
            "{:?}",
            rig.profile.calls
        );
        assert_eq!(
            rig.shell.status,
            "The engine refused this extension: E_FAIL"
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
        assert!(!rig.profile.calls.iter().any(|c| c.starts_with("enable")));
        assert_eq!(
            rig.shell.status, "The engine refused this extension: E_FAIL",
            "the refusal stays shown"
        );
        assert!(
            !browser.extensions_installing(id.as_str()),
            "the install is over"
        );
    }

    #[test]
    fn ext_12_ext_14_a_refused_update_of_a_disabled_extension_brings_it_back_disabled() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut browser, mut rig) = started(dir.path());
        let id = developer_id();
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
        job(&mut browser, &mut rig, listed(id.as_str(), false));
        ipc_install(&mut browser, &mut rig, id.as_str());
        job(
            &mut browser,
            &mut rig,
            prepared(dir.path(), Package::new().file("v2.txt", b"2").build()),
        );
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

    fn texts(rig: &Rig) -> Vec<String> {
        rig.shell.menu.iter().map(|i| i.text.clone()).collect()
    }

    /// Put an extension folder with this manifest in place, as an install leaves it.
    fn installed_folder(dir: &Path, id: &ExtensionId, manifest: &str) {
        let folder = dir.join(id.as_str());
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(folder.join("manifest.json"), manifest).expect("manifest");
    }

    fn id(n: u8) -> ExtensionId {
        ExtensionId::from_raw(&[n; 16])
    }

    fn entry(id: &ExtensionId, enabled: bool) -> ProfileExtension {
        ProfileExtension {
            id: id.to_string(),
            name: "profile name".into(),
            enabled,
        }
    }

    /// Three installed extensions plus a Microsoft component the user never installed.
    fn three(dir: &Path) -> (ExtensionId, ExtensionId, ExtensionId, JobResult) {
        let (zeta, alpha, beta) = (id(1), id(2), id(3));
        installed_folder(
            dir,
            &zeta,
            r#"{"name":"zeta","version":"3","action":{"default_popup":"p.html"}}"#,
        );
        installed_folder(
            dir,
            &alpha,
            r#"{"name":"Alpha","version":"1","options_ui":{"page":"opt.html"}}"#,
        );
        installed_folder(dir, &beta, r#"{"name":"Beta","version":"2"}"#);
        let component = ProfileExtension {
            id: id(9).to_string(),
            name: "Microsoft Clipboard".into(),
            enabled: true,
        };
        let list = vec![
            entry(&zeta, true),
            component,
            entry(&alpha, true),
            entry(&beta, true),
        ];
        (zeta, alpha, beta, JobResult::Listed(list))
    }

    #[test]
    fn flt_21_the_ad_blockers_own_extension_is_never_listed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut browser, mut rig) = started(dir.path());
        let (_, _, _, JobResult::Listed(mut list)) = three(dir.path()) else {
            unreachable!()
        };
        let companion = crate::companion::id();
        // Even with a folder of the same name, it is not one of the user's extensions.
        installed_folder(
            dir.path(),
            &companion,
            r#"{"name":"Rusty ad blocker","version":"1.0.1"}"#,
        );
        list.push(entry(&companion, true));
        job(&mut browser, &mut rig, JobResult::Listed(list));
        let view = page_view(&mut browser, &mut rig);
        send(
            &mut browser,
            &mut rig,
            view,
            serde_json::json!({ "cmd": "listExtensions" }),
        );
        let reply = last_reply(&rig, view);
        let rows = reply["rows"].as_array().expect("rows");
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|r| r["id"] != companion.as_str()));
        // The toolbar menu lists the same three.
        browser.handle(
            AppEvent::Action(Action::OpenExtensionsMenu),
            &mut rig.ports(),
        );
        let menu: Vec<&str> = rig.shell.menu.iter().map(|i| i.text.as_str()).collect();
        assert!(menu.iter().any(|t| t.contains("Alpha")), "{menu:?}");
        assert!(
            menu.iter().all(|t| !t.contains("Rusty ad blocker")),
            "{menu:?}"
        );
    }

    fn page_view(browser: &mut Browser, rig: &mut Rig) -> crate::ViewId {
        browser.handle(
            AppEvent::Action(Action::OpenPage(Page::Extensions)),
            &mut rig.ports(),
        );
        *rig.engine.views.keys().last().expect("page view")
    }

    fn send(browser: &mut Browser, rig: &mut Rig, view: crate::ViewId, body: serde_json::Value) {
        let source = Page::Extensions.serve_url();
        browser.handle(
            AppEvent::Ipc {
                view,
                source,
                body: body.to_string(),
            },
            &mut rig.ports(),
        );
    }

    fn last_reply(rig: &Rig, view: crate::ViewId) -> serde_json::Value {
        let script = rig.engine.view(view).evals.last().expect("a reply");
        let start = script.find("receive(").expect("call") + "receive(".len();
        let end = script.rfind("); }").expect("end");
        let literal: String = serde_json::from_str(&script[start..end]).expect("string literal");
        serde_json::from_str(&literal).expect("json")
    }

    #[test]
    fn extm_01_lists_installed_extensions_by_name_without_component_extensions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut browser, mut rig) = started(dir.path());
        let (zeta, alpha, beta, listed) = three(dir.path());
        job(&mut browser, &mut rig, listed);
        let view = page_view(&mut browser, &mut rig);
        send(
            &mut browser,
            &mut rig,
            view,
            serde_json::json!({ "cmd": "listExtensions" }),
        );
        let reply = last_reply(&rig, view);
        assert_eq!(reply["kind"], "extensions");
        let rows = reply["rows"].as_array().expect("rows");
        let shown: Vec<_> = rows
            .iter()
            .map(|r| (r["name"].as_str(), r["id"].as_str(), r["version"].as_str()))
            .collect();
        assert_eq!(
            shown,
            vec![
                (Some("Alpha"), Some(alpha.as_str()), Some("1")),
                (Some("Beta"), Some(beta.as_str()), Some("2")),
                (Some("zeta"), Some(zeta.as_str()), Some("3")),
            ]
        );
        assert!(rows.iter().all(|r| r["enabled"] == true));
        assert!(reply["message"].is_null());
    }

    #[test]
    fn extm_02_an_empty_list_says_how_to_install() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut browser, mut rig) = started(dir.path());
        job(
            &mut browser,
            &mut rig,
            JobResult::Listed(vec![ProfileExtension {
                id: id(9).to_string(),
                name: "Microsoft".into(),
                enabled: true,
            }]),
        );
        let view = page_view(&mut browser, &mut rig);
        send(
            &mut browser,
            &mut rig,
            view,
            serde_json::json!({ "cmd": "listExtensions" }),
        );
        let reply = last_reply(&rig, view);
        assert_eq!(reply["rows"].as_array().map(Vec::len), Some(0));
        let message = reply["message"].as_str().expect("message");
        assert!(
            message.starts_with("No extensions installed yet"),
            "{message}"
        );
        assert!(
            message.contains("Install from Chrome Web Store"),
            "{message}"
        );
    }

    #[test]
    fn extm_03_switching_off_and_on_goes_to_the_profile_and_refreshes_the_page() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut browser, mut rig) = started(dir.path());
        let (zeta, _, _, listed) = three(dir.path());
        job(&mut browser, &mut rig, listed);
        let view = page_view(&mut browser, &mut rig);
        rig.profile.calls.clear();
        send(
            &mut browser,
            &mut rig,
            view,
            serde_json::json!({ "cmd": "setExtensionEnabled", "id": zeta.as_str(), "enabled": false }),
        );
        assert_eq!(rig.profile.calls, vec![format!("enable {zeta} false")]);
        // The profile reports the new state; the open page shows it.
        let (_, alpha, beta) = (id(1), id(2), id(3));
        job(
            &mut browser,
            &mut rig,
            JobResult::Listed(vec![
                entry(&zeta, false),
                entry(&alpha, true),
                entry(&beta, true),
            ]),
        );
        let reply = last_reply(&rig, view);
        let zeta_row = reply["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .find(|r| r["id"] == zeta.as_str())
            .cloned()
            .expect("row");
        assert_eq!(zeta_row["enabled"], false);
        send(
            &mut browser,
            &mut rig,
            view,
            serde_json::json!({ "cmd": "setExtensionEnabled", "id": zeta.as_str(), "enabled": true }),
        );
        assert_eq!(
            rig.profile.calls.last(),
            Some(&format!("enable {zeta} true"))
        );
    }

    #[test]
    fn extm_04_removing_asks_first_and_cancelling_changes_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut browser, mut rig) = started(dir.path());
        let (_, alpha, _, listed) = three(dir.path());
        job(&mut browser, &mut rig, listed);
        let view = page_view(&mut browser, &mut rig);
        rig.profile.calls.clear();
        rig.shell.confirm_answer = false;
        send(
            &mut browser,
            &mut rig,
            view,
            serde_json::json!({ "cmd": "removeExtension", "id": alpha.as_str() }),
        );
        assert_eq!(rig.shell.confirms, vec!["Remove Alpha?"]);
        assert!(rig.profile.calls.is_empty());
        assert!(dir.path().join(alpha.as_str()).exists());
    }

    #[test]
    fn extm_04_a_confirmed_removal_leaves_the_profile_and_deletes_the_folder() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut browser, mut rig) = started(dir.path());
        let (zeta, alpha, beta, listed) = three(dir.path());
        job(&mut browser, &mut rig, listed);
        let view = page_view(&mut browser, &mut rig);
        rig.profile.calls.clear();
        rig.shell.confirm_answer = true;
        send(
            &mut browser,
            &mut rig,
            view,
            serde_json::json!({ "cmd": "removeExtension", "id": alpha.as_str() }),
        );
        assert_eq!(rig.profile.calls, vec![format!("remove {alpha}")]);
        job(
            &mut browser,
            &mut rig,
            JobResult::Removed {
                id: alpha.to_string(),
                result: Ok(()),
            },
        );
        assert!(!dir.path().join(alpha.as_str()).exists());
        assert_eq!(rig.profile.calls.last().map(String::as_str), Some("list"));
        job(
            &mut browser,
            &mut rig,
            JobResult::Listed(vec![entry(&zeta, true), entry(&beta, true)]),
        );
        let names: Vec<_> = last_reply(&rig, view)["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|r| r["name"].clone())
            .collect();
        assert_eq!(names, vec!["Beta", "zeta"]);
    }

    #[test]
    fn extm_04_an_extension_being_installed_cannot_be_removed_or_switched() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut browser, mut rig) = started(dir.path());
        let (_, alpha, _, listed) = three(dir.path());
        job(&mut browser, &mut rig, listed);
        let view = page_view(&mut browser, &mut rig);
        send(
            &mut browser,
            &mut rig,
            view,
            serde_json::json!({ "cmd": "installExtension", "input": alpha.as_str() }),
        );
        rig.profile.calls.clear();
        rig.shell.confirm_answer = true;
        send(
            &mut browser,
            &mut rig,
            view,
            serde_json::json!({ "cmd": "removeExtension", "id": alpha.as_str() }),
        );
        send(
            &mut browser,
            &mut rig,
            view,
            serde_json::json!({ "cmd": "setExtensionEnabled", "id": alpha.as_str(), "enabled": false }),
        );
        assert!(rig.profile.calls.is_empty());
        assert_eq!(rig.shell.status, "Already installing");
    }

    #[test]
    fn extp_01_the_menu_lists_enabled_extensions_before_the_fixed_entries() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut browser, mut rig) = started(dir.path());
        let (zeta, alpha, beta, _) = three(dir.path());
        job(
            &mut browser,
            &mut rig,
            JobResult::Listed(vec![
                entry(&zeta, true),
                entry(&alpha, false),
                entry(&beta, true),
            ]),
        );
        act(&mut browser, &mut rig, Action::OpenExtensionsMenu);
        assert_eq!(texts(&rig), vec!["Beta", "zeta", MENU_INSTALL, MENU_MANAGE]);
    }

    #[test]
    fn extp_02_choosing_an_extension_with_a_popup_opens_it_and_sizes_it_to_its_content() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut browser, mut rig) = started(dir.path());
        let (zeta, _, _, listed) = three(dir.path());
        job(&mut browser, &mut rig, listed);
        rig.shell.menu_pick = Some("zeta".into());
        act(&mut browser, &mut rig, Action::OpenExtensionsMenu);
        let (popup, view) = rig
            .engine
            .views
            .iter()
            .find(|(_, v)| v.kind == crate::ViewKind::Popup)
            .map(|(k, v)| (*k, v.clone()))
            .expect("popup");
        assert_eq!(view.current(), format!("chrome-extension://{zeta}/p.html"));
        for (w, h, want) in [
            (320.4, 240.0, (321, 240)),
            (10.0, 5.0, (25, 25)),
            (5000.0, 9000.0, (800, 600)),
            (-50.0, 100.0, (25, 100)),
        ] {
            let body = serde_json::json!({ "popupSize": { "w": w, "h": h } }).to_string();
            let source = format!("chrome-extension://{zeta}/p.html");
            browser.handle(
                AppEvent::Ipc {
                    view: popup,
                    source,
                    body,
                },
                &mut rig.ports(),
            );
            assert_eq!(rig.engine.view(popup).popup_size, Some(want), "{w}x{h}");
        }
    }

    #[test]
    fn extp_02_a_popup_cannot_send_browser_commands() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut browser, mut rig) = started(dir.path());
        let (_, alpha, _, listed) = three(dir.path());
        job(&mut browser, &mut rig, listed);
        rig.shell.menu_pick = Some("zeta".into());
        act(&mut browser, &mut rig, Action::OpenExtensionsMenu);
        let popup = *rig
            .engine
            .views
            .iter()
            .find(|(_, v)| v.kind == crate::ViewKind::Popup)
            .expect("popup")
            .0;
        rig.profile.calls.clear();
        rig.shell.confirm_answer = true;
        let body =
            serde_json::json!({ "cmd": "removeExtension", "id": alpha.as_str() }).to_string();
        // Even a popup claiming the internal origin is held to the size message.
        browser.handle(
            AppEvent::Ipc {
                view: popup,
                source: Page::Extensions.serve_url(),
                body,
            },
            &mut rig.ports(),
        );
        assert!(rig.profile.calls.is_empty());
        assert!(rig.shell.confirms.is_empty());
    }

    #[test]
    fn extp_03_losing_focus_or_esc_closes_the_popup_and_frees_its_view() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut browser, mut rig) = started(dir.path());
        let (_, _, _, listed) = three(dir.path());
        job(&mut browser, &mut rig, listed);
        for _ in 0..2 {
            rig.shell.menu_pick = Some("zeta".into());
            act(&mut browser, &mut rig, Action::OpenExtensionsMenu);
        }
        let popups: Vec<_> = rig
            .engine
            .views
            .iter()
            .filter(|(_, v)| v.kind == crate::ViewKind::Popup)
            .map(|(k, _)| *k)
            .collect();
        assert_eq!(popups.len(), 1, "opening a popup closes the previous one");
        browser.handle(
            AppEvent::Engine(popups[0], EngineEvent::PopupClosed),
            &mut rig.ports(),
        );
        assert!(
            !rig.engine
                .views
                .values()
                .any(|v| v.kind == crate::ViewKind::Popup)
        );
        assert_eq!(rig.engine.views.len(), 1, "the tab is untouched");
    }

    #[test]
    fn extp_04_no_popup_opens_the_options_page_in_a_tab_and_neither_disables_the_item() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut browser, mut rig) = started(dir.path());
        let (_, alpha, _, listed) = three(dir.path());
        job(&mut browser, &mut rig, listed);
        act(&mut browser, &mut rig, Action::OpenExtensionsMenu);
        let enabled: Vec<_> = rig
            .shell
            .menu
            .iter()
            .map(|i| (i.text.as_str(), i.enabled))
            .collect();
        assert_eq!(
            &enabled[..3],
            &[("Alpha", true), ("Beta", false), ("zeta", true)]
        );
        rig.shell.menu_pick = Some("Alpha".into());
        act(&mut browser, &mut rig, Action::OpenExtensionsMenu);
        assert_eq!(rig.shell.tabs.len(), 2);
        let tab = rig.engine.visible().expect("new tab shown");
        assert_eq!(
            rig.engine.view(tab).current(),
            format!("chrome-extension://{alpha}/opt.html")
        );
        assert_eq!(rig.engine.view(tab).kind, crate::ViewKind::Tab);
        rig.shell.menu_pick = Some("Beta".into());
        let before = rig.engine.views.len();
        act(&mut browser, &mut rig, Action::OpenExtensionsMenu);
        assert_eq!(
            rig.engine.views.len(),
            before,
            "a disabled item does nothing"
        );
    }
}
