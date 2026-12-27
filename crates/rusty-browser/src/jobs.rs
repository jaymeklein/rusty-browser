//! Work that runs off the UI thread (EXT-13): install downloads.

use std::path::PathBuf;
use std::sync::Arc;

use browser_core::install::{self, Downloader};
use browser_core::{AppEvent, JobResult, Jobs};
use crx::ExtensionId;

use crate::events::EventSink;

/// Starts one worker thread per install; results come back through the queue.
pub struct WorkerJobs {
    sink: EventSink,
    downloader: Arc<dyn Downloader + Send + Sync>,
    extensions_dir: PathBuf,
    prodversion: String,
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
        prodversion: String,
    ) -> Self {
        Self {
            sink,
            downloader,
            extensions_dir,
            prodversion,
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
}
