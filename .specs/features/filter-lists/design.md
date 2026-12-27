# Configurable Filter Lists Design

**Spec**: `.specs/features/filter-lists/spec.md`
**Status**: Draft
**Reviewed**: pending

---

## Architecture Overview

One approach fits: generalize what browser-mvp S9 built. The fixed `LISTS` constant becomes a list set the user owns, stored in `Settings`. `adblock::refresh` already downloads with ETags, caches the text, builds the engine on a worker and caches the serialized engine. It now takes the set as an argument, handles each list on its own, and returns a status row per list. The settings page gets a "Filter lists" section that talks to the controller over the existing origin-gated IPC.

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
| `WorkerJobs::filter_lists` | `rusty-browser/src/jobs.rs` | Pass the set and mode through |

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
  - `filters::DEFAULTS: [(&str /*url*/, &str /*title*/); 3]` - EasyList, EasyPrivacy, HaGeZi Multi PRO (FLT-02)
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
  - `struct Report { engine: Option<Vec<u8>>, rows: Vec<ListStatus>, engine_bytes: u64 }`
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
  - `start_adblock` uses the list set from Settings and `Fetch::Due`.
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
- **Interfaces**: `safe_selector(s: &str) -> bool` - false when `s` contains `{`, `}`, `;`, `@`, `\`, `"`, `'`, or (case-insensitive) `url(` or `image-set(`. `cosmetic_css` keeps only safe selectors. `procedural_actions` and `injected_script` are never read, and only `should_block` is used from network matching, so `$redirect`, `$removeparam` and `$csp` have no effect.

---

## Must never

| # | Mechanism |
| --- | --- |
| N1 | The filter-list worker calls `Downloader::fetch` only with URLs from the `lists` argument, and the controller passes only `Settings::filter_lists()` enabled entries. `UreqDownloader` stays the only HTTP client, built without ureq's `cookies` feature (browser-mvp PRIV-02 test: no `Cookie` header). FLT-14's test serves two lists from a local server and asserts the exact paths requested. |
| N2 | The set lives in `Settings`, written by `store::atomic_write` with quarantine and the DATA-04 retry; a crash leaves the old or the new file, never a torn one (FLT-12). |
| N3 | `safe_selector` filters every hiding selector before it reaches `inject_script`, whose `serde_json` literal goes into `textContent` of a `<style>`; no list-supplied scriptlet, procedural action or redirect is read (FLT-13). |
| N4 | `refresh` records a network failure on its list and continues; it returns `Err` only for local I/O. The build includes every enabled list that has a cached copy (FLT-08, FLT-09). |

---

## Risks

| # | Risk | Handling |
| --- | --- | --- |
| R1 | Building three lists (about 300,000 rules) on every switch costs 0.3 s of worker CPU and a 16 MB peak while the old engine is still loaded | Accepted: it runs on the worker; the old engine is dropped as the new one loads |
| R2 | The first start after this update downloads all three lists (9.3 MB) because the cache names change | Accepted: one time; the existing engine keeps blocking until the new one loads |
| R3 | jsDelivr's `@latest` can serve a cached older copy | Accepted: the list is still valid; the weekly check picks up the next copy |
| R4 | A hosts list where some lines carry several hostnames (`0.0.0.0 a.example b.example`) | Below the 90% threshold such a list is read as adblock syntax, where those lines are harmless non-matches; above it, adblock-rust's Hosts parser takes the first host. Accepted and covered by a FLT-05 test |
