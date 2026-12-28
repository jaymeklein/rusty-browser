# Configurable Filter Lists Design

**Spec**: `.specs/features/filter-lists/spec.md`
**Status**: Approved
**Reviewed**: review.md

---

## Architecture Overview

Two parts. First, generalize what browser-mvp S9 built. The fixed `LISTS` constant becomes a list set the user owns, stored in `Settings`. `adblock::refresh` already downloads with ETags, caches the text, builds the engine on a worker and caches the serialized engine. It now takes the set as an argument, handles each list on its own, and returns a status row per list. The settings page gets a "Filter lists" section that talks to the controller over the existing origin-gated IPC.

Second, the undetectable layer (FLT-15..21). The same worker also keeps a copy of uBlock Origin's resources and converts them into adblock-rust `Resource`s. Network blocking answers stand-in redirects with the resource. Everything that has to run inside pages (scriptlets, site-specific and generic hiding) is written by the worker as a generated MV3 extension, the *companion*, and installed into the profile. Spikes ruled out the two alternatives. A script added in `NavigationStarting` lands one navigation late, and one bootstrap in every document costs about 5 MB per tab (spec, External behavior). Chromium matches content scripts per URL before any page script runs, injects nothing into other pages, and keeps content-script CSS out of `document.styleSheets`.

```mermaid
graph TD
    P[rusty://settings Filter lists] -- IPC command --> B[Browser controller]
    B -- saves set --> S[Settings store settings.json]
    B -- Jobs::filter_lists set, mode --> J[filter-list worker]
    J -- per list: fetch with ETag --> D[UreqDownloader]
    J -- detect format, build, serialize --> E[engine.dat + lists.json]
    J -- JobResult::FilterEngine report --> B
    B -- load --> A[AdBlocker]
    B -- private bytes --> M[Shell::private_bytes]
    B -- Reply::FilterLists --> P
    J -- fetch at release tag --> U[uBO copy adblock/ubo/TAG]
    U -- convert --> R[resources.json]
    J -- generate --> C[companion extension adblock/companion]
    B -- ProfileOps::add --> W[WebView2 profile]
    W -- content scripts, CSS --> Pages
```

---

## Code Reuse Analysis

### Existing Components to Leverage

| Component | Location | How to Use |
| --- | --- | --- |
| `adblock::refresh`, `ListsState`, `cached_engine`, `due` | `browser-core/src/adblock.rs` | Extend: take the list set; per-list state and failures |
| `Downloader::fetch` with ETag and size limit | `browser-core/src/install.rs`, `rusty-browser/src/net.rs` | Unchanged; one call per enabled list |
| `Settings` and its store (atomic write, quarantine, failed-save retry) | `browser-core/src/settings.rs`, `store.rs` | Add the list set (FLT-12 inherits DATA-01 and DATA-04) |
| `AdBlocker::cosmetic_css` | `adblock.rs` | Add the selector filter (FLT-13) |
| Settings page and IPC | `pages/settings.{html,js}`, `ipc.rs`, `browser.rs` | New section; new commands and one reply |
| `to_extension_pages` | `browser.rs` | Generalize to `to_pages(Page, reply)` so worker results reach open settings pages |
| `WorkerJobs::filter_lists` | `rusty-browser/src/jobs.rs` | Pass the set and mode through; run the refresh, and `WorkerJobs::companion` its generation, in a helper process (`helper.rs`) |
| Ad-block helper | `rusty-browser/src/helper.rs` | The browser executable started with `--adblock-helper` reads one job as JSON on stdin, runs `refresh_all` or `generate_companion`, saves to disk as before, answers on stdout without the engine or resource bytes and exits. Measured 2026-12-27 with the seven defaults: a shell that built in-process held 46.7 MB after the build (heap the allocator keeps), one with the helper 24.4 MB; the shell reads `engine.dat` and `resources.json` back from disk |

### Integration Points

| System | Integration Method |
| --- | --- |
| `Settings` JSON | New field `filter_lists: Option<Vec<FilterList>>`, `#[serde(default)]`; `None` means "never saved": the defaults (FLT-02) |
| `lists.json` | Replaces the flat `etags` map with per-URL `ListCache`; a file from browser-mvp lacks `lists` and is treated as empty, so the first start downloads once into the new names |
| `ENGINE_VERSION` | Bumped (format change), plus `engine_lists` in `lists.json`: the enabled URLs the cached engine was built from. A cached engine whose set differs from the enabled set is rebuilt at startup |

---

## Components

### List set (settings.rs)

- **Purpose**: The user's lists and their on/off state, defaults included.
- **Location**: `browser-core/src/settings.rs`, `browser-core/src/filters.rs` (new)
- **Interfaces**:
  - `struct FilterList { url: String, enabled: bool }`
  - `filters::DEFAULTS: [(&str /*url*/, &str /*title*/); 6]` - EasyList, EasyPrivacy, HaGeZi Multi PRO, uBlock filters, uBlock filters - Quick fixes, uBlock filters - Unbreak, with the URLs of FLT-02
  - `Settings::filter_lists(&self) -> Vec<FilterList>` - the saved set with every default present (a default missing from a saved set is added, enabled: defaults cannot be removed, FLT-02)
  - `Settings::add_list(&mut self, input: &str) -> Result<String, &'static str>` - trims; `http`/`https` only via `url::Url::parse`; duplicate check by the parsed URL's string; returns the URL (FLT-03)
  - `Settings::set_list_enabled(&mut self, url, bool) -> bool`, `Settings::remove_list(&mut self, url) -> bool` - remove refuses a default (FLT-07)
- **Reuses**: the Settings store and its `dirty`/`flush` path

### Format detection (filters.rs)

- **Purpose**: Turn a list's text into what the engine reads (FLT-05).
- **Interfaces**:
  - `enum Format { Adblock, Hosts }`
  - `detect(text: &str) -> Format` - rule lines are those not blank and not starting with `!`, `#` or `[`. Hosts when at least 90% of them match `^(?:(?:0\.0\.0\.0|127\.0\.0\.1|::1?)\s+)?(?:\*\.)?[A-Za-z0-9_-]+(?:\.[A-Za-z0-9_-]+)+\.?\s*(?:#.*)?$` (written as a hand parser, with no regex dependency). An empty list is Adblock.
  - `prepare(text: &str, format: Format) -> String` - for Hosts, rewrites a leading `*.` to nothing on each line; Adblock text is unchanged.
  - `title(text, url) -> String` - the `! Title:` line, else the URL's host (FLT-01).
  - `rule_count(text, format) -> usize` - rule lines as defined above, minus Hosts lines naming `localhost`, `localhost.localdomain`, `local`, `broadcasthost`, `ip6-*` or `0.0.0.0` (the names a hosts file maps to itself).
- **Reuses**: `ParseOptions { format: FilterFormat::Hosts | Standard, .. }`

### Refresh (adblock.rs)

- **Purpose**: Bring each list's cache and the engine up to date, one list at a time (FLT-04, FLT-08..10).
- **Interfaces**:
  - `enum Fetch { Due, All, MissingOnly }` - `Due` = all enabled lists when the last check is 7 days old or more, else only the missing ones; `All` = "Update now"; `MissingOnly` = after an add, switch or remove
  - `refresh(dir, dl, now_ms, lists: &[FilterList], fetch: Fetch, rebuild: bool) -> Result<Report, String>`
  - `struct Report { engine: Option<Vec<u8>>, resources: Option<Vec<u8>>, companion: Option<PathBuf>, rows: Vec<ListStatus>, engine_bytes: u64 }` - `companion` is the newly generated `companion-<n>` folder, when one was generated
  - `refresh` takes `paused: &BTreeSet<String>` for the companion's `exclude_matches`; `Jobs::filter_lists(lists, fetch, rebuild, paused)` passes it, and `Jobs::companion(paused)` regenerates the companion from the cached engine and resources without downloading
  - `struct ListStatus { url, title, enabled, default: bool, rules: Option<usize>, updated_at: i64, error: Option<String> }`
  - `ListCache { file, etag, title, rules, format, updated_at, error }` in `lists.json`, keyed by URL; `file` is `list-<first 16 hex of SHA-256(url)>.txt` (`sha2` is already a dependency of `crx`)
- **Behavior**:
  - Each enabled list is fetched on its own. A failure sets that list's `error` ("Download failed: HTTP 404", "Download failed: list larger than 16 MiB", "Download failed: <ureq error>") and leaves its file alone; a success writes the file atomically, then clears the error and sets `updated_at` (FLT-08, FLT-09).
  - The engine is built from the cached text of every enabled list that has a file, with each list's detected format. An enabled list with no file is left out of the build (FLT-08). It is rebuilt when any list changed, when the enabled set differs from `engine_lists`, when `rebuild` is set, or when the version differs.
  - Files of lists no longer in the set are deleted, with their `ListCache` entries (FLT-07).
  - With no enabled list that has a file, the engine is the empty engine, and blocking does nothing; `UNAVAILABLE` shows only when lists are enabled and none has a copy.
  - The function returns `Err` only for a local I/O failure (the disk); a network failure is never an `Err` (N4).
  - `fetched_at` is set after a `Due` that fetched everything, or after `All` (FLT-10).
- **Reuses**: `Downloader`, `store::atomic_write`, `store::load_json`, `build`

### Controller (browser.rs)

- **Purpose**: Wire commands, the job and replies.
- **Interfaces**:
  - New commands: `ListFilters`, `AddFilterList { url }`, `SetFilterListEnabled { url, enabled }`, `RemoveFilterList { url }`, `UpdateFilterLists`
  - `Reply::FilterLists { rows: Vec<ListStatus>, engine_mb: String, warning: Option<String>, error: Option<String>, updating: bool }`
  - One refresh at a time: while a job runs, a further change sets `queued: Option<Fetch>` (the stronger of the queued modes wins, `All` over `MissingOnly`); when `FilterEngine` arrives, a queued refresh starts with the current set. Two workers never write the same folder.
  - On `FilterEngine(Ok(report))`: load the engine if present, store `rows` and `engine_bytes`, then read `out.shell.private_bytes()`; over 30 MiB sets the FLT-11 warning, shown in the status bar and on settings pages; otherwise it clears that warning.
  - `start_adblock` uses the list set from Settings and `Fetch::Due`. On `AppEvent::Tick`, at most once an hour and only when no refresh is running, the controller checks `adblock::due` and starts `Fetch::Due` (FLT-10 for a browser left open past 7 days).
- **Reuses**: `dirty`/`flush`, `to_pages`

### Memory reading (ports.rs, win/mod.rs)

- **Purpose**: FLT-11's M.
- **Interfaces**: `Shell::private_bytes(&self) -> u64` - the Windows shell reads `PROCESS_MEMORY_COUNTERS_EX.PrivateUsage` with `GetProcessMemoryInfo` for the current process (the same counter as browser-mvp C1's `PrivateMemorySize64`); `FakeShell` returns a settable value.
- **Text**: N = `engine_bytes` in MB, one decimal (the serialized size, which the 2026-12-27 probe put within 1.4 MB of the memory the engine adds); M = private bytes in MB, one decimal.

### Settings page

- **Purpose**: The "Filter lists" section (FLT-01, FLT-03, FLT-06, FLT-07, FLT-10, FLT-11).
- **Location**: `rusty-browser/pages/settings.{html,js}`, `rusty.css`
- **Contents**: a table (title, URL, rules, last update or "Never", the error in the row in `.error` style, a switch, and Remove on non-default rows); "Filter engine: N MB"; the warning; "Add list URL" form with its error; "Update now", disabled while `updating`. Text goes in with `textContent` only (browser-mvp SEC-02's CSP forbids inline script; nothing from a list is parsed as HTML).

### Selector filter (adblock.rs)

- **Purpose**: N3 / FLT-13.
- **Interfaces**: `safe_selector(s: &str) -> bool` - false when `s` contains `{`, `}`, `;`, `@`, `\`, `"`, `'`, or (case-insensitive) `url(` or `image-set(`. The companion generator keeps only safe selectors. `procedural_actions` are never read; `injected_script` is read only for the companion's scriptlet files, where the permission mask has already dropped user lists' scriptlets; from network matching only the block decision and `redirect` are used, so `$removeparam` and `$csp` have no effect.

---

### uBlock Origin copy (ubo.rs, new)

- **Purpose**: FLT-15, N6.
- **Location**: `browser-core/src/ubo.rs`
- **Interfaces**:
  - `newest_release(versions_json: &str) -> Option<String>` - the first entry of `versions[].version` that is digits and dots only
  - `fetch_copy(dir, dl, tag) -> Result<(), String>` - downloads `src/js/resources/scriptlets.js`, then every module it or another module imports (`import './x.js'` and `from './x.js'`, followed to a fixed point), `src/js/redirect-resources.js`, and every stand-in its `Map` names, from `https://cdn.jsdelivr.net/gh/gorhill/uBlock@<tag>/`, into `adblock/ubo/.staging-<tag>`; renamed to `adblock/ubo/<tag>` only when every file arrived (each under 4 MiB, 16 MiB in all); older tags then deleted. Any failure removes the staging folder and keeps the previous copy
  - `convert(copy_dir) -> Vec<Resource>` - column-0 `function`/`export function`/`async function` blocks by identifier; declarations from `registerScriptlet(IDENT, {...})` and `builtinScriptlets.push({... fn: IDENT ...})`, reading `name`, `aliases`, `dependencies` (identifiers mapped to declared names) and `requiresTrust`; `*.fn` names become `fn/javascript`, others `application/javascript`; every scriptlet resource gets `permission = DEFAULT_LISTS` (bit 0), and `requiresTrust` ones `DEFAULT_LISTS | TRUSTED` with no list ever given `TRUSTED`; stand-ins via adblock's `assemble_web_accessible_resources` (crate feature `resource-assembler`) with default permission
  - The converted set is written to `adblock/resources.json`. Resources are not part of `engine.dat`, so `AdBlocker::load(engine: &[u8], resources: Option<&[u8]>)` deserializes the engine, then calls `use_resources` with the parsed set. `Report` carries `resources: Option<Vec<u8>>` (present when converted this run), and `app.rs` passes `adblock::cached_resources(dir)` to `start_adblock` with the cached engine, so stand-ins work from the first page after a restart (FLT-16)
- **Check**: the tag lookup runs at most once per weekly check; a 404 or parse failure on it keeps the current copy.

### Permissions (filters.rs)

- `ParseOptions { permissions: DEFAULT_LISTS, .. }` for the six default lists, `PermissionMask::default()` for lists the user adds, so the engine itself refuses their scriptlets (FLT-13). The 2026-12-27 spike confirmed a user-list `+js()` injects nothing.

### Stand-ins (engine/mod.rs)

- In the existing `WebResourceRequested` handler: when `check_network_request` gives `redirect: Some(data_url)`, decode the base64 body and MIME, and answer with `CreateWebResourceResponse(stream, 200, "OK", "Content-Type: <mime>")` instead of the `BLOCKED_URI` rewrite (FLT-16). Other blocked requests keep ADB-01's network error.
- `AdBlocker::check(url, source, type) -> Verdict { Allow, Block, StandIn { mime, body } }` replaces `should_block`.

### Companion extension (companion.rs, new)

- **Purpose**: FLT-17, FLT-18, FLT-19, FLT-20.
- **Location**: `browser-core/src/companion.rs` (pure: text in, files out), written by the filter-list worker to `adblock/companion`, installed by the controller with `ProfileOps::add`.
- **Identity**: a fixed RSA public key built into the browser (`companion::PUBLIC_KEY`) goes in the manifest `key`; its ID comes from `ExtensionId::from_public_key`. An unpacked extension is never signed, so no private key exists. Name "Rusty ad blocker", permission `scripting`, host permission `<all_urls>`, a service worker, no UI.
- **Why not one entry per host** (measured 2026-12-27 with the six default lists, five tabs on five sites, WebView2 process tree): Chromium hands every content-script entry and injected stylesheet to every renderer, and site isolation gives each site its own renderer. One entry per host (10,979 entries, 31 MB) took 58 s to install, 5.2 s per navigation and +175% memory. The 27 generic stylesheets alone cost +37% memory and +47 ms per navigation. Host match patterns also become host permissions: 3,300 of them cost 3 s at install and about +30 MB. The built design below installs in about 50 ms and adds about 5 ms per navigation.
- **Files**:
  - Keys: the enabled lists' cosmetic lines (`##`, `#@#`, `##+js(`, `#@#+js(`) name host keys. Comma lists are split, and a `~host` negation becomes a key of its own. A key is a hostname or an entity (`name.*`, looked up as `name.com`). Each key's answer comes from `url_cosmetic_resources("https://<key>/")`, which folds in every parent label's rules and every exception for the key, so it is complete for that host.
  - Hiding (FLT-18, ADB-02): `cs.js` runs in the extension's isolated world on every page and frame (`<all_urls>`, `document_start`, `all_frames`, `match_origin_as_fallback`), so the page cannot see it. It reports the class and id names of elements as they appear (a `MutationObserver`) to `sw.js`. The worker loads `data.json` once per start and inserts the matching rules with `chrome.scripting.insertCSS({origin: 'USER'})`; a user stylesheet is not in `document.styleSheets` (FLT-19). `data.json` holds generic selectors keyed by their leading class (`cls`) or id (`ids`), the 58 others (`misc`, sent with the first message), and per key `s` (site selectors, minus generic ones), `x` (generic selectors the key excepts with `#@#` or `~host##`) and `g` (generichide). The worker uses the most specific key: the longest host suffix, then an entity. A key below one with a record keeps its own record, empty if need be, because its answer is already complete.
  - Generic selectors: every host-less `##sel` line of an enabled list that plain CSS can express (no uBO procedural operator), minus host-less `#@#sel`, filtered by `safe_selector`. Generichide candidates come from `@@||host^$generichide` (`$ghide`, `$elemhide`, `$ehide`) and their `domain=` hosts, confirmed by the engine's answer for the host.
  - Scriptlets (FLT-17): the engine's `injected_script` for each key is read back into calls (`calls`). One file per scriptlet function, `s/<function>.js`, holds the function after its dependencies (`AdBlocker::scriptlet_library`) and a table from key to argument lists; a key below a caller that does not call it has an empty list, so the lookup stops there. The file finds the page's host from `self.origin`, so `about:blank` frames get their creator's host, and runs the calls in one function, leaving no global (FLT-19). Entries: `world: "MAIN"`, `document_start`, `all_frames`, `match_origin_as_fallback`, `matches: ["<all_urls>"]` restricted by `include_globs` (`*://*host/*` and `*://*host:*`, which also see ports); a glob that matches a look-alike host finds nothing in the table. Entity callers get a second entry with `*://name.*/*` globs that leaves out the host callers it covers, so the file runs once.
  - Paused hosts (ADB-08) are in the `exclude_matches` of every entry (FLT-20).
- **Build and swap**: each generation is written to `adblock/companion.staging`, then renamed to `adblock/companion-<n>` (n increasing). The controller adds that folder with `ProfileOps::add`, which replaces the loaded companion. On `Added(Ok)` for the companion's ID, the previous `companion-<k>` folder is deleted. On `Added(Err)`, the previous folder is added back, the error is logged and the status bar shows "Ad blocker: page protection could not be updated". Generation that fails partway deletes the staging folder and changes nothing.
- **Routing**: `JobResult::Added` with the companion's ID is handled before `Extensions::added`, in a `Companion` state with `{ current: Option<PathBuf>, pending: Option<PathBuf>, reload: Option<ViewId> }`. The folder is outside `Extensions\`, so `Extensions::installed()` and the first-listing re-add never see it, and `installed()` also filters its ID (FLT-21).
- **Shield toggle (FLT-20)**: `toggle_shield` saves the paused host, then starts `Jobs::companion(paused)` (regenerate only, no download) and records the active tab in `reload`. It no longer reloads at once. When `Added(Ok)` arrives, it reloads that view. Network blocking applies the pause immediately, as before.
- **Removed**: the `LoadFinished` `inject_script` path and `<style id="rusty-adblock">` (FLT-19).

## Must never

| # | Mechanism |
| --- | --- |
| N1 | The filter-list worker calls `Downloader::fetch` only with URLs from the `lists` argument (the controller passes only `Settings::filter_lists()` enabled entries), plus `ubo::fetch_copy`'s fixed set: `data.jsdelivr.com/v1/packages/gh/gorhill/uBlock` and `cdn.jsdelivr.net/gh/gorhill/uBlock@<tag>/src/js/resources/*`, `src/js/redirect-resources.js` and `src/web_accessible_resources/*`. `UreqDownloader` stays the only HTTP client, built without ureq's `cookies` feature (browser-mvp PRIV-02 test: no `Cookie` header). FLT-14's test serves two lists from a local server and asserts the exact paths requested. |
| N2 | The set lives in `Settings`, written by `store::atomic_write` with quarantine and the DATA-04 retry; a crash leaves the old or the new file, never a torn one (FLT-12). |
| N3 | `safe_selector` gates every selector written into the companion's `data.json`, site-specific and generic alike, before the worker inserts it as a stylesheet. Scriptlet files come only from `injected_script`, and the engine leaves out user lists' scriptlets because their rules carry no `DEFAULT_LISTS` permission (FLT-13). The browser evaluates no list-derived text in pages. |
| N4 | `refresh` records a network failure on its list and continues; it returns `Err` only for local I/O. The build includes every enabled list that has a cached copy (FLT-08, FLT-09). |
| N5 | All in-page work is content-script files of the companion: CSS never enters `document.styleSheets`, and each scriptlet file is one IIFE. The browser evaluates nothing in web pages any more. The FLT-19 engine test compares `document.styleSheets.length`, the `<style>` count, element attributes and `Object.keys(window)` with the blocker on and off. |
| N6 | `convert` reads only `adblock/ubo/<tag>`, which only `fetch_copy` creates from `cdn.jsdelivr.net/gh/gorhill/uBlock@<tag>` with a tag from `newest_release`. Scriptlet resources carry the `DEFAULT_LISTS` permission that only default lists get. |

---

## Risks

| # | Risk | Handling |
| --- | --- | --- |
| R1 | Building six lists (about 330,000 rules) on every switch costs 0.3 s of worker CPU and a 16 MB peak while the old engine is still loaded | Accepted: it runs on the worker; the old engine is dropped as the new one loads |
| R2 | The first start after this update downloads all six lists (10.1 MB) and the uBlock Origin copy (0.5 MB) because the cache names change | Accepted: one time; the existing engine keeps blocking until the new one loads |
| R3 | jsDelivr's `@latest` can serve a cached older copy | Accepted: the list is still valid; the weekly check picks up the next copy |
| R5 | A companion manifest with thousands of `content_scripts` entries might slow extension load or navigation | A check measures install time and per-navigation overhead with the six default lists; past 1 s install or 5 ms per navigation, group more hosts per entry |
| R6 | Entity rules (`name.*`) cannot be expressed as match patterns | Handled with `include_globs` (Companion > Keys); a glob also matches `name.evil.example`, where running the entity's scriptlets is harmless. The FLT-17 test covers an entity key |
| R7 | The spike's same-origin iframe reported no scriptlet | `all_frames` + `match_origin_as_fallback` are set; the FLT-17 test loads a frame and must see the scriptlet there |
| R8 | uBlock Origin renames or restructures its resource files | `convert` counts declarations; fewer than 100 converted scriptlets keeps the previous copy and logs a warning |
| R4 | A hosts list where some lines carry several hostnames (`0.0.0.0 a.example b.example`) | Below the 90% threshold such a list is read as adblock syntax, where those lines are harmless non-matches; above it, adblock-rust's Hosts parser takes the first host. Accepted and covered by a FLT-05 test |
