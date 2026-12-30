//! The ad blocker: Brave's adblock-rust engine over the user's filter lists (ADB-01…ADB-10,
//! FLT-01…FLT-14).
//!
//! [`AdBlocker`] answers the engine's synchronous request checks and gives the hide stylesheet
//! for a page. [`refresh`] runs on a worker: it downloads the lists, builds the engine, and
//! returns it serialized, because the engine itself cannot cross threads.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::filters::{self, FilterList, Format};
use crate::install::{Downloader, Fetched, NetError};
use crate::store;

/// Largest filter list downloaded (ADB-06).
pub const MAX_LIST_BYTES: u64 = 16 * 1024 * 1024;

/// How old the lists may get before they are fetched again (ADB-04).
pub const REFRESH_AFTER_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// Shown when no engine could be built or loaded (ADB-06).
pub const UNAVAILABLE: &str = "Ad blocker: filter lists unavailable";

pub const STATE_FILE: &str = "lists.json";
pub const ENGINE_FILE: &str = "engine.dat";
/// The converted uBlock Origin resources (FLT-15).
pub const RESOURCES_FILE: &str = "resources.json";

/// The engine format written by this build; a cached engine from another version is rebuilt
/// from the stored lists (ADB-05). The last part counts changes to how rules are read: 2 gave
/// default lists uBlock Origin's trusted scriptlets.
pub const ENGINE_VERSION: &str = concat!("adblock-0.14.0+", env!("CARGO_PKG_VERSION"), "+rules-2");

/// Where a blocked request is sent instead: an address that cannot be connected, so it fails
/// as a network error without reaching any server (ADB-01, spec Q21).
pub const BLOCKED_URI: &str = "http://0.0.0.0/";

/// One list's cached copy, by URL in `lists.json` (FLT-01, FLT-04).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListCache {
    /// The file name under the ad-block folder.
    pub file: String,
    pub etag: Option<String>,
    pub title: String,
    pub rules: usize,
    pub format: Format,
    /// Unix milliseconds of the last successful download; 0 before the first.
    pub updated_at: i64,
    pub error: Option<String>,
}

/// `lists.json`: when the lists were last checked, and each list's cache (ADB-04, FLT-10).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListsState {
    /// Unix milliseconds of the last check of every enabled list; 0 when never.
    pub fetched_at: i64,
    pub engine_version: String,
    /// The enabled list URLs the cached engine was built from, sorted.
    pub engine_lists: Vec<String>,
    pub lists: BTreeMap<String, ListCache>,
}

impl ListsState {
    /// Whether the lists should be downloaded now (ADB-03, ADB-04).
    pub fn needs_fetch(&self, now_ms: i64) -> bool {
        self.fetched_at == 0 || now_ms - self.fetched_at > REFRESH_AFTER_MS
    }
}

/// The cache file of a list: a hash of its URL, so any URL is a safe file name.
pub fn list_file(url: &str) -> String {
    use sha2::Digest as _;
    let digest = sha2::Sha256::digest(url.as_bytes());
    let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    format!("list-{hex}.txt")
}

/// What to download in a refresh (FLT-04, FLT-10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Fetch {
    /// Only enabled lists with no cached copy.
    MissingOnly,
    /// Every enabled list when the last check is 7 days old, else only the missing ones.
    Due,
    /// Every enabled list now ("Update now").
    All,
}

/// One list as the settings page shows it (FLT-01).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListStatus {
    pub url: String,
    pub title: String,
    pub enabled: bool,
    pub default: bool,
    pub rules: Option<usize>,
    pub updated_at: i64,
    pub error: Option<String>,
}

/// When every enabled list was last checked, from what is cached in `dir` (FLT-10).
pub fn fetched_at(dir: &Path) -> i64 {
    store::load_json::<ListsState>(&dir.join(STATE_FILE), 0)
        .value
        .fetched_at
}

/// The rows for `lists`, from what is cached in `dir`.
pub fn statuses(dir: &Path, lists: &[FilterList]) -> Vec<ListStatus> {
    let state: ListsState = store::load_json(&dir.join(STATE_FILE), 0).value;
    rows(&state, lists)
}

fn rows(state: &ListsState, lists: &[FilterList]) -> Vec<ListStatus> {
    lists
        .iter()
        .map(|l| {
            let cache = state.lists.get(&l.url);
            ListStatus {
                url: l.url.clone(),
                title: cache
                    .map(|c| c.title.clone())
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| filters::title("", &l.url)),
                enabled: l.enabled,
                default: filters::is_default(&l.url),
                rules: cache.filter(|c| c.updated_at > 0).map(|c| c.rules),
                updated_at: cache.map_or(0, |c| c.updated_at),
                error: cache.and_then(|c| c.error.clone()),
            }
        })
        .collect()
}

fn enabled_urls(lists: &[FilterList]) -> Vec<String> {
    let mut urls: Vec<String> = lists
        .iter()
        .filter(|l| l.enabled)
        .map(|l| l.url.clone())
        .collect();
    urls.sort();
    urls
}

/// WebView2's resource contexts, by their numeric value, as adblock request types
/// (`COREWEBVIEW2_WEB_RESOURCE_CONTEXT`; design: adblock.rs).
pub fn request_type(context: i32, top_frame: bool) -> &'static str {
    match context {
        1 if top_frame => "main_frame",
        1 => "sub_frame",
        2 => "stylesheet",
        3 => "image",
        4 => "media",
        5 => "font",
        6 => "script",
        7 | 8 | 10 => "xmlhttprequest",
        11 => "websocket",
        14 => "ping",
        15 => "csp_report",
        _ => "other",
    }
}

/// The page or worker a request is made for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source<'a> {
    /// A document: the top-level URL of the view making it.
    Document(&'a str),
    /// A service or shared worker: WebView2 names no initiator, so the request's own origin
    /// stands in (design R6).
    Worker,
}

#[derive(Default)]
pub struct AdBlocker {
    engine: Option<::adblock::Engine>,
    paused: BTreeSet<String>,
    /// AdNauseam blocks instead: nothing is blocked or answered with a stand-in (ADN-03).
    standby: bool,
    /// Scriptlets and stand-ins, applied to every engine loaded (FLT-15, FLT-16).
    resources: Vec<::adblock::resources::Resource>,
}

/// What to do with a request (ADB-01, FLT-16).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    /// Fail it as a network error.
    Block,
    /// Answer it with a stand-in, without contacting the server.
    StandIn {
        mime: String,
        body: Vec<u8>,
    },
}

/// The MIME type and bytes of a `data:<mime>;base64,<body>` URL.
fn decode_data_url(url: &str) -> Option<(String, Vec<u8>)> {
    use base64::Engine as _;
    let rest = url.strip_prefix("data:")?;
    let (meta, body) = rest.split_once(',')?;
    let mime = meta.strip_suffix(";base64")?;
    let body = base64::engine::general_purpose::STANDARD
        .decode(body)
        .ok()?;
    Some((mime.to_owned(), body))
}

impl std::fmt::Debug for AdBlocker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AdBlocker")
            .field("loaded", &self.engine.is_some())
            .field("paused", &self.paused)
            .finish()
    }
}

impl AdBlocker {
    /// An engine straight from filter text, for tests.
    pub fn from_rules(rules: &str) -> Self {
        Self::from_lists(&[(rules.to_owned(), Format::Adblock)])
    }

    /// An engine from rules read as a default list, so its scriptlets may run; for tests.
    pub fn from_default_rules(rules: &str) -> Self {
        Self {
            engine: Some(build_with(&[(rules.to_owned(), Format::Adblock, true)])),
            paused: BTreeSet::new(),
            standby: false,
            resources: Vec::new(),
        }
    }

    /// An engine from list texts and their formats, for tests.
    pub fn from_lists(lists: &[(String, Format)]) -> Self {
        Self {
            engine: Some(build(lists)),
            paused: BTreeSet::new(),
            standby: false,
            resources: Vec::new(),
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.engine.is_some()
    }

    /// Load a serialized engine (ADB-05). On failure the current engine is kept.
    pub fn load(&mut self, serialized: &[u8]) -> Result<(), String> {
        let mut engine = ::adblock::Engine::default();
        engine
            .deserialize(serialized)
            .map_err(|e| format!("{e:?}"))?;
        if !self.resources.is_empty() {
            engine.use_resources(self.resources.clone());
        }
        self.engine = Some(engine);
        Ok(())
    }

    /// Use converted uBlock Origin resources, now and for every later engine (FLT-15).
    pub fn set_resources(&mut self, json: &[u8]) -> Result<(), String> {
        let resources: Vec<::adblock::resources::Resource> =
            serde_json::from_slice(json).map_err(|e| e.to_string())?;
        if let Some(engine) = &mut self.engine {
            engine.use_resources(resources.clone());
        }
        self.resources = resources;
        Ok(())
    }

    /// Stand by while AdNauseam blocks; the engine stays loaded for when it stops (ADN-03).
    pub fn set_standby(&mut self, standby: bool) {
        self.standby = standby;
    }

    pub fn set_paused(&mut self, hosts: &BTreeSet<String>) {
        self.paused = hosts.clone();
    }

    fn paused_for(&self, page: &str) -> bool {
        host_of(page).is_some_and(|h| self.paused.contains(&h))
    }

    /// Whether to fail this request instead of sending it (ADB-01). Only http and
    /// https are checked; nothing is blocked while no engine is loaded (ADB-07) or on a paused
    /// host (ADB-08).
    pub fn should_block(&self, url: &str, source: Source<'_>, request_type: &str) -> bool {
        self.check(url, source, request_type) != Verdict::Allow
    }

    /// What to do with this request: allow it, fail it, or answer it with a stand-in when a
    /// redirect rule names one the uBlock Origin copy holds (ADB-01, FLT-16).
    pub fn check(&self, url: &str, source: Source<'_>, request_type: &str) -> Verdict {
        let Some(engine) = &self.engine else {
            return Verdict::Allow;
        };
        if self.standby {
            return Verdict::Allow;
        }
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Verdict::Allow;
        }
        let origin;
        let source_url = match source {
            Source::Document(page) => page,
            Source::Worker => {
                origin = url::Url::parse(url)
                    .map(|u| u.origin().ascii_serialization())
                    .unwrap_or_default();
                &origin
            }
        };
        if self.paused_for(source_url) {
            return Verdict::Allow;
        }
        let Ok(request) = ::adblock::request::Request::new(url, source_url, request_type, "get")
        else {
            return Verdict::Allow;
        };
        let result = engine.check_network_request(&request);
        if let Some((mime, body)) = result.redirect.as_deref().and_then(decode_data_url) {
            return Verdict::StandIn { mime, body };
        }
        if result.should_block() {
            Verdict::Block
        } else {
            Verdict::Allow
        }
    }

    /// The definition of the scriptlet function `name`, after the definitions it depends on,
    /// from the uBlock Origin resources in use (FLT-17).
    pub fn scriptlet_library(&self, name: &str) -> Option<String> {
        use base64::Engine as _;
        let text = |r: &::adblock::resources::Resource| {
            base64::engine::general_purpose::STANDARD
                .decode(&r.content)
                .ok()
                .and_then(|b| String::from_utf8(b).ok())
        };
        let function = |t: &str| -> Option<String> {
            let rest = t.trim_start().strip_prefix("function ")?;
            let end = rest.find('(')?;
            Some(rest[..end].trim().to_owned())
        };
        let by_name = |n: &str| {
            self.resources
                .iter()
                .find(|r| r.name == n || r.aliases.iter().any(|a| a == n))
        };
        let root = self
            .resources
            .iter()
            .find(|r| text(r).as_deref().and_then(function).as_deref() == Some(name))?;
        fn visit<'r>(
            r: &'r ::adblock::resources::Resource,
            by_name: &dyn Fn(&str) -> Option<&'r ::adblock::resources::Resource>,
            seen: &mut BTreeSet<String>,
            order: &mut Vec<&'r ::adblock::resources::Resource>,
        ) {
            if !seen.insert(r.name.clone()) {
                return;
            }
            for dep in &r.dependencies {
                if let Some(d) = by_name(dep) {
                    visit(d, by_name, seen, order);
                }
            }
            order.push(r);
        }
        let mut order = Vec::new();
        visit(root, &by_name, &mut BTreeSet::new(), &mut order);
        let parts: Option<Vec<String>> = order.into_iter().map(text).collect();
        Some(parts?.join("\n"))
    }

    /// The scriptlets and hiding selectors the lists give `url`, ignoring pauses (FLT-17).
    pub fn host_code(&self, url: &str) -> crate::companion::HostCode {
        let Some(engine) = &self.engine else {
            return crate::companion::HostCode::default();
        };
        let resources = engine.url_cosmetic_resources(url);
        let mut selectors: Vec<String> = resources
            .hide_selectors
            .iter()
            .filter(|s| !resources.exceptions.contains(*s))
            .cloned()
            .collect();
        selectors.sort();
        let mut exceptions: Vec<String> = resources.exceptions.into_iter().collect();
        exceptions.sort();
        crate::companion::HostCode {
            script: resources.injected_script,
            selectors,
            exceptions,
            generichide: resources.generichide,
        }
    }
}

/// The lowercase host of a web page URL; internal pages have none.
pub fn host_of(page: &str) -> Option<String> {
    if crate::internal::is_internal(page) {
        return None;
    }
    let url = url::Url::parse(page).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    url.host_str().map(str::to_ascii_lowercase)
}

/// An engine from lists the user added, which may block and hide but never run scriptlets.
pub(crate) fn build(lists: &[(String, Format)]) -> ::adblock::Engine {
    let lists: Vec<(String, Format, bool)> =
        lists.iter().map(|(t, f)| (t.clone(), *f, false)).collect();
    build_with(&lists)
}

/// An engine from `(text, format, default list)`. Only a default list's scriptlet rules get
/// the permission uBlock Origin's scriptlets need, so another list's run nothing (FLT-13).
pub(crate) fn build_with(lists: &[(String, Format, bool)]) -> ::adblock::Engine {
    let mut set = ::adblock::lists::FilterSet::new(false);
    for (text, format, default) in lists {
        let permissions = if *default {
            crate::ubo::DEFAULT_LISTS
        } else {
            ::adblock::resources::PermissionMask::default()
        };
        let engine_format = match format {
            Format::Adblock => ::adblock::lists::FilterFormat::Standard,
            Format::Hosts => ::adblock::lists::FilterFormat::Hosts,
        };
        set.add_filter_list(
            filters::prepare(text, *format),
            ::adblock::lists::ParseOptions {
                format: engine_format,
                permissions,
                ..::adblock::lists::ParseOptions::default()
            },
        );
    }
    ::adblock::Engine::new_with_filter_set(set)
}

/// What a refresh produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// A new engine, serialized and saved to disk; `None` when the cached one is current.
    pub engine: Option<Vec<u8>>,
    pub rows: Vec<ListStatus>,
    /// The size of the engine in use, serialized (FLT-01).
    pub engine_bytes: u64,
    /// When every enabled list was last checked; 0 when never (FLT-10).
    pub fetched_at: i64,
    /// Newly converted uBlock Origin resources; `None` when the cached ones are current.
    pub resources: Option<Vec<u8>>,
    /// A new companion generation to install; `None` when the current one still fits.
    pub companion: Option<std::path::PathBuf>,
}

/// Bring the cached lists and engine in `dir` up to date for `lists` (ADB-03…ADB-06, FLT-04).
///
/// `fetch` says which enabled lists are downloaded, each with its stored ETag; a 304 keeps the
/// stored text. The engine is rebuilt from the cached text of the enabled lists when any list
/// changed, when the enabled set differs from the one it was built from, when it is missing or
/// from another version, or when `rebuild` is set (the cached one failed to load). A failed
/// download leaves the cache as it was.
pub fn refresh(
    dir: &Path,
    downloader: &dyn Downloader,
    now_ms: i64,
    lists: &[FilterList],
    fetch: Fetch,
    rebuild: bool,
) -> Result<Report, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut state: ListsState = store::load_json(&dir.join(STATE_FILE), 0).value;
    // A removed list loses its cached copy and ETag (FLT-07); a switched-off one keeps them
    // (FLT-06).
    let removed: Vec<String> = state
        .lists
        .keys()
        .filter(|u| !lists.iter().any(|l| &l.url == *u))
        .cloned()
        .collect();
    for url in removed {
        if let Some(cache) = state.lists.remove(&url) {
            let _ = std::fs::remove_file(dir.join(cache.file));
        }
    }
    let enabled = enabled_urls(lists);
    let missing = |state: &ListsState, url: &str| {
        state
            .lists
            .get(url)
            .is_none_or(|c| c.updated_at == 0 || !dir.join(&c.file).exists())
    };
    let everything = match fetch {
        Fetch::All => true,
        Fetch::Due => state.needs_fetch(now_ms),
        Fetch::MissingOnly => false,
    };
    let wanted: Vec<&String> = enabled
        .iter()
        .filter(|u| everything || missing(&state, u))
        .collect();
    // Each list stands alone: a failed one keeps its last copy and shows why, and the others
    // still update (FLT-08, FLT-09).
    let mut changed = false;
    let mut failed = false;
    for url in wanted {
        let file = list_file(url);
        let etag = state
            .lists
            .get(url)
            .filter(|c| dir.join(&c.file).exists())
            .and_then(|c| c.etag.clone());
        match downloader.fetch(url, etag.as_deref(), MAX_LIST_BYTES) {
            Ok(Fetched::NotModified) => {
                if let Some(cache) = state.lists.get_mut(url) {
                    cache.error = None;
                }
            }
            Ok(Fetched::Body { bytes, etag }) => {
                store::atomic_write(&dir.join(&file), &bytes).map_err(|e| e.to_string())?;
                let text = String::from_utf8_lossy(&bytes);
                let format = filters::detect(&text);
                state.lists.insert(
                    url.clone(),
                    ListCache {
                        file,
                        etag,
                        title: filters::title(&text, url),
                        rules: filters::rule_count(&text, format),
                        format,
                        updated_at: now_ms,
                        error: None,
                    },
                );
                changed = true;
            }
            Err(e) => {
                tracing::warn!("{}", describe(url, &e));
                failed = true;
                let cache = state.lists.entry(url.clone()).or_insert_with(|| ListCache {
                    file,
                    ..ListCache::default()
                });
                cache.error = Some(download_failed(&e));
            }
        }
    }
    // A failed check is tried again at the next start (ADB-06).
    if everything && !failed {
        state.fetched_at = now_ms;
    }
    let stale = state.engine_version != ENGINE_VERSION
        || state.engine_lists != enabled
        || !dir.join(ENGINE_FILE).exists();
    let engine = if changed || stale || rebuild {
        let mut texts = Vec::new();
        for url in &enabled {
            let Some(cache) = state.lists.get(url) else {
                continue;
            };
            if let Ok(bytes) = std::fs::read(dir.join(&cache.file)) {
                texts.push((
                    String::from_utf8_lossy(&bytes).into_owned(),
                    cache.format,
                    filters::is_default(url),
                ));
            }
        }
        if texts.is_empty() && !enabled.is_empty() {
            let json = serde_json::to_vec_pretty(&state).map_err(|e| e.to_string())?;
            store::atomic_write(&dir.join(STATE_FILE), &json).map_err(|e| e.to_string())?;
            return Err(UNAVAILABLE.to_owned());
        }
        let serialized = build_with(&texts).serialize();
        store::atomic_write(&dir.join(ENGINE_FILE), &serialized).map_err(|e| e.to_string())?;
        state.engine_version = ENGINE_VERSION.to_owned();
        state.engine_lists = enabled;
        Some(serialized)
    } else {
        None
    };
    let json = serde_json::to_vec_pretty(&state).map_err(|e| e.to_string())?;
    store::atomic_write(&dir.join(STATE_FILE), &json).map_err(|e| e.to_string())?;
    let engine_bytes = match &engine {
        Some(bytes) => bytes.len() as u64,
        None => std::fs::metadata(dir.join(ENGINE_FILE)).map_or(0, |m| m.len()),
    };
    Ok(Report {
        engine,
        rows: rows(&state, lists),
        engine_bytes,
        fetched_at: state.fetched_at,
        resources: None,
        companion: None,
    })
}

/// [`refresh`], then, after a complete check of the lists or while no copy exists, bring the
/// uBlock Origin copy up to date (FLT-15). A failure there keeps the last copy; blocking goes
/// on without new stand-ins or scriptlets.
pub fn refresh_all(
    dir: &Path,
    downloader: &dyn Downloader,
    now_ms: i64,
    lists: &[FilterList],
    fetch: Fetch,
    rebuild: bool,
    paused: &BTreeSet<String>,
) -> Result<Report, String> {
    let full = match fetch {
        Fetch::All => true,
        Fetch::Due => store::load_json::<ListsState>(&dir.join(STATE_FILE), 0)
            .value
            .needs_fetch(now_ms),
        Fetch::MissingOnly => false,
    };
    let mut report = refresh(dir, downloader, now_ms, lists, fetch, rebuild)?;
    // A complete check of the lists succeeded just now.
    let checked = full && report.fetched_at == now_ms;
    let missing = fetch != Fetch::MissingOnly && crate::ubo::current_copy(dir).is_none();
    if checked || missing {
        match refresh_ubo(dir, downloader) {
            Ok(resources) => report.resources = resources,
            Err(e) => tracing::warn!("uBlock Origin resources: {e}"),
        }
    }
    // The companion follows the engine and resources it was generated from (FLT-17).
    let stale = report.engine.is_some()
        || report.resources.is_some()
        || crate::companion::current(dir).is_none()
        || companion_paused(dir) != *paused;
    if stale {
        match generate_companion(dir, lists, report.engine.as_deref(), paused) {
            Ok(path) => report.companion = Some(path),
            Err(e) => tracing::warn!("page protection: {e}"),
        }
    }
    Ok(report)
}

/// The paused hosts the current companion generation was written for.
const COMPANION_PAUSED_FILE: &str = "companion-paused.json";

fn companion_paused(dir: &Path) -> BTreeSet<String> {
    store::load_json(&dir.join(COMPANION_PAUSED_FILE), 0).value
}

/// Write a companion generation for the engine in use (`engine`, else the cached one) and the
/// saved resources, with `paused` left out (FLT-17, FLT-20).
pub fn generate_companion(
    dir: &Path,
    lists: &[FilterList],
    engine: Option<&[u8]>,
    paused: &BTreeSet<String>,
) -> Result<std::path::PathBuf, String> {
    let mut blocker = AdBlocker::default();
    if let Some(json) = cached_resources(dir) {
        blocker.set_resources(&json)?;
    }
    let bytes = match engine {
        Some(b) => b.to_vec(),
        None => std::fs::read(dir.join(ENGINE_FILE)).map_err(|e| e.to_string())?,
    };
    blocker.load(&bytes)?;
    let state: ListsState = store::load_json(&dir.join(STATE_FILE), 0).value;
    let texts: Vec<String> = lists
        .iter()
        .filter(|l| l.enabled)
        .filter_map(|l| state.lists.get(&l.url))
        .filter(|c| c.format == Format::Adblock)
        .filter_map(|c| std::fs::read(dir.join(&c.file)).ok())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .collect();
    let keys = crate::companion::keys(texts.iter().map(String::as_str));
    let generic = crate::companion::generic(texts.iter().map(String::as_str));
    let code = |url: &str| blocker.host_code(url);
    let library = |name: &str| blocker.scriptlet_library(name);
    let path = crate::companion::write(
        dir,
        &crate::companion::Input {
            keys: &keys,
            code: &code,
            paused,
            generic: &generic,
            library: &library,
        },
    )?;
    let json = serde_json::to_vec(paused).map_err(|e| e.to_string())?;
    store::atomic_write(&dir.join(COMPANION_PAUSED_FILE), &json).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Bring the uBlock Origin copy to the newest release and convert it when it changed or was
/// never converted. Returns the new resources file, when one was written (FLT-15).
fn refresh_ubo(dir: &Path, downloader: &dyn Downloader) -> Result<Option<Vec<u8>>, String> {
    let current = crate::ubo::current_copy(dir);
    let listed = match downloader.fetch(crate::ubo::VERSIONS_URL, None, MAX_LIST_BYTES) {
        Ok(Fetched::Body { bytes, .. }) => {
            crate::ubo::newest_release(&String::from_utf8_lossy(&bytes))
        }
        Ok(Fetched::NotModified) => None,
        Err(e) => return Err(format!("release list: {e}")),
    };
    let copy = match (listed, &current) {
        (Some(tag), Some((have, path))) if *have == tag => path.clone(),
        (Some(tag), _) => crate::ubo::fetch_copy(dir, downloader, &tag)?,
        (None, Some((_, path))) => path.clone(),
        (None, None) => return Err("no release tag listed".into()),
    };
    let fresh = current.as_ref().is_none_or(|(_, p)| *p != copy);
    if !fresh && dir.join(RESOURCES_FILE).exists() {
        return Ok(None);
    }
    let resources = crate::ubo::convert(&copy);
    // A release whose layout changed converts to few scriptlets: keep the last good set (R8).
    let scriptlets = resources
        .iter()
        .filter(|r| {
            !r.permission
                .is_injectable_by(::adblock::resources::PermissionMask::default())
        })
        .count();
    if scriptlets < MIN_SCRIPTLETS {
        return Err(format!(
            "only {scriptlets} scriptlets converted; keeping the last set"
        ));
    }
    let json = serde_json::to_vec(&resources).map_err(|e| e.to_string())?;
    store::atomic_write(&dir.join(RESOURCES_FILE), &json).map_err(|e| e.to_string())?;
    Ok(Some(json))
}

/// Fewer converted scriptlets than this means uBlock Origin's files changed shape (design R8).
const MIN_SCRIPTLETS: usize = if cfg!(test) { 1 } else { 100 };

/// The converted resources saved by the last refresh (FLT-15, FLT-16).
pub fn cached_resources(dir: &Path) -> Option<Vec<u8>> {
    std::fs::read(dir.join(RESOURCES_FILE)).ok()
}

/// The row's message for a failed download (FLT-08).
fn download_failed(error: &NetError) -> String {
    let reason = match error {
        NetError::TooLarge { limit_mib } => format!("list larger than {limit_mib} MiB"),
        other => other.to_string(),
    };
    format!("Download failed: {reason}")
}

fn describe(url: &str, error: &NetError) -> String {
    let error = match error {
        NetError::TooLarge { limit_mib } => format!("list larger than {limit_mib} MiB"),
        other => other.to_string(),
    };
    format!("{url}: {error}")
}

/// The cached engine, when one exists for this build's engine format and for exactly the
/// enabled lists (ADB-05, FLT-04).
pub fn cached_engine(dir: &Path, lists: &[FilterList]) -> Option<Vec<u8>> {
    let state: ListsState = store::load_json(&dir.join(STATE_FILE), 0).value;
    if state.engine_version != ENGINE_VERSION || state.engine_lists != enabled_urls(lists) {
        return None;
    }
    std::fs::read(dir.join(ENGINE_FILE)).ok()
}

/// Whether the enabled lists are due for a download (ADB-03, ADB-04).
pub fn due(dir: &Path, now_ms: i64, lists: &[FilterList]) -> bool {
    let state: ListsState = store::load_json(&dir.join(STATE_FILE), 0).value;
    state.needs_fetch(now_ms)
        || lists.iter().filter(|l| l.enabled).any(|l| {
            state
                .lists
                .get(&l.url)
                .is_none_or(|c| !dir.join(&c.file).exists())
        })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    const PAGE: &str = "https://news.example/article";
    const RULES: &str = "||ads.example^\n||tracker.example^$third-party\n@@||ads.example/allowed.js\nnews.example##.ad-banner\nnews.example##div#sponsor\nnews.example#@#div#sponsor\n";

    #[test]
    fn adb_01_blocks_listed_requests_unless_an_exception_matches() {
        let blocker = AdBlocker::from_rules(RULES);
        let page = Source::Document(PAGE);
        assert!(blocker.should_block("https://ads.example/banner.js", page.clone(), "script"));
        assert!(blocker.should_block("https://ads.example/pixel.gif", page.clone(), "image"));
        assert!(!blocker.should_block("https://ads.example/allowed.js", page.clone(), "script"));
        assert!(!blocker.should_block("https://cdn.example/app.js", page.clone(), "script"));
        assert!(blocker.should_block("https://tracker.example/t.js", page.clone(), "script"));
        // A first-party request does not match a $third-party rule.
        let own = Source::Document("https://tracker.example/");
        assert!(!blocker.should_block("https://tracker.example/t.js", own, "script"));
        assert!(!blocker.should_block("data:text/plain,ads.example", page, "other"));
        assert_eq!(BLOCKED_URI, "http://0.0.0.0/");
        // The stand-in address is never itself blocked or re-checked as a web page.
        assert!(!blocker.should_block(BLOCKED_URI, Source::Document(PAGE), "script"));
    }

    #[test]
    fn adb_01_worker_requests_are_checked_against_their_own_origin() {
        let blocker = AdBlocker::from_rules(RULES);
        assert!(blocker.should_block(
            "https://ads.example/sw-fetch",
            Source::Worker,
            "xmlhttprequest"
        ));
        assert!(!blocker.should_block(
            "https://tracker.example/x",
            Source::Worker,
            "xmlhttprequest"
        ));
    }

    #[test]
    fn adb_01_webview2_contexts_map_to_request_types() {
        let cases = [
            ((1, true), "main_frame"),
            ((1, false), "sub_frame"),
            ((2, false), "stylesheet"),
            ((3, false), "image"),
            ((4, false), "media"),
            ((5, false), "font"),
            ((6, false), "script"),
            ((7, false), "xmlhttprequest"),
            ((8, false), "xmlhttprequest"),
            ((10, false), "xmlhttprequest"),
            ((11, false), "websocket"),
            ((14, false), "ping"),
            ((15, false), "csp_report"),
            ((9, false), "other"),
            ((12, false), "other"),
            ((13, false), "other"),
            ((16, false), "other"),
        ];
        for ((context, top), want) in cases {
            assert_eq!(request_type(context, top), want, "{context}");
        }
    }

    #[test]
    fn adb_02_hides_the_hosts_selectors_except_exceptions() {
        let blocker = AdBlocker::from_rules(RULES);
        assert_eq!(
            blocker.host_code(PAGE).selectors,
            vec![".ad-banner".to_owned()]
        );
        assert!(
            blocker
                .host_code("https://other.example/")
                .selectors
                .is_empty()
        );
        // The companion's tables give the host them, and only it (FLT-19).
        let keys = crate::companion::keys([RULES]);
        let code = |url: &str| blocker.host_code(url);
        let paused = BTreeSet::new();
        let files = crate::companion::files(
            &crate::companion::Input {
                keys: &keys,
                code: &code,
                paused: &paused,
                generic: &Default::default(),
                library: &|_: &str| None,
            },
            1,
        );
        let data: serde_json::Value = serde_json::from_slice(&files["data.json"]).expect("data");
        assert_eq!(
            data["keys"]["news.example"]["s"],
            serde_json::json!([".ad-banner"])
        );
        assert_eq!(
            data["keys"].as_object().expect("keys").len(),
            1,
            "nothing for other hosts"
        );
    }

    #[test]
    fn adb_07_nothing_is_blocked_or_hidden_without_an_engine() {
        let blocker = AdBlocker::default();
        assert!(!blocker.is_loaded());
        assert!(!blocker.should_block(
            "https://ads.example/banner.js",
            Source::Document(PAGE),
            "script"
        ));
        assert_eq!(
            blocker.host_code(PAGE),
            crate::companion::HostCode::default()
        );
    }

    #[test]
    fn adb_08_a_paused_host_is_neither_blocked_nor_hidden() {
        let mut blocker = AdBlocker::from_rules(RULES);
        let paused = BTreeSet::from(["news.example".to_owned()]);
        blocker.set_paused(&paused);
        assert!(!blocker.should_block(
            "https://ads.example/banner.js",
            Source::Document(PAGE),
            "script"
        ));
        // Hiding: the companion's page script stays out of a paused host.
        let keys = crate::companion::keys([RULES]);
        let code = |url: &str| blocker.host_code(url);
        let files = crate::companion::files(
            &crate::companion::Input {
                keys: &keys,
                code: &code,
                paused: &paused,
                generic: &Default::default(),
                library: &|_: &str| None,
            },
            1,
        );
        let manifest: serde_json::Value =
            serde_json::from_slice(&files["manifest.json"]).expect("manifest");
        assert_eq!(
            manifest["content_scripts"][0]["exclude_matches"],
            serde_json::json!(["*://news.example/*", "*://*.news.example/*"])
        );
        assert!(blocker.should_block(
            "https://ads.example/b.js",
            Source::Document("https://blog.example/"),
            "script"
        ));
        assert_eq!(
            host_of("https://News.Example:8443/x"),
            Some("news.example".into())
        );
        assert_eq!(host_of("rusty://history"), None);
        assert_eq!(host_of(&crate::internal::Page::History.serve_url()), None);
    }

    /// Serves fixed list bodies by URL and records each request's ETag.
    struct Lists {
        responses: RefCell<BTreeMap<String, Result<Fetched, NetError>>>,
        asked: RefCell<Vec<(String, Option<String>, u64)>>,
    }

    impl Lists {
        fn new(responses: Vec<(&str, Result<Fetched, NetError>)>) -> Self {
            Self {
                responses: RefCell::new(
                    responses
                        .into_iter()
                        .map(|(u, r)| (u.to_owned(), r))
                        .collect(),
                ),
                asked: RefCell::new(Vec::new()),
            }
        }
    }

    impl Downloader for Lists {
        fn fetch(&self, url: &str, etag: Option<&str>, max: u64) -> Result<Fetched, NetError> {
            self.asked
                .borrow_mut()
                .push((url.to_owned(), etag.map(str::to_owned), max));
            self.responses
                .borrow()
                .get(url)
                .cloned()
                .unwrap_or(Err(NetError::Status(404)))
        }
    }

    fn body(text: &str, etag: &str) -> Result<Fetched, NetError> {
        Ok(Fetched::Body {
            bytes: text.as_bytes().to_vec(),
            etag: Some(etag.to_owned()),
        })
    }

    const DAY: i64 = 24 * 60 * 60 * 1000;

    use crate::filters::DEFAULTS;

    /// The two lists of the original ad blocker, both enabled.
    fn two() -> Vec<FilterList> {
        DEFAULTS[..2]
            .iter()
            .map(|(url, _)| FilterList {
                url: (*url).to_owned(),
                enabled: true,
            })
            .collect()
    }

    #[test]
    fn adb_03_a_first_start_downloads_both_lists_builds_and_saves_the_engine() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(due(dir.path(), 1_000, &two()));
        let lists = Lists::new(vec![
            (DEFAULTS[0].0, body("||ads.example^\n", "e1")),
            (DEFAULTS[1].0, body("||tracker.example^\n", "p1")),
        ]);
        let Ok(Report {
            engine: Some(bytes),
            ..
        }) = refresh(dir.path(), &lists, 1_000, &two(), Fetch::Due, false)
        else {
            panic!("no engine built");
        };
        let asked: Vec<_> = lists
            .asked
            .borrow()
            .iter()
            .map(|(u, e, m)| (u.clone(), e.clone(), *m))
            .collect();
        assert_eq!(
            asked,
            vec![
                (DEFAULTS[0].0.to_owned(), None, 16 * 1024 * 1024),
                (DEFAULTS[1].0.to_owned(), None, 16 * 1024 * 1024),
            ]
        );
        let mut blocker = AdBlocker::default();
        blocker.load(&bytes).expect("load");
        assert!(blocker.should_block(
            "https://tracker.example/t.js",
            Source::Document(PAGE),
            "script"
        ));
        assert_eq!(cached_engine(dir.path(), &two()), Some(bytes));
        assert!(!due(dir.path(), 1_000 + DAY, &two()));
    }

    #[test]
    fn adb_04_after_seven_days_lists_are_fetched_with_their_etag_and_304_keeps_the_engine() {
        let dir = tempfile::tempdir().expect("tempdir");
        let first = Lists::new(vec![
            (DEFAULTS[0].0, body("||ads.example^\n", "e1")),
            (DEFAULTS[1].0, body("||t.example^\n", "p1")),
        ]);
        refresh(dir.path(), &first, 1, &two(), Fetch::Due, false).expect("first");
        assert!(!due(dir.path(), 1 + 7 * DAY, &two()));
        assert!(due(dir.path(), 2 + 7 * DAY, &two()));
        let again = Lists::new(vec![
            (DEFAULTS[0].0, Ok(Fetched::NotModified)),
            (DEFAULTS[1].0, Ok(Fetched::NotModified)),
        ]);
        let report =
            refresh(dir.path(), &again, 2 + 7 * DAY, &two(), Fetch::Due, false).expect("refresh");
        assert_eq!(report.engine, None, "a 304 keeps the engine");
        let etags: Vec<_> = again
            .asked
            .borrow()
            .iter()
            .map(|(_, e, _)| e.clone())
            .collect();
        assert_eq!(etags, vec![Some("e1".into()), Some("p1".into())]);
        assert!(
            !due(dir.path(), 3 + 7 * DAY, &two()),
            "a 304 counts as fetched"
        );
        // A 200 for one list rebuilds the engine.
        let changed = Lists::new(vec![
            (DEFAULTS[0].0, body("||new-ads.example^\n", "e2")),
            (DEFAULTS[1].0, Ok(Fetched::NotModified)),
        ]);
        let Ok(Report {
            engine: Some(bytes),
            ..
        }) = refresh(dir.path(), &changed, 20 * DAY, &two(), Fetch::Due, false)
        else {
            panic!("no rebuild");
        };
        let mut blocker = AdBlocker::default();
        blocker.load(&bytes).expect("load");
        assert!(blocker.should_block(
            "https://new-ads.example/x.js",
            Source::Document(PAGE),
            "script"
        ));
        assert!(
            blocker.should_block("https://t.example/x.js", Source::Document(PAGE), "script"),
            "unchanged list kept"
        );
    }

    #[test]
    fn adb_05_a_cached_engine_from_another_version_or_one_that_fails_is_rebuilt_from_stored_text() {
        let dir = tempfile::tempdir().expect("tempdir");
        let lists = Lists::new(vec![
            (DEFAULTS[0].0, body("||ads.example^\n", "e1")),
            (DEFAULTS[1].0, body("", "p1")),
        ]);
        refresh(dir.path(), &lists, 1, &two(), Fetch::Due, false).expect("first");
        let offline = Lists::new(vec![]);
        // A broken engine file: the caller asks for a rebuild; nothing is downloaded.
        std::fs::write(dir.path().join(ENGINE_FILE), b"garbage").expect("corrupt");
        let mut blocker = AdBlocker::default();
        assert!(
            blocker
                .load(&cached_engine(dir.path(), &two()).expect("cached"))
                .is_err()
        );
        let Ok(Report {
            engine: Some(bytes),
            ..
        }) = refresh(dir.path(), &offline, 2, &two(), Fetch::MissingOnly, true)
        else {
            panic!("no rebuild");
        };
        assert!(offline.asked.borrow().is_empty());
        blocker.load(&bytes).expect("rebuilt engine loads");
        // Another build's engine format is not loaded at all.
        let mut state: ListsState =
            serde_json::from_slice(&std::fs::read(dir.path().join(STATE_FILE)).expect("state"))
                .expect("json");
        state.engine_version = "adblock-0.1.0+0.0.1".into();
        std::fs::write(
            dir.path().join(STATE_FILE),
            serde_json::to_vec(&state).expect("json"),
        )
        .expect("write");
        assert_eq!(cached_engine(dir.path(), &two()), None);
        assert!(matches!(
            refresh(dir.path(), &offline, 3, &two(), Fetch::MissingOnly, false),
            Ok(Report {
                engine: Some(_),
                ..
            })
        ));
    }

    #[test]
    fn adb_06_a_failed_download_keeps_the_cache_and_retries_next_start() {
        let dir = tempfile::tempdir().expect("tempdir");
        let failing = Lists::new(vec![
            (DEFAULTS[0].0, Err(NetError::Other("timed out".into()))),
            (DEFAULTS[1].0, Err(NetError::TooLarge { limit_mib: 16 })),
        ]);
        assert_eq!(
            refresh(dir.path(), &failing, 1, &two(), Fetch::Due, false),
            Err(UNAVAILABLE.to_owned()),
            "no list has a copy"
        );
        assert_eq!(cached_engine(dir.path(), &two()), None);
        assert!(due(dir.path(), 2, &two()), "tried again at the next start");
        assert!(!dir.path().join(list_file(DEFAULTS[0].0)).exists());
        // With a cached engine, a later failure leaves it in place.
        let good = Lists::new(vec![
            (DEFAULTS[0].0, body("||ads.example^\n", "e1")),
            (DEFAULTS[1].0, body("", "p1")),
        ]);
        refresh(dir.path(), &good, 3, &two(), Fetch::Due, false).expect("good");
        let cached = cached_engine(dir.path(), &two()).expect("cached");
        let down = Lists::new(vec![]);
        let report = refresh(dir.path(), &down, 10 * DAY, &two(), Fetch::Due, false)
            .expect("the cached lists serve");
        assert_eq!(report.engine, None, "nothing changed");
        assert_eq!(cached_engine(dir.path(), &two()), Some(cached));
        assert!(
            due(dir.path(), 10 * DAY, &two()),
            "tried again at the next start"
        );
        assert_eq!(UNAVAILABLE, "Ad blocker: filter lists unavailable");
    }

    #[test]
    fn flt_08_a_failed_list_keeps_its_copy_and_shows_why_until_a_download_succeeds() {
        let dir = tempfile::tempdir().expect("tempdir");
        let first = Lists::new(vec![
            (DEFAULTS[0].0, body("||ads.example^\n", "e1")),
            (DEFAULTS[1].0, body("||t.example^\n", "p1")),
        ]);
        refresh(dir.path(), &first, 1, &two(), Fetch::Due, false).expect("first");
        let mixed = Lists::new(vec![
            (DEFAULTS[0].0, body("||new.example^\n", "e2")),
            (DEFAULTS[1].0, Err(NetError::Status(404))),
        ]);
        let report = refresh(dir.path(), &mixed, 2, &two(), Fetch::All, false).expect("mixed");
        assert_eq!(
            report.rows[1].error.as_deref(),
            Some("Download failed: HTTP 404")
        );
        assert_eq!(report.rows[1].updated_at, 1, "the old copy's time");
        assert_eq!(report.rows[0].error, None);
        let mut blocker = AdBlocker::default();
        blocker
            .load(&report.engine.expect("rebuilt"))
            .expect("load");
        assert!(
            blocker.should_block("https://t.example/x", Source::Document(PAGE), "script"),
            "the failed list's last copy still applies"
        );
        assert!(blocker.should_block("https://new.example/x", Source::Document(PAGE), "script"));
        for (error, shown) in [
            (
                NetError::TooLarge { limit_mib: 16 },
                "Download failed: list larger than 16 MiB",
            ),
            (
                NetError::Other("timed out".into()),
                "Download failed: timed out",
            ),
        ] {
            let failing = Lists::new(vec![
                (DEFAULTS[0].0, Ok(Fetched::NotModified)),
                (DEFAULTS[1].0, Err(error)),
            ]);
            let report = refresh(dir.path(), &failing, 3, &two(), Fetch::All, false).expect("kept");
            assert_eq!(report.rows[1].error.as_deref(), Some(shown));
            assert_eq!(
                statuses(dir.path(), &two())[1].error.as_deref(),
                Some(shown),
                "saved"
            );
        }
        let fixed = Lists::new(vec![
            (DEFAULTS[0].0, Ok(Fetched::NotModified)),
            (DEFAULTS[1].0, Ok(Fetched::NotModified)),
        ]);
        let report = refresh(dir.path(), &fixed, 4, &two(), Fetch::All, false).expect("fixed");
        assert_eq!(report.rows[1].error, None, "cleared by a later success");
    }

    #[test]
    fn flt_08_flt_09_a_list_with_no_copy_is_left_out_while_the_others_apply() {
        let dir = tempfile::tempdir().expect("tempdir");
        let lists = Lists::new(vec![
            (DEFAULTS[0].0, body("||ads.example^\n", "e1")),
            (DEFAULTS[1].0, Err(NetError::Status(503))),
        ]);
        let report = refresh(dir.path(), &lists, 1, &two(), Fetch::Due, false).expect("partial");
        let mut blocker = AdBlocker::default();
        blocker.load(&report.engine.expect("built")).expect("load");
        assert!(blocker.should_block("https://ads.example/x", Source::Document(PAGE), "script"));
        assert!(
            dir.path().join(list_file(DEFAULTS[0].0)).exists(),
            "the good list is stored"
        );
        assert_eq!(report.rows[1].rules, None);
        assert_eq!(
            report.rows[1].error.as_deref(),
            Some("Download failed: HTTP 503")
        );
        // The next start asks again only for the one that failed.
        assert!(due(dir.path(), 2, &two()));
        let retry = Lists::new(vec![(DEFAULTS[1].0, body("||t.example^\n", "p1"))]);
        let report = refresh(dir.path(), &retry, 2, &two(), Fetch::Due, false).expect("retry");
        assert_eq!(report.rows[1].rules, Some(1));
    }

    #[test]
    fn flt_10_update_now_checks_every_enabled_list_with_its_etag_and_records_the_time() {
        let dir = tempfile::tempdir().expect("tempdir");
        let first = Lists::new(vec![
            (DEFAULTS[0].0, body("||ads.example^\n", "e1")),
            (DEFAULTS[1].0, body("||t.example^\n", "p1")),
        ]);
        refresh(dir.path(), &first, 1, &two(), Fetch::Due, false).expect("first");
        // A day later the weekly check is not due: nothing is requested.
        let quiet = Lists::new(vec![]);
        refresh(dir.path(), &quiet, DAY, &two(), Fetch::Due, false).expect("not due");
        assert!(quiet.asked.borrow().is_empty());
        let now = Lists::new(vec![
            (DEFAULTS[0].0, Ok(Fetched::NotModified)),
            (DEFAULTS[1].0, body("||t2.example^\n", "p2")),
        ]);
        let report = refresh(dir.path(), &now, DAY, &two(), Fetch::All, false).expect("now");
        let asked: Vec<(String, Option<String>)> = now
            .asked
            .borrow()
            .iter()
            .map(|(u, e, _)| (u.clone(), e.clone()))
            .collect();
        assert_eq!(
            asked,
            vec![
                (DEFAULTS[0].0.to_owned(), Some("e1".into())),
                (DEFAULTS[1].0.to_owned(), Some("p1".into())),
            ]
        );
        let mut blocker = AdBlocker::default();
        blocker
            .load(&report.engine.expect("changed"))
            .expect("load");
        assert!(blocker.should_block("https://t2.example/x", Source::Document(PAGE), "script"));
        assert_eq!(
            (report.rows[0].updated_at, report.rows[1].updated_at),
            (1, DAY)
        );
        assert!(
            !due(dir.path(), DAY + 6 * DAY, &two()),
            "the check time is recorded"
        );
        assert_eq!(report.fetched_at, DAY);
    }

    #[test]
    fn flt_04_an_added_list_is_the_only_download_and_the_engine_has_every_enabled_list() {
        let dir = tempfile::tempdir().expect("tempdir");
        let first = Lists::new(vec![
            (DEFAULTS[0].0, body("||ads.example^\n", "e1")),
            (DEFAULTS[1].0, body("||t.example^\n", "p1")),
        ]);
        refresh(dir.path(), &first, 1, &two(), Fetch::Due, false).expect("first");
        let mut set = two();
        set.push(FilterList {
            url: "https://lists.example/hosts.txt".into(),
            enabled: true,
        });
        let added = Lists::new(vec![(
            "https://lists.example/hosts.txt",
            body(
                "! Title: Local hosts\n0.0.0.0 hosts.example\n*.wild.example\n",
                "h1",
            ),
        )]);
        let report = refresh(dir.path(), &added, 2, &set, Fetch::MissingOnly, false).expect("add");
        let asked: Vec<String> = added
            .asked
            .borrow()
            .iter()
            .map(|(u, _, _)| u.clone())
            .collect();
        assert_eq!(asked, vec!["https://lists.example/hosts.txt".to_owned()]);
        let mut blocker = AdBlocker::default();
        blocker
            .load(&report.engine.expect("rebuilt"))
            .expect("load");
        for url in [
            "https://ads.example/a",
            "https://t.example/a",
            "https://hosts.example/a",
            "https://x.wild.example/a",
        ] {
            assert!(
                blocker.should_block(url, Source::Document(PAGE), "script"),
                "{url}"
            );
        }
        let row = report.rows.last().expect("row");
        assert_eq!(
            (row.title.as_str(), row.rules, row.updated_at, row.default),
            ("Local hosts", Some(2), 2, false)
        );
        assert_eq!(
            report.engine_bytes,
            std::fs::metadata(dir.path().join(ENGINE_FILE))
                .expect("engine")
                .len()
        );
        assert_eq!(
            cached_engine(dir.path(), &set).map(|b| b.len() as u64),
            Some(report.engine_bytes)
        );
        assert_eq!(
            cached_engine(dir.path(), &two()),
            None,
            "built for another set"
        );
        // The same set again: nothing to download, nothing to rebuild.
        let quiet = Lists::new(vec![]);
        let report =
            refresh(dir.path(), &quiet, 3, &set, Fetch::MissingOnly, false).expect("again");
        assert!(quiet.asked.borrow().is_empty());
        assert_eq!(report.engine, None);
        assert_eq!(statuses(dir.path(), &set), report.rows);
    }

    #[test]
    fn flt_06_a_switched_off_list_stops_applying_keeps_its_copy_and_is_not_fetched() {
        let dir = tempfile::tempdir().expect("tempdir");
        let first = Lists::new(vec![
            (DEFAULTS[0].0, body("||ads.example^\n", "e1")),
            (DEFAULTS[1].0, body("||t.example^\n", "p1")),
        ]);
        refresh(dir.path(), &first, 1, &two(), Fetch::Due, false).expect("first");
        let mut off = two();
        off[1].enabled = false;
        let only = Lists::new(vec![(DEFAULTS[0].0, Ok(Fetched::NotModified))]);
        let report = refresh(dir.path(), &only, 8 * DAY, &off, Fetch::All, false).expect("off");
        let asked: Vec<String> = only
            .asked
            .borrow()
            .iter()
            .map(|(u, _, _)| u.clone())
            .collect();
        assert_eq!(
            asked,
            vec![DEFAULTS[0].0.to_owned()],
            "not fetched while off"
        );
        let mut blocker = AdBlocker::default();
        blocker
            .load(&report.engine.expect("rebuilt"))
            .expect("load");
        assert!(!blocker.should_block("https://t.example/x", Source::Document(PAGE), "script"));
        assert!(blocker.should_block("https://ads.example/x", Source::Document(PAGE), "script"));
        assert!(
            dir.path().join(list_file(DEFAULTS[1].0)).exists(),
            "copy kept"
        );
        assert_eq!(report.rows[1].rules, Some(1));
        // Back on: the kept copy serves without a download.
        let none = Lists::new(vec![]);
        let report = refresh(
            dir.path(),
            &none,
            8 * DAY,
            &two(),
            Fetch::MissingOnly,
            false,
        )
        .expect("on");
        assert!(none.asked.borrow().is_empty());
        blocker
            .load(&report.engine.expect("rebuilt"))
            .expect("load");
        assert!(blocker.should_block("https://t.example/x", Source::Document(PAGE), "script"));
    }

    #[test]
    fn flt_07_a_removed_list_loses_its_copy_and_etag_and_the_engine_is_rebuilt() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut set = two();
        set.push(FilterList {
            url: "https://lists.example/a.txt".into(),
            enabled: true,
        });
        let lists = Lists::new(vec![
            (DEFAULTS[0].0, body("||ads.example^\n", "e1")),
            (DEFAULTS[1].0, body("||t.example^\n", "p1")),
            ("https://lists.example/a.txt", body("gone.example\n", "a1")),
        ]);
        refresh(dir.path(), &lists, 1, &set, Fetch::Due, false).expect("first");
        let file = dir.path().join(list_file("https://lists.example/a.txt"));
        assert!(file.exists());
        let report = refresh(
            dir.path(),
            &Lists::new(vec![]),
            2,
            &two(),
            Fetch::MissingOnly,
            false,
        )
        .expect("removed");
        assert!(!file.exists(), "copy deleted");
        let state: ListsState =
            serde_json::from_slice(&std::fs::read(dir.path().join(STATE_FILE)).expect("state"))
                .expect("json");
        assert!(
            !state.lists.contains_key("https://lists.example/a.txt"),
            "ETag dropped"
        );
        let mut blocker = AdBlocker::default();
        blocker
            .load(&report.engine.expect("rebuilt"))
            .expect("load");
        assert!(!blocker.should_block("https://gone.example/x", Source::Document(PAGE), "script"));
        assert!(blocker.should_block("https://ads.example/x", Source::Document(PAGE), "script"));
        assert_eq!(report.rows.len(), 2);
    }

    #[test]
    fn flt_14_a_refresh_requests_only_the_enabled_lists_urls() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut set = two();
        set.push(FilterList {
            url: "https://lists.example/off.txt".into(),
            enabled: false,
        });
        let lists = Lists::new(vec![
            (DEFAULTS[0].0, body("||ads.example^\n", "e1")),
            (DEFAULTS[1].0, body("||t.example^\n", "p1")),
        ]);
        refresh(dir.path(), &lists, 1, &set, Fetch::All, false).expect("refresh");
        let mut asked: Vec<String> = lists
            .asked
            .borrow()
            .iter()
            .map(|(u, _, _)| u.clone())
            .collect();
        asked.sort();
        let mut expected = vec![DEFAULTS[0].0.to_owned(), DEFAULTS[1].0.to_owned()];
        expected.sort();
        assert_eq!(asked, expected);
    }

    /// The lists, uBlock Origin's release list and its CDN, in one downloader.
    struct Everything {
        lists: Lists,
        cdn: crate::ubo::tests::Cdn,
        versions: RefCell<Result<String, NetError>>,
        asked: RefCell<Vec<String>>,
    }

    impl Everything {
        fn new(tag: &str) -> Self {
            Self {
                lists: Lists::new(vec![
                    (
                        DEFAULTS[0].0,
                        body("||ads.example^$script,redirect=noop.js\n", "e1"),
                    ),
                    (DEFAULTS[1].0, body("||t.example^\n", "p1")),
                ]),
                cdn: crate::ubo::tests::Cdn::new(tag),
                versions: RefCell::new(Ok(format!(
                    r#"{{"versions":[{{"version":"{tag}b1"}},{{"version":"{tag}"}}]}}"#
                ))),
                asked: RefCell::new(Vec::new()),
            }
        }
    }

    impl Downloader for Everything {
        fn fetch(&self, url: &str, etag: Option<&str>, max: u64) -> Result<Fetched, NetError> {
            self.asked.borrow_mut().push(url.to_owned());
            if url == crate::ubo::VERSIONS_URL {
                return self.versions.borrow().clone().map(|v| Fetched::Body {
                    bytes: v.into_bytes(),
                    etag: None,
                });
            }
            if url.starts_with(crate::ubo::CDN) {
                return self.cdn.fetch(url, etag, max);
            }
            self.lists.fetch(url, etag, max)
        }
    }

    #[test]
    fn flt_13_flt_17_a_refresh_writes_the_companion_and_only_default_lists_run_scriptlets() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mine = "https://lists.example/mine.txt";
        let mut all = Everything::new(crate::ubo::tests::TAG);
        all.lists = Lists::new(vec![
            (
                DEFAULTS[0].0,
                body(
                    "news.example##+js(set, adFlag, 1)\nnews.example##.ad-box\n",
                    "e1",
                ),
            ),
            (DEFAULTS[1].0, body("||t.example^\n", "p1")),
            (
                mine,
                body(
                    "blog.example##+js(set, stolen, 1)\nblog.example##.promo\n",
                    "m1",
                ),
            ),
        ]);
        let mut lists = two();
        lists.push(FilterList {
            url: mine.to_owned(),
            enabled: true,
        });
        let report = refresh_all(
            dir.path(),
            &all,
            1,
            &lists,
            Fetch::Due,
            false,
            &BTreeSet::new(),
        )
        .expect("refresh");
        let generation = report.companion.expect("a generation");
        assert_eq!(generation, dir.path().join("companion-1"));
        let manifest: serde_json::Value = serde_json::from_slice(
            &std::fs::read(generation.join("manifest.json")).expect("manifest"),
        )
        .expect("json");
        let entries = manifest["content_scripts"].as_array().expect("entries");
        let scriptlets: Vec<&serde_json::Value> =
            entries.iter().filter(|e| e["world"] == "MAIN").collect();
        assert_eq!(scriptlets.len(), 1, "{entries:?}");
        assert_eq!(
            scriptlets[0]["include_globs"],
            serde_json::json!(["*://*news.example/*", "*://*news.example:*"])
        );
        let js =
            std::fs::read_to_string(generation.join(scriptlets[0]["js"][0].as_str().expect("js")))
                .expect("script");
        assert!(js.contains(r#""news.example":[["adFlag", "1"]]"#), "{js}");
        // FLT-13: the list the user added hides, but its scriptlet runs nothing.
        assert!(
            !js.contains("stolen") && !js.contains("blog.example"),
            "{js}"
        );
        let data: serde_json::Value =
            serde_json::from_slice(&std::fs::read(generation.join("data.json")).expect("data"))
                .expect("json");
        assert_eq!(
            data["keys"]["blog.example"]["s"],
            serde_json::json!([".promo"])
        );
        assert_eq!(
            data["keys"]["news.example"]["s"],
            serde_json::json!([".ad-box"])
        );
        // Nothing changed: no new generation.
        let again = refresh_all(
            dir.path(),
            &all,
            2,
            &lists,
            Fetch::Due,
            false,
            &BTreeSet::new(),
        )
        .expect("again");
        assert_eq!(again.companion, None);
        // A paused host: a new generation leaves it out (FLT-20 relies on this).
        let paused = BTreeSet::from(["news.example".to_owned()]);
        let paused_report =
            refresh_all(dir.path(), &all, 3, &lists, Fetch::Due, false, &paused).expect("paused");
        let next = paused_report.companion.expect("regenerated");
        let manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(next.join("manifest.json")).expect("manifest"))
                .expect("json");
        let excluded = serde_json::json!(["*://news.example/*", "*://*.news.example/*"]);
        for entry in manifest["content_scripts"].as_array().expect("entries") {
            assert_eq!(entry["exclude_matches"], excluded, "{entry}");
        }
    }

    #[test]
    fn flt_15_a_full_check_fetches_the_newest_copy_once_and_keeps_it_when_that_fails() {
        let dir = tempfile::tempdir().expect("tempdir");
        let tag = crate::ubo::tests::TAG;
        let all = Everything::new(tag);
        let report = refresh_all(
            dir.path(),
            &all,
            1,
            &two(),
            Fetch::Due,
            false,
            &BTreeSet::new(),
        )
        .expect("first");
        let json = report.resources.expect("converted");
        assert_eq!(cached_resources(dir.path()).as_ref(), Some(&json));
        assert_eq!(
            crate::ubo::current_copy(dir.path())
                .map(|(t, _)| t)
                .as_deref(),
            Some(tag)
        );
        // The next weekly check finds the same tag: one request for uBlock Origin, no files.
        let again = Everything::new(tag);
        *again.lists.responses.borrow_mut() = BTreeMap::from([
            (DEFAULTS[0].0.to_owned(), Ok(Fetched::NotModified)),
            (DEFAULTS[1].0.to_owned(), Ok(Fetched::NotModified)),
        ]);
        let report = refresh_all(
            dir.path(),
            &again,
            8 * DAY,
            &two(),
            Fetch::Due,
            false,
            &BTreeSet::new(),
        )
        .expect("same");
        assert_eq!(report.resources, None);
        let ubo: Vec<String> = again
            .asked
            .borrow()
            .iter()
            .filter(|u| !u.starts_with("https://easylist.to/"))
            .cloned()
            .collect();
        assert_eq!(ubo, vec![crate::ubo::VERSIONS_URL.to_owned()]);
        // The release list failing keeps the copy and the lists still apply.
        let down = Everything::new(tag);
        *down.versions.borrow_mut() = Err(NetError::Status(503));
        let report = refresh_all(
            dir.path(),
            &down,
            16 * DAY,
            &two(),
            Fetch::All,
            false,
            &BTreeSet::new(),
        )
        .expect("down");
        assert_eq!(report.resources, None);
        assert_eq!(cached_resources(dir.path()), Some(json));
        // Adding a list fetches nothing from uBlock Origin.
        let add = Everything::new("1.99.0");
        refresh_all(
            dir.path(),
            &add,
            16 * DAY,
            &two(),
            Fetch::MissingOnly,
            false,
            &BTreeSet::new(),
        )
        .expect("add");
        assert!(add.asked.borrow().iter().all(|u| !u.contains("uBlock")));
    }

    #[test]
    fn flt_17_flt_18_an_entity_key_carries_only_its_own_rules_not_its_com_hosts() {
        let dir = tempfile::tempdir().expect("tempdir");
        let copy =
            crate::ubo::fetch_copy(dir.path(), &crate::ubo::tests::Cdn::new("1.78.2"), "1.78.2")
                .expect("copy");
        let json = serde_json::to_vec(&crate::ubo::convert(&copy)).expect("json");
        let rules = "example.com##+js(set-constant, onlyCom, true)\nexample.*##+js(set-constant, everyTld, true)\nexample.*##.entity-ad\nexample.com##.com-only\n";
        let mut blocker = AdBlocker::from_default_rules(rules);
        blocker.set_resources(&json).expect("resources");
        let keys = crate::companion::keys([rules]);
        let generic = crate::companion::generic([rules]);
        let code = |url: &str| blocker.host_code(url);
        let library = |name: &str| blocker.scriptlet_library(name);
        let files = crate::companion::files(
            &crate::companion::Input {
                keys: &keys,
                code: &code,
                paused: &BTreeSet::new(),
                generic: &generic,
                library: &library,
            },
            1,
        );
        let js = String::from_utf8_lossy(&files["s/setConstant.js"]).into_owned();
        assert!(js.contains(r#""example.*":[["everyTld", "true"]]"#), "{js}");
        assert!(
            js.contains(r#""example.com":[["everyTld", "true"],["onlyCom", "true"]]"#)
                || js.contains(r#""example.com":[["onlyCom", "true"],["everyTld", "true"]]"#),
            "{js}"
        );
        let data: serde_json::Value = serde_json::from_slice(&files["data.json"]).expect("data");
        assert_eq!(
            data["keys"]["example.*"]["s"],
            serde_json::json!([".entity-ad"])
        );
    }

    #[test]
    fn flt_13_flt_17_a_default_lists_trusted_scriptlet_runs_and_a_user_lists_does_not() {
        let dir = tempfile::tempdir().expect("tempdir");
        let copy =
            crate::ubo::fetch_copy(dir.path(), &crate::ubo::tests::Cdn::new("1.78.2"), "1.78.2")
                .expect("copy");
        let json = serde_json::to_vec(&crate::ubo::convert(&copy)).expect("json");
        let rules =
            "video.example##+js(trusted-set, adSlots)\nvideo.example##+js(set, adFlag, 1)\n";
        let mut default = AdBlocker::from_default_rules(rules);
        default.set_resources(&json).expect("resources");
        let script = default.host_code("https://www.video.example/watch").script;
        assert!(script.contains("trustedSet"), "trusted: {script}");
        assert!(
            script.contains("function safeSelf"),
            "its dependency: {script}"
        );
        assert!(script.contains("setConstant"), "plain: {script}");
        let mut added = AdBlocker::from_rules(rules);
        added.set_resources(&json).expect("resources");
        let script = added.host_code("https://www.video.example/watch").script;
        assert!(
            !script.contains("trustedSet") && !script.contains("setConstant"),
            "{script}"
        );
    }

    #[test]
    fn flt_16_flt_20_a_redirect_rule_with_a_stand_in_answers_with_it_and_others_still_block() {
        let dir = tempfile::tempdir().expect("tempdir");
        let copy =
            crate::ubo::fetch_copy(dir.path(), &crate::ubo::tests::Cdn::new("1.78.2"), "1.78.2")
                .expect("copy");
        let json = serde_json::to_vec(&crate::ubo::convert(&copy)).expect("json");
        let mut blocker = AdBlocker::from_rules(
            "||ads.example^$script,redirect=googlesyndication_adsbygoogle.js\n||gone.example^$script,redirect=missing.js\n||t.example^\n",
        );
        let page = Source::Document(PAGE);
        assert_eq!(
            blocker.check("https://ads.example/adsbygoogle.js", page.clone(), "script"),
            Verdict::Block,
            "no copy: blocked"
        );
        blocker.set_resources(&json).expect("resources");
        let Verdict::StandIn { mime, body } =
            blocker.check("https://ads.example/adsbygoogle.js", page.clone(), "script")
        else {
            panic!("no stand-in");
        };
        assert_eq!(mime, "application/javascript");
        assert_eq!(body, b"window.adsbygoogle = { loaded: true, push() {} };\n");
        assert_eq!(
            blocker.check("https://t.example/x.js", page.clone(), "script"),
            Verdict::Block
        );
        assert_eq!(
            blocker.check("https://news.example/app.js", page.clone(), "script"),
            Verdict::Allow
        );
        // Resources outlive an engine reload.
        let rebuilt = build(&[(
            "||ads.example^$script,redirect=noopjs\n".to_owned(),
            Format::Adblock,
        )])
        .serialize();
        blocker.load(&rebuilt).expect("load");
        assert!(
            matches!(
                blocker.check("https://ads.example/a.js", page.clone(), "script"),
                Verdict::StandIn { .. }
            ),
            "the alias noopjs names noop.js"
        );
        // A paused host gets no stand-in either (FLT-20).
        blocker.set_paused(&BTreeSet::from(["news.example".to_owned()]));
        assert_eq!(
            blocker.check("https://ads.example/a.js", page, "script"),
            Verdict::Allow
        );
    }

    #[test]
    fn flt_01_each_list_has_its_own_hashed_cache_file() {
        let a = list_file("https://lists.example/a.txt");
        assert_ne!(a, list_file("https://lists.example/b.txt"));
        assert!(
            a.starts_with("list-") && a.ends_with(".txt") && a.len() == "list-".len() + 16 + 4,
            "{a}"
        );
        assert_eq!(a, list_file("https://lists.example/a.txt"));
    }
}

#[cfg(test)]
mod controller_tests {
    use super::*;
    use crate::fakes::Rig;
    use crate::{Action, AppEvent, Browser, EngineEvent, JobResult, ViewId};

    const RULES: &str = "||ads.example^\nnews.example##.ad-banner\n";

    fn started() -> (Browser, Rig, ViewId) {
        let mut rig = Rig::default();
        let mut browser = Browser::new();
        browser.start(&mut rig.ports());
        let view = *rig.engine.views.keys().next().expect("view");
        (browser, rig, view)
    }

    fn engine_bytes() -> Vec<u8> {
        build(&[(RULES.to_owned(), Format::Adblock)]).serialize()
    }

    fn visit(browser: &mut Browser, rig: &mut Rig, view: ViewId, url: &str) {
        browser.handle(
            AppEvent::Action(Action::Submit(url.to_owned())),
            &mut rig.ports(),
        );
        browser.handle(
            AppEvent::Engine(view, EngineEvent::UrlChanged(url.to_owned())),
            &mut rig.ports(),
        );
        browser.handle(
            AppEvent::Engine(view, EngineEvent::LoadFinished { ok: true }),
            &mut rig.ports(),
        );
    }

    #[test]
    fn adb_05_a_cached_engine_loads_at_startup_without_a_job() {
        let (mut browser, mut rig, _) = started();
        browser.start_adblock(Some(engine_bytes()), false, &mut rig.ports());
        assert!(browser.blocker().borrow().is_loaded());
        assert!(rig.jobs.filter_lists.is_empty());
    }

    #[test]
    fn adb_05_a_cached_engine_that_fails_to_load_is_rebuilt() {
        let (mut browser, mut rig, _) = started();
        browser.start_adblock(Some(b"broken".to_vec()), false, &mut rig.ports());
        assert_eq!(rig.jobs.filter_lists, vec![(Fetch::MissingOnly, true)]);
    }

    #[test]
    fn adb_03_adb_04_no_engine_or_due_lists_start_a_background_download() {
        let (mut browser, mut rig, _) = started();
        browser.start_adblock(None, true, &mut rig.ports());
        assert_eq!(rig.jobs.filter_lists, vec![(Fetch::Due, true)]);
        let (mut browser, mut rig, _) = started();
        browser.start_adblock(Some(engine_bytes()), true, &mut rig.ports());
        assert_eq!(
            rig.jobs.filter_lists,
            vec![(Fetch::Due, false)],
            "the cached engine serves meanwhile"
        );
        let job = JobResult::FilterEngine(Ok(Report {
            engine: Some(engine_bytes()),
            rows: vec![],
            engine_bytes: 0,
            fetched_at: 1,
            resources: None,
            companion: None,
        }));
        browser.handle(AppEvent::Job(job), &mut rig.ports());
        assert!(browser.blocker().borrow().is_loaded());
    }

    #[test]
    fn adb_06_a_failed_refresh_says_so_only_when_there_is_no_engine() {
        let (mut browser, mut rig, _) = started();
        browser.start_adblock(Some(engine_bytes()), true, &mut rig.ports());
        browser.handle(
            AppEvent::Job(JobResult::FilterEngine(Err("offline".into()))),
            &mut rig.ports(),
        );
        assert_eq!(rig.shell.status, "");
        assert!(
            browser.blocker().borrow().is_loaded(),
            "the cached engine stays in use"
        );
        let (mut browser, mut rig, _) = started();
        browser.start_adblock(None, true, &mut rig.ports());
        browser.handle(
            AppEvent::Job(JobResult::FilterEngine(Err("offline".into()))),
            &mut rig.ports(),
        );
        assert_eq!(rig.shell.status, "Ad blocker: filter lists unavailable");
    }

    #[test]
    fn adb_02_flt_19_hiding_comes_from_the_companion_and_a_load_evaluates_nothing() {
        let (mut browser, mut rig, view) = started();
        browser.start_adblock(Some(engine_bytes()), false, &mut rig.ports());
        let before = rig.engine.view(view).evals.len();
        visit(&mut browser, &mut rig, view, "https://news.example/a");
        assert_eq!(
            rig.engine.view(view).evals.len(),
            before,
            "no script is evaluated in a web page"
        );
        // A refresh that wrote a generation installs it under the companion's ID.
        let dir = tempfile::tempdir().expect("tempdir");
        let generation = dir.path().join("companion-1");
        std::fs::create_dir_all(&generation).expect("dir");
        browser.start_adblock(None, true, &mut rig.ports());
        browser.handle(
            AppEvent::Job(JobResult::FilterEngine(Ok(Report {
                engine: Some(engine_bytes()),
                rows: vec![],
                engine_bytes: 1,
                fetched_at: 1,
                resources: None,
                companion: Some(generation.clone()),
            }))),
            &mut rig.ports(),
        );
        let id = crate::companion::id();
        assert_eq!(
            rig.profile.calls.last().map(String::as_str),
            Some(format!("add {id} {}", generation.display()).as_str())
        );
    }

    #[test]
    fn flt_17_a_taken_generation_replaces_the_old_and_a_refused_one_puts_it_back() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (old, new, bad) = (
            dir.path().join("companion-1"),
            dir.path().join("companion-2"),
            dir.path().join("companion-3"),
        );
        for d in [&old, &new, &bad] {
            std::fs::create_dir_all(d).expect("dir");
        }
        let id = crate::companion::id();
        let (mut browser, mut rig, _) = started();
        browser.set_companion(Some(old.clone()));
        let job = |path: &Path| {
            JobResult::FilterEngine(Ok(Report {
                engine: None,
                rows: vec![],
                engine_bytes: 1,
                fetched_at: 1,
                resources: None,
                companion: Some(path.to_path_buf()),
            }))
        };
        browser.start_adblock(Some(engine_bytes()), true, &mut rig.ports());
        browser.handle(AppEvent::Job(job(&new)), &mut rig.ports());
        browser.handle(
            AppEvent::Job(JobResult::Added {
                id: id.clone(),
                result: Ok(()),
            }),
            &mut rig.ports(),
        );
        assert!(!old.exists(), "the replaced generation is deleted");
        assert!(new.exists());
        browser.handle(AppEvent::Job(job(&bad)), &mut rig.ports());
        browser.handle(
            AppEvent::Job(JobResult::Added {
                id: id.clone(),
                result: Err("bad manifest".into()),
            }),
            &mut rig.ports(),
        );
        assert!(!bad.exists(), "the refused generation is deleted");
        assert_eq!(rig.shell.status, crate::companion::NOT_UPDATED);
        assert_eq!(
            rig.profile.calls.last().map(String::as_str),
            Some(format!("add {id} {}", new.display()).as_str()),
            "the previous generation is put back"
        );
    }

    #[test]
    fn flt_17_a_companion_from_an_earlier_build_is_written_again_for_the_paused_hosts() {
        let (mut browser, mut rig, _) = started();
        let mut settings = browser.settings().clone();
        settings.paused_hosts.insert("news.example".into());
        browser.set_settings(settings);
        browser.companion_outdated(&mut rig.ports());
        assert_eq!(
            rig.jobs.companions,
            [BTreeSet::from(["news.example".to_owned()])]
        );
    }

    #[test]
    fn flt_17_a_profile_without_the_companion_gets_it_back_on_the_first_listing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let current = dir.path().join("companion-4");
        std::fs::create_dir_all(&current).expect("dir");
        let (mut browser, mut rig, _) = started();
        browser.set_companion(Some(current.clone()));
        browser.handle(AppEvent::Job(JobResult::Listed(vec![])), &mut rig.ports());
        let id = crate::companion::id();
        assert!(
            rig.profile
                .calls
                .contains(&format!("add {id} {}", current.display()))
        );
        let calls = rig.profile.calls.len();
        browser.handle(AppEvent::Job(JobResult::Listed(vec![])), &mut rig.ports());
        assert_eq!(rig.profile.calls.len(), calls, "only on the first listing");
    }

    #[test]
    fn adb_08_adb_09_the_shield_pauses_and_resumes_the_host_and_reloads() {
        let (mut browser, mut rig, view) = started();
        browser.start_adblock(Some(engine_bytes()), false, &mut rig.ports());
        visit(&mut browser, &mut rig, view, "https://news.example/a");
        assert_eq!(rig.shell.shield, Some(true));
        let page = Source::Document("https://news.example/a");
        assert!(browser.blocker().borrow().should_block(
            "https://ads.example/x.js",
            page.clone(),
            "script"
        ));
        let loads = rig.engine.view(view).loads.len();
        let dir = tempfile::tempdir().expect("tempdir");
        let id = crate::companion::id();
        // The companion is regenerated without the host; the tab reloads once it is in.
        let regenerated = |browser: &mut Browser, rig: &mut Rig, n: u32| {
            let generation = dir.path().join(format!("companion-{n}"));
            std::fs::create_dir_all(&generation).expect("dir");
            browser.handle(
                AppEvent::Job(JobResult::Companion(Ok(generation.clone()))),
                &mut rig.ports(),
            );
            assert_eq!(
                rig.profile.calls.last().map(String::as_str),
                Some(format!("add {id} {}", generation.display()).as_str())
            );
            browser.handle(
                AppEvent::Job(JobResult::Added {
                    id: id.clone(),
                    result: Ok(()),
                }),
                &mut rig.ports(),
            );
        };
        browser.pause_from_widget(&mut rig.ports());
        assert_eq!(rig.shell.shield, Some(false));
        assert!(!browser.blocker().borrow().should_block(
            "https://ads.example/x.js",
            page.clone(),
            "script"
        ));
        assert_eq!(
            rig.jobs.companions.last(),
            Some(&BTreeSet::from(["news.example".to_owned()])),
            "FLT-20: regenerated without the paused host"
        );
        assert_eq!(
            rig.engine.view(view).loads.len(),
            loads,
            "not before it is in"
        );
        regenerated(&mut browser, &mut rig, 1);
        assert_eq!(rig.engine.view(view).loads.len(), loads + 1, "reloaded");
        let evals = rig.engine.view(view).evals.len();
        browser.handle(
            AppEvent::Engine(view, EngineEvent::LoadFinished { ok: true }),
            &mut rig.ports(),
        );
        assert_eq!(
            rig.engine.view(view).evals.len(),
            evals,
            "no hiding while paused"
        );
        browser.pause_from_widget(&mut rig.ports());
        assert_eq!(rig.shell.shield, Some(true));
        assert!(browser.blocker().borrow().should_block(
            "https://ads.example/x.js",
            page,
            "script"
        ));
        assert_eq!(rig.jobs.companions.last(), Some(&BTreeSet::new()));
        regenerated(&mut browser, &mut rig, 2);
        assert_eq!(rig.engine.view(view).loads.len(), loads + 2);
    }

    #[test]
    fn flt_20_the_tab_reloads_even_when_the_companion_cannot_be_regenerated() {
        let (mut browser, mut rig, view) = started();
        browser.start_adblock(Some(engine_bytes()), false, &mut rig.ports());
        visit(&mut browser, &mut rig, view, "https://news.example/a");
        let loads = rig.engine.view(view).loads.len();
        browser.pause_from_widget(&mut rig.ports());
        browser.handle(
            AppEvent::Job(JobResult::Companion(Err("disk full".into()))),
            &mut rig.ports(),
        );
        assert_eq!(rig.engine.view(view).loads.len(), loads + 1);
        // Two quick toggles: one reload, after the job that covers both.
        browser.pause_from_widget(&mut rig.ports());
        browser.pause_from_widget(&mut rig.ports());
        assert_eq!(
            rig.jobs.companions.len(),
            2,
            "the second waits for the first"
        );
        browser.handle(
            AppEvent::Job(JobResult::Companion(Err("disk full".into()))),
            &mut rig.ports(),
        );
        assert_eq!(rig.jobs.companions.len(), 3, "the queued one starts");
        assert_eq!(rig.engine.view(view).loads.len(), loads + 1);
        browser.handle(
            AppEvent::Job(JobResult::Companion(Err("disk full".into()))),
            &mut rig.ports(),
        );
        assert_eq!(rig.engine.view(view).loads.len(), loads + 2);
    }

    #[test]
    fn adb_08_the_shield_is_disabled_on_pages_off_the_web() {
        let (mut browser, mut rig, _) = started();
        browser.handle(
            AppEvent::Action(Action::OpenPage(crate::internal::Page::History)),
            &mut rig.ports(),
        );
        assert_eq!(rig.shell.shield, None);
        let tabs = rig.engine.views.len();
        browser.handle(AppEvent::Action(Action::ToggleShield), &mut rig.ports());
        assert_eq!(rig.engine.views.len(), tabs);
        assert_eq!(browser.widget(), None, "no widget opens off the web");
    }

    #[test]
    fn adb_10_paused_hosts_are_saved_and_restored() {
        let (mut browser, mut rig, view) = started();
        browser.start_adblock(Some(engine_bytes()), false, &mut rig.ports());
        visit(&mut browser, &mut rig, view, "https://news.example/a");
        browser.pause_from_widget(&mut rig.ports());
        let saved = rig.storage.json(crate::browser::StoreId::Settings.file());
        assert_eq!(saved["paused_hosts"], serde_json::json!(["news.example"]));
        // A restart: the settings file is loaded again.
        let settings: crate::settings::Settings = serde_json::from_value(saved).expect("settings");
        let (mut next, mut rig2, view2) = started();
        next.set_settings(settings);
        next.start_adblock(Some(engine_bytes()), false, &mut rig2.ports());
        visit(&mut next, &mut rig2, view2, "https://news.example/b");
        assert_eq!(rig2.shell.shield, Some(false));
        let page = Source::Document("https://news.example/b");
        assert!(
            !next
                .blocker()
                .borrow()
                .should_block("https://ads.example/x.js", page, "script")
        );
    }

    #[test]
    fn priv_01_browsing_starts_no_download_other_than_lists_and_user_installs() {
        let (mut browser, mut rig, view) = started();
        for url in [
            "https://news.example/a",
            "https://chromewebstore.google.com/detail/x/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ] {
            visit(&mut browser, &mut rig, view, url);
        }
        for action in [
            Action::NewTab,
            Action::ToggleBookmark,
            Action::OpenExtensionsMenu,
            Action::ToggleShield,
            Action::Reload,
        ] {
            browser.handle(AppEvent::Action(action), &mut rig.ports());
        }
        browser.handle(
            AppEvent::Action(Action::OpenPage(crate::internal::Page::Extensions)),
            &mut rig.ports(),
        );
        browser.handle(AppEvent::Tick, &mut rig.ports());
        assert!(
            rig.jobs.installs.is_empty(),
            "no install without the user asking"
        );
        assert!(
            rig.jobs.filter_lists.is_empty(),
            "lists are fetched only by start_adblock"
        );
        // The two the user and the start-up ask for.
        browser.start_adblock(None, true, &mut rig.ports());
        browser.install("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", &mut rig.ports());
        assert_eq!(rig.jobs.filter_lists.len(), 1);
        assert_eq!(rig.jobs.installs.len(), 1);
    }
}
