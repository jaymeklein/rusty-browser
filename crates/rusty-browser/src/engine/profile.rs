//! The WebView2 profile's extensions (EXT-08, EXT-12, EXT-14). Every call completes on the UI
//! thread later and reports back as an [`AppEvent::Job`].

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use browser_core::extensions::ProfileExtension;
use browser_core::{AppEvent, JobResult, ProfileOps};
use crx::ExtensionId;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2BrowserExtension, ICoreWebView2BrowserExtensionList, ICoreWebView2Profile7,
};
use webview2_com::{
    BrowserExtensionEnableCompletedHandler, BrowserExtensionRemoveCompletedHandler,
    ProfileAddBrowserExtensionCompletedHandler, ProfileGetBrowserExtensionsCompletedHandler,
    take_pwstr,
};
use windows_core::{BOOL, HSTRING, PWSTR};

use crate::events::EventSink;

/// The profile, once the first web view has been created.
pub type SharedProfile = Rc<RefCell<Option<ICoreWebView2Profile7>>>;

/// Implements [`ProfileOps`] on the profile every view shares.
#[derive(Clone)]
pub struct Profile {
    profile: SharedProfile,
    sink: EventSink,
}

impl std::fmt::Debug for Profile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Profile").finish_non_exhaustive()
    }
}

/// One extension as the profile reports it.
struct Entry {
    info: ProfileExtension,
    handle: ICoreWebView2BrowserExtension,
}

impl Profile {
    pub fn new(profile: SharedProfile, sink: EventSink) -> Self {
        Self { profile, sink }
    }

    fn get(&self) -> Option<ICoreWebView2Profile7> {
        let profile = self.profile.borrow().clone();
        if profile.is_none() {
            tracing::error!("extension call before any web view exists");
        }
        profile
    }

    /// List the profile's extensions, then run `then` with them on the UI thread.
    fn with_list(&self, then: impl FnOnce(Vec<Entry>) + 'static) {
        let Some(profile) = self.get() else { return };
        let mut then = Some(then);
        let done =
            ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |result, list| {
                let entries = match result.map(|()| list) {
                    Ok(Some(list)) => entries(&list),
                    Ok(None) => Vec::new(),
                    Err(e) => {
                        tracing::error!("listing extensions failed: {e}");
                        Vec::new()
                    }
                };
                if let Some(then) = then.take() {
                    then(entries);
                }
                Ok(())
            }));
        // SAFETY: a plain asynchronous call on the live profile; the handler owns what it uses.
        if let Err(e) = unsafe { profile.GetBrowserExtensions(&done) } {
            tracing::error!("GetBrowserExtensions failed: {e}");
        }
    }

    fn send(&self, result: JobResult) {
        self.sink.core(AppEvent::Job(result));
    }
}

impl ProfileOps for Profile {
    /// Add the folder. An extension already in the profile from another folder (a companion
    /// generation) is removed first so the new files load. One whose folder is its own ID
    /// folder (`Extensions\<id>`, replaced in place) is added over without `Remove`, which
    /// keeps its settings and data (ADN-07); the controller restores its enabled state (EXT-12).
    fn add(&mut self, id: &ExtensionId, dir: &Path) {
        let this = self.clone();
        let id = id.clone();
        let dir = dir.to_path_buf();
        let in_place = dir.file_name().is_some_and(|n| n == id.as_str());
        self.with_list(move |list| {
            let existing = list
                .into_iter()
                .find(|e| e.info.id == id.as_str())
                .filter(|_| !in_place);
            let add = move || this.add_now(id, &dir);
            match existing {
                Some(existing) => {
                    let mut add = Some(add);
                    let done = BrowserExtensionRemoveCompletedHandler::create(Box::new(move |r| {
                        if let Err(e) = r {
                            tracing::warn!("removing the old version failed: {e}");
                        }
                        if let Some(add) = add.take() {
                            add();
                        }
                        Ok(())
                    }));
                    // SAFETY: a plain asynchronous call on a live extension object.
                    if let Err(e) = unsafe { existing.handle.Remove(&done) } {
                        tracing::warn!("Remove failed: {e}");
                    }
                }
                None => add(),
            }
        });
    }

    fn set_enabled(&mut self, id: &str, enabled: bool) {
        let this = self.clone();
        let id = id.to_owned();
        self.with_list(move |list| {
            let Some(entry) = list.into_iter().find(|e| e.info.id == id) else {
                return this.list_now();
            };
            let after = this.clone();
            let done = BrowserExtensionEnableCompletedHandler::create(Box::new(move |r| {
                if let Err(e) = r {
                    tracing::error!("Enable failed: {e}");
                }
                after.list_now();
                Ok(())
            }));
            // SAFETY: a plain asynchronous call on a live extension object.
            if let Err(e) = unsafe { entry.handle.Enable(enabled, &done) } {
                tracing::error!("Enable failed: {e}");
            }
        });
    }

    fn remove(&mut self, id: &str) {
        let this = self.clone();
        let id = id.to_owned();
        self.with_list(move |list| {
            let Some(entry) = list.into_iter().find(|e| e.info.id == id) else {
                return this.send(JobResult::Removed { id, result: Ok(()) });
            };
            let after = this.clone();
            let mut id = Some(id);
            let done = BrowserExtensionRemoveCompletedHandler::create(Box::new(move |r| {
                if let Some(id) = id.take() {
                    after.send(JobResult::Removed {
                        id,
                        result: r.map_err(|e| describe(&e)),
                    });
                }
                Ok(())
            }));
            // SAFETY: a plain asynchronous call on a live extension object.
            if let Err(e) = unsafe { entry.handle.Remove(&done) } {
                tracing::error!("Remove failed: {e}");
            }
        });
    }

    fn list(&mut self) {
        self.list_now();
    }
}

impl Profile {
    fn list_now(&self) {
        let this = self.clone();
        self.with_list(move |list| {
            this.send(JobResult::Listed(
                list.into_iter().map(|e| e.info).collect(),
            ));
        });
    }

    fn add_now(&self, id: ExtensionId, dir: &Path) {
        let Some(profile) = self.get() else {
            return self.send(JobResult::Added {
                id,
                result: Err("no profile".into()),
            });
        };
        let this = self.clone();
        let wanted = id.clone();
        let mut pending = Some(id);
        let done = ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |r, ext| {
            let Some(id) = pending.take() else {
                return Ok(());
            };
            let result = match (r, ext) {
                (Ok(()), Some(ext)) => match text(|p| unsafe { ext.Id(p) }) {
                    // The manifest key pins the store ID; anything else is refused (EXT-08).
                    Ok(got) if got == id.as_str() => Ok(()),
                    Ok(got) => {
                        let done =
                            BrowserExtensionRemoveCompletedHandler::create(Box::new(|_| Ok(())));
                        // SAFETY: a plain asynchronous call on the extension just added.
                        let _ = unsafe { ext.Remove(&done) };
                        Err(format!("loaded with ID {got}"))
                    }
                    Err(e) => Err(describe(&e)),
                },
                (Ok(()), None) => Err("no extension returned".into()),
                (Err(e), _) => Err(describe(&e)),
            };
            this.send(JobResult::Added { id, result });
            Ok(())
        }));
        // SAFETY: a plain asynchronous call on the live profile; the HSTRING outlives it.
        if let Err(e) = unsafe { profile.AddBrowserExtension(&HSTRING::from(dir), &done) } {
            self.send(JobResult::Added {
                id: wanted,
                result: Err(describe(&e)),
            });
        }
    }
}

fn entries(list: &ICoreWebView2BrowserExtensionList) -> Vec<Entry> {
    let mut count = 0u32;
    // SAFETY: valid out-pointer on a live list.
    if unsafe { list.Count(&mut count) }.is_err() {
        return Vec::new();
    }
    (0..count)
        .filter_map(|i| {
            // SAFETY: `i` is below the list's count.
            let handle = unsafe { list.GetValueAtIndex(i) }.ok()?;
            // SAFETY: valid out-pointers on a live extension object.
            let id = text(|p| unsafe { handle.Id(p) }).ok()?;
            let name = text(|p| unsafe { handle.Name(p) }).unwrap_or_default();
            let mut enabled = BOOL(0);
            // SAFETY: valid out-pointer on a live extension object.
            let _ = unsafe { handle.IsEnabled(&mut enabled) };
            Some(Entry {
                info: ProfileExtension {
                    id,
                    name,
                    enabled: enabled.as_bool(),
                },
                handle,
            })
        })
        .collect()
}

/// Read a string out-parameter, freeing it.
fn text(read: impl FnOnce(*mut PWSTR) -> windows_core::Result<()>) -> windows_core::Result<String> {
    let mut value = PWSTR::null();
    read(&mut value)?;
    Ok(take_pwstr(value))
}

/// An engine error as the user sees it (EXT-14).
fn describe(error: &windows_core::Error) -> String {
    let message = error.message();
    let message = message.trim();
    let code = format!("0x{:08X}", error.code().0);
    if message.is_empty() {
        code
    } else {
        format!("{message} ({code})")
    }
}
