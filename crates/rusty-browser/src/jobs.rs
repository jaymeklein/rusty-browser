//! Work that runs off the UI thread (EXT-13): install downloads.

use std::path::PathBuf;
use std::sync::Arc;

use browser_core::adblock;
use browser_core::install::{self, Downloader};
use browser_core::{AppEvent, JobResult, Jobs};
use crx::ExtensionId;

use crate::events::EventSink;
use crate::helper;

/// This executable, which runs the ad-block helper when started with `helper::ARG`.
fn helper_exe() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| format!("could not find the browser executable: {e}"))
}

/// Starts one worker thread per install; results come back through the queue.
pub struct WorkerJobs {
    sink: EventSink,
    downloader: Arc<dyn Downloader + Send + Sync>,
    extensions_dir: PathBuf,
    adblock_dir: PathBuf,
    prodversion: String,
    /// Ad clicks (NOISE-05); `None` until the app gives it the engine's cookie store.
    clicker: Option<crate::clicker::Clicker>,
}

impl std::fmt::Debug for WorkerJobs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkerJobs")
            .field("extensions_dir", &self.extensions_dir)
            .finish_non_exhaustive()
    }
}

impl WorkerJobs {
    pub fn new(
        sink: EventSink,
        downloader: Arc<dyn Downloader + Send + Sync>,
        extensions_dir: PathBuf,
        adblock_dir: PathBuf,
        prodversion: String,
    ) -> Self {
        Self {
            sink,
            downloader,
            extensions_dir,
            adblock_dir,
            prodversion,
            clicker: None,
        }
    }

    /// Clicks use the browser's cookies from `cookies` (NOISE-05).
    pub fn with_clicker(mut self, cookies: crate::clicker::SharedCookies) -> Self {
        self.clicker = Some(crate::clicker::Clicker::new(cookies, self.sink.clone()));
        self
    }

    /// A click's hop came back from its thread.
    pub fn click_step(&mut self, step: crate::clicker::ClickStep) {
        if let Some(clicker) = self.clicker.as_mut() {
            clicker.step(step);
        }
    }
}

impl Jobs for WorkerJobs {
    fn install(&mut self, id: &ExtensionId) {
        let sink = self.sink.clone();
        let downloader = Arc::clone(&self.downloader);
        let dir = self.extensions_dir.clone();
        let prodversion = self.prodversion.clone();
        let id = id.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("install-{id}"))
            .spawn(move || {
                let result =
                    install::prepare(&id, &prodversion, downloader.as_ref(), &dir).map(Box::new);
                sink.core(AppEvent::Job(JobResult::Prepared { id, result }));
            });
        if let Err(e) = spawned {
            tracing::error!("could not start the install thread: {e}");
        }
    }

    fn install_pinned(&mut self, pin: browser_core::adnauseam::Pin) {
        let sink = self.sink.clone();
        let downloader = Arc::clone(&self.downloader);
        let dir = self.extensions_dir.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("install-{}", pin.id))
            .spawn(move || {
                let result = pin.prepare(downloader.as_ref(), &dir).map(Box::new);
                let id = pin.extension_id();
                sink.core(AppEvent::Job(JobResult::Prepared { id, result }));
            });
        if let Err(e) = spawned {
            tracing::error!("could not start the install thread: {e}");
        }
    }

    fn filter_lists(
        &mut self,
        lists: Vec<browser_core::filters::FilterList>,
        fetch: adblock::Fetch,
        rebuild: bool,
        paused: std::collections::BTreeSet<String>,
    ) {
        let sink = self.sink.clone();
        let dir = self.adblock_dir.clone();
        let spawned = std::thread::Builder::new()
            .name("filter-lists".into())
            .spawn(move || {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
                // The build runs in a helper process, so its heap never stays in the shell.
                let request = helper::Request::Refresh {
                    dir,
                    now_ms: now,
                    lists,
                    fetch,
                    rebuild,
                    paused,
                };
                let result = helper_exe().and_then(|exe| helper::refresh(&exe, &request));
                sink.core(AppEvent::Job(JobResult::FilterEngine(result)));
            });
        if let Err(e) = spawned {
            tracing::error!("could not start the filter-list thread: {e}");
        }
    }

    fn companion(
        &mut self,
        lists: Vec<browser_core::filters::FilterList>,
        paused: std::collections::BTreeSet<String>,
    ) {
        let sink = self.sink.clone();
        let dir = self.adblock_dir.clone();
        let spawned = std::thread::Builder::new()
            .name("companion".into())
            .spawn(move || {
                let request = helper::Request::Companion { dir, lists, paused };
                let result = helper_exe().and_then(|exe| helper::companion(&exe, &request));
                sink.core(AppEvent::Job(JobResult::Companion(result)));
            });
        if let Err(e) = spawned {
            tracing::error!("could not start the companion thread: {e}");
        }
    }

    fn click(&mut self, id: u64, url: String) {
        match self.clicker.as_mut() {
            Some(clicker) => clicker.click(id, url),
            None => self.sink.core(browser_core::AppEvent::Job(
                browser_core::JobResult::Clicked {
                    id,
                    result: Err(browser_core::noise::ClickError::Failed("no clicker".into())),
                },
            )),
        }
    }

    fn stop_clicks(&mut self) {
        if let Some(clicker) = self.clicker.as_mut() {
            clicker.stop();
        }
    }

    fn check_public(&mut self, url: String) {
        let sink = self.sink.clone();
        std::thread::spawn(move || {
            let ok = crate::clicker::resolves_public(&url);
            sink.core(browser_core::AppEvent::Job(
                browser_core::JobResult::Public { url, ok },
            ));
        });
    }
}
