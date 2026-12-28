//! The ad-block helper process. Building a filter engine and the companion parses millions of
//! rules into short-lived allocations, and the heap they leave behind is not given back to the
//! system: a shell that built its own engine held about 47 MB against a 30 MB budget, where one
//! that loads the saved engine holds about 25 MB. So the browser runs each build in a copy of
//! itself started with [`ARG`], which writes the engine, resources and companion to disk as the
//! in-process job did, reports the rest on stdout and exits, taking its heap with it.

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use browser_core::adblock::{self, Fetch, ListStatus, Report};
use browser_core::filters::FilterList;
use serde::{Deserialize, Serialize};

/// The first argument that makes the executable run one job as the helper.
pub const ARG: &str = "--adblock-helper";

/// One job for the helper.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Request {
    /// `adblock::refresh_all`.
    Refresh {
        dir: PathBuf,
        now_ms: i64,
        lists: Vec<FilterList>,
        fetch: Fetch,
        rebuild: bool,
        paused: BTreeSet<String>,
    },
    /// `adblock::generate_companion`.
    Companion {
        dir: PathBuf,
        lists: Vec<FilterList>,
        paused: BTreeSet<String>,
    },
}

/// A refresh's report without the bytes it saved to disk.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Refreshed {
    engine: bool,
    rows: Vec<ListStatus>,
    engine_bytes: u64,
    fetched_at: i64,
    resources: bool,
    companion: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
enum Response {
    Refresh(Result<Refreshed, String>),
    Companion(Result<PathBuf, String>),
}

/// Run as the helper when the first argument is [`ARG`]; the exit code to leave with, if so.
pub fn main_if_helper() -> Option<i32> {
    if std::env::args().nth(1).as_deref() != Some(ARG) {
        return None;
    }
    let mut input = String::new();
    if std::io::stdin().read_to_string(&mut input).is_err() {
        return Some(2);
    }
    let Ok(request) = serde_json::from_str::<Request>(&input) else {
        return Some(2);
    };
    let response = serve(request, &crate::net::UreqDownloader::default());
    let Ok(json) = serde_json::to_vec(&response) else {
        return Some(2);
    };
    let mut out = std::io::stdout().lock();
    Some(if out.write_all(&json).and_then(|()| out.flush()).is_ok() {
        0
    } else {
        2
    })
}

fn serve(request: Request, downloader: &dyn browser_core::install::Downloader) -> Response {
    match request {
        Request::Refresh {
            dir,
            now_ms,
            lists,
            fetch,
            rebuild,
            paused,
        } => Response::Refresh(
            adblock::refresh_all(&dir, downloader, now_ms, &lists, fetch, rebuild, &paused).map(
                |r| Refreshed {
                    engine: r.engine.is_some(),
                    rows: r.rows,
                    engine_bytes: r.engine_bytes,
                    fetched_at: r.fetched_at,
                    resources: r.resources.is_some(),
                    companion: r.companion,
                },
            ),
        ),
        Request::Companion { dir, lists, paused } => {
            Response::Companion(adblock::generate_companion(&dir, &lists, None, &paused))
        }
    }
}

/// Run `request` in a helper started from `exe`, and wait for its answer.
fn call(exe: &Path, request: &Request) -> Result<Response, String> {
    use std::process::{Command, Stdio};
    let mut command = Command::new(exe);
    command
        .arg(ARG)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: the helper never shows a console.
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("could not start the ad-block helper: {e}"))?;
    let json = serde_json::to_vec(request).map_err(|e| e.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(&json).map_err(|e| e.to_string())?;
    }
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(format!("the ad-block helper failed ({})", output.status));
    }
    serde_json::from_slice(&output.stdout).map_err(|e| format!("the ad-block helper's answer: {e}"))
}

/// `adblock::refresh_all` in a helper: the same report, its engine and resources read back
/// from the files the helper saved.
pub fn refresh(exe: &Path, request: &Request) -> Result<Report, String> {
    let Request::Refresh { dir, .. } = request else {
        return Err("not a refresh".into());
    };
    let Response::Refresh(result) = call(exe, request)? else {
        return Err("the ad-block helper answered another job".into());
    };
    let r = result?;
    let read = |name: &str| std::fs::read(dir.join(name)).map_err(|e| format!("{name}: {e}"));
    Ok(Report {
        engine: if r.engine {
            Some(read(adblock::ENGINE_FILE)?)
        } else {
            None
        },
        rows: r.rows,
        engine_bytes: r.engine_bytes,
        fetched_at: r.fetched_at,
        resources: if r.resources {
            Some(read(adblock::RESOURCES_FILE)?)
        } else {
            None
        },
        companion: r.companion,
    })
}

/// `adblock::generate_companion` in a helper.
pub fn companion(exe: &Path, request: &Request) -> Result<PathBuf, String> {
    match call(exe, request)? {
        Response::Companion(result) => result,
        Response::Refresh(_) => Err("the ad-block helper answered another job".into()),
    }
}
