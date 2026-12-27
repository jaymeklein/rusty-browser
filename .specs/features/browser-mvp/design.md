# Rusty Browser MVP Design

**Spec**: `.specs/features/browser-mvp/spec.md`
**Status**: Draft
**Reviewed**: review.md

---

## Architecture Overview

The browser is three crates. Everything that decides what a user sees lives in two portable crates with no Win32 code, which the tests reach. The Windows binary only adapts native controls and WebView2 to their traits.

- `crx`: CRX3 parsing, signature verification, store-input parsing, safe extraction. Pure and portable.
- `browser-core`: the browser controller and every rule (tabs, omnibox, memory policy, history, bookmarks, settings, ad-block decisions, IPC authorization, atomic storage). It talks to the outside only through the traits `Engine`, `Shell`, `ProfileOps`, `Downloader` and a `Clock` value passed in.
- `rusty-browser`: a Windows-only binary. It owns one Win32 main window with native controls (`Shell`), WebView2 views through wry and webview2-com (`Engine`, `ProfileOps`), ureq (`Downloader`), and the message loop.

The architecture was chosen by the user: their own Win32 window plus wry, with webview2-com for the APIs wry lacks.

```mermaid
flowchart LR
  subgraph bin["rusty-browser (Windows)"]
    W[Win32 main window<br/>native controls] -->|Action| Q[(AppEvent queue)]
    WV[wry/WebView2 views<br/>one shared environment] -->|EngineEvent| Q
    WK[worker threads<br/>install, filter lists] -->|JobResult| Q
    T[WM_TIMER 15 s] -->|Tick| Q
    Q -->|PostMessage WM_APP wakes loop| L[UI-thread loop]
    L --> C
    C -->|Shell calls| W
    C -->|Engine / ProfileOps calls| WV
    RQ[WebResourceRequested] -->|sync check, brief borrow| AB
  end
  subgraph core["browser-core (portable, tested)"]
    C[Browser controller] --> TS[TabStrip + MemoryPolicy]
    C --> OB[omnibox]
    C --> HB[History / Bookmarks / Settings stores]
    C -->|brief borrow| AB[Rc RefCell AdBlocker + paused hosts]
    C --> IPC[ipc::authorize + Command]
    C --> EX[ExtensionRegistry + install pipeline]
  end
  EX --> CRX[crx crate: parse, verify, extract]
```

All application state lives on the UI thread, which is required by COM (WebView2 is STA) and by adblock-rust's `single-thread` engine. wry callbacks never touch the controller directly. They push an `AppEvent` into an `mpsc` channel and post `WM_APP_WAKE`. The queue is drained only by `App::pump`, which holds a `busy: Cell<bool>` guard. While `Browser::handle` runs, wry's `build_as_child` can pump messages (`wait_with_pump`, `wry-0.58.2/src/webview2/mod.rs:470`), and a nested `WM_APP_WAKE` then returns without draining. After `handle` returns, `pump` loops until the queue is empty, so nothing is lost and `handle` is never re-entered (R5).

The one synchronous callback, `WebResourceRequested`, must answer before it returns. It does not go through the controller. `AdBlocker` (engine plus paused hosts) lives in an `Rc<RefCell<AdBlocker>>` shared by the request handlers and the controller, and each side borrows it only for the length of one call. The controller never holds that borrow across an `Engine` call, so a request raised during view creation can always borrow it.

### Extension install (EXT-04…EXT-14)

```mermaid
sequenceDiagram
  participant U as User / internal page
  participant C as Browser (UI thread)
  participant J as Worker thread
  participant P as ProfileOps (WebView2 profile)
  U->>C: InstallExtension(input)
  C->>C: crx::parse_store_input (EXT-02/03), InstallGuard.begin(id) (EXT-13), was_enabled = profile snapshot (EXT-12)
  C->>J: spawn prepare(id, prodversion, was_enabled)
  J->>J: Downloader.get(crx url) (EXT-04, EXT-10)
  J->>J: crx::parse (EXT-05) → crx::verify (EXT-06/07) → VerifiedCrx
  J->>J: crx::unpack into Extensions/.staging-<id>-<n> (EXT-09), then swap: Extensions/<id> → .old-<id>-<n>, staging → Extensions/<id> (EXT-12, DATA-03)
  J-->>C: JobResult::Prepared{id, path, manifest, old: Option<path>, was_enabled} or Err
  C->>P: add(path)
  P-->>C: Ok(ext id) / Err(hr)
  C->>C: Ok: delete .old, Enable(was_enabled) when it was false (EXT-12), message (EXT-11)<br/>Err: delete Extensions/<id>; if .old exists rename it back and add(it) again; message (EXT-14)
  C->>C: InstallGuard.end(id)
```

---

## Code Reuse Analysis

### Existing Components to Leverage

The repository has only placeholder crates, so there is no project code to reuse. External code reused:

| Component | Location | How to Use |
| --- | --- | --- |
| wry 0.58 `WebViewBuilder::build_as_child`, `with_custom_protocol`, `with_ipc_handler`, `with_new_window_req_handler`, `with_document_title_changed_handler`, `with_on_page_load_handler`, `WebViewBuilderExtWindows::{with_environment, with_https_scheme, with_browser_extensions_enabled}`, `WebViewExtWindows::{webview, controller}` | crates.io `wry-0.58.2/src/lib.rs` | Creates and drives every web view |
| webview2-com 0.39 interfaces `ICoreWebView2_3` (TrySuspend/Resume), `_8` (audio), `_13` + `ICoreWebView2Profile7` (extensions), `_22` (request filters with source kinds), `ICoreWebView2Controller` (AcceleratorKeyPressed, IsVisible), `CreateCoreWebView2EnvironmentWithOptions`, `GetAvailableCoreWebView2BrowserVersionString` | crates.io `webview2-com-0.39.1` | Everything wry does not expose; the spike in `## Sources` of spec.md proved the extension calls |
| windows 0.62 (the version wry uses) | crates.io | Win32 window, common controls, menus, DPI, `SetWindowSubclass` |
| adblock 0.14 `Engine`, `FilterSet`, `Request`, `serialize`/`deserialize`, `url_cosmetic_resources` | crates.io `adblock-0.14.0/src/engine.rs` | Network and cosmetic blocking |
| rsa 0.10 with `features = ["pkcs1v15"]` (PKCS#1 v1.5 is not a default feature, `rsa-0.10.0/src/lib.rs:32`; `encoding` gives SPKI decoding), p256 0.14 (ecdsa), sha2 0.11, zip 9 (deflate only), base64, serde_json (preserve_order) | crates.io | CRX verification and extraction; `preserve_order` keeps manifest key order when the key is injected |
| ureq 3 (no `cookies` feature) | crates.io | The only HTTP client in the codebase |

### Integration Points

| System | Integration Method |
| --- | --- |
| Chrome Web Store update endpoint | `Downloader::get` from the install worker (EXT-04) |
| easylist.to | `Downloader::get` with `If-None-Match` from the filter-list worker (ADB-03, ADB-04) |
| WebView2 Runtime | One `ICoreWebView2Environment`, created once with `AreBrowserExtensionsEnabled = TRUE`, `AdditionalBrowserArguments = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection"` and the user data folder `%LOCALAPPDATA%\RustyBrowser\Profile`, passed to every builder with `with_environment` (MEM-01, SESS-01). Passing an environment makes wry skip its own `create_environment` (`wry-0.58.2/src/webview2/mod.rs:145-148`), so wry's default arguments (`:343-347`) are set here instead (R3). |

---

## Components

### crx crate (`crates/crx/src/`)

- **Purpose**: Turn store input and CRX bytes into a verified, safely unpacked extension folder.
- **Location**: `id.rs`, `store.rs`, `proto.rs`, `crx3.rs`, `unpack.rs`, `manifest.rs`, `error.rs`
- **Interfaces**:
  - `ExtensionId::parse(&str) -> Result<ExtensionId, CrxError>`: 32 chars, each `a`–`p`.
  - `ExtensionId::from_public_key(spki_der: &[u8]) -> ExtensionId`: first 16 bytes of SHA-256, each nibble mapped to `a + n`.
  - `store::parse_store_input(&str) -> Result<ExtensionId, CrxError>` (EXT-02, EXT-03), `store::id_from_store_page(&Url) -> Option<ExtensionId>` (EXT-01).
  - `store::download_url(&ExtensionId, prodversion: &str) -> Url` (EXT-04).
  - `crx3::parse(&[u8]) -> Result<Crx3<'_>, CrxError>`: magic, version and header length, then the protobuf `CrxFileHeader` (fields 2 RSA proofs, 3 ECDSA proofs, 10000 signed_header_data → `SignedData.crx_id` field 1), decoded by a minimal hand-written protobuf reader in `proto.rs`. Unknown fields are skipped.
  - `crx3::verify(Crx3<'_>, expected: &ExtensionId) -> Result<VerifiedCrx<'_>, CrxError>`: the signed message is `b"CRX3 SignedData\x00" ‖ u32le(len(signed_header_data)) ‖ signed_header_data ‖ archive`. Every RSA proof is checked with PKCS#1 v1.5 SHA-256 over an SPKI-decoded key, and every ECDSA proof with P-256 SHA-256 over a DER signature. It requires at least one proof, `crx_id == expected`, and one proof key whose derived ID equals `expected` (EXT-06, EXT-07). `VerifiedCrx` has private fields and only `verify` builds it.
  - `unpack::unpack(&VerifiedCrx, extensions_dir: &Path) -> Result<Unpacked, CrxError>`: extract to `extensions_dir/.staging-<id>-<pid>-<n>` (EXT-09: every entry goes through `ZipFile::enclosed_name`, and a running uncompressed total is capped at 512 MiB counted while streaming, not trusted from headers). Then delete `_metadata/`, inject `"key"` (EXT-08), read the manifest, and swap into `extensions_dir/<id>`: rename the old folder to `.old-<id>-…`, rename staging, delete the old (EXT-12, DATA-03). On any error the staging folder is removed. The `.old-<id>-<n>` folder is not deleted by `unpack`; the controller deletes it after `add` succeeds (R8).
  - `unpack::recover(extensions_dir) -> Recovery { restored: Vec<ExtensionId> }`: runs at startup before the profile list is read. For each `.old-<id>-*` with no `<id>` folder it renames the newest back to `<id>`, then deletes every remaining `.staging-*` and `.old-*` folder (R4, DATA-03).
  - `manifest::ManifestInfo { name, version, manifest_version, popup: Option<String>, options_page: Option<String> }`, read with `__MSG_x__` resolved from `_locales/<default_locale>/messages.json`, case-insensitive per Chrome, and a UTF-8 BOM tolerated (EXT-11, EXTP-02, EXTP-04).
  - `CrxError`: one variant per spec message. `Display` is exactly the spec text (`"Not a valid extension package (CRX3 required)"`, `"Signature check failed"`, `"Extension ID does not match its signing key"`, `"Unsafe extension archive"`, `"Not a Chrome Web Store extension link or ID"`).
- **Dependencies**: sha2, rsa (`pkcs1v15`), p256 (`ecdsa`), zip, serde_json, base64, url, thiserror.
- **Reuses**: none in-repo.

### browser-core: controller (`crates/browser-core/src/browser.rs`)

- **Purpose**: The single state machine for the browser window. It turns `Action`s, `EngineEvent`s, `JobResult`s and `Tick`s into `Shell`, `Engine` and `ProfileOps` calls.
- **Interfaces**:
  - `Browser::new(ctx: Ctx, stores: Stores) -> Browser`, then `start(&mut self, out: &mut Ports)` (TAB-01).
  - `handle(&mut self, ev: AppEvent, now: Instant, out: &mut Ports)`. `Ports` bundles `&mut dyn Shell`, `&mut dyn Engine`, `&mut dyn ProfileOps` and `&dyn Spawner`, the last of which runs jobs on worker threads and is synchronous in tests.
  - `AppEvent = Action(Action) | Engine(TabId-or-ViewId, EngineEvent) | Job(JobResult) | Ipc{source: String, body: String} | Tick`.
  - `Action`: `NewTab, CloseTab(TabId), SelectTab(TabId), SelectIndex(usize), SelectLast, NextTab, PrevTab, Submit(String), AddressEdited, AddressFocused, Back, Forward, ReloadOrStop, FocusAddress, ToggleBookmark, ToggleShield, OpenExtensionsMenu, MenuChoice(MenuItem), TabContextMenu(TabId), ToggleKeepAwake(TabId), PopupClosed, OpenInternal(Page)`.
  - `EngineEvent`: `TitleChanged(String), UrlChanged{url, can_back, can_fwd}, LoadStarted, LoadFinished{url, ok}, NewWindowRequested(String), AudioChanged(bool), Suspended(bool), PopupSize{w, h}`.
- **Dependencies**: every model below.
- **Reuses**: none.

### browser-core: traits (`crates/browser-core/src/ports.rs`)

- `trait Shell`: `set_tabs(&[TabView], active: usize)`, `set_address(&str)`, `focus_address(select_all: bool)`, `set_nav(can_back, can_fwd, loading)`, `set_star(bool)`, `set_shield(ShieldState)`, `show_message(&str)`, `show_menu(Menu) `, `close_window()`. `TabView { label: String, kept_awake: bool }` is computed by the controller (TAB-06, MEM-10).
- `trait Engine`: `create(view: ViewId, kind: ViewKind, url: &str)`, `destroy(view)`, `navigate(view, url)`, `back/forward/reload/stop(view)`, `set_visible(view, bool)`, `suspend(view)`, `focus(view)`, `eval(view, js: &str)`, `set_bounds_popup(view, w, h)`. `ViewKind = Tab | Popup` (the popup is a borderless owned window, EXTP-02).
- `trait ProfileOps`: `add(path) -> callback AppEvent::Job(JobResult::Added{..})`, `list() -> callback`, `enable(id, bool)`, `remove(id)`. These are asynchronous because WebView2 completes on the loop. The app delivers completions as `JobResult`s.
- `trait Downloader: Send + Sync`: `get(&self, url: &Url, if_none_match: Option<&str>, max_bytes: u64) -> Result<Download, NetError>` with `max_bytes` 256 MiB for a CRX (EXT-10) and 16 MiB per filter list (ADB-06); `NetError::TooLarge` is raised while reading, before the limit is exceeded in memory, where `Download = NotModified | Body{bytes, etag}`. Timeout is 60 s (EXT-10).

### browser-core: models (`crates/browser-core/src/*.rs`)

- `omnibox.rs`: `resolve(input: &str) -> Option<Target>`, where `Target = Url(Url) | Internal(Page)` (NAV-01…NAV-05, NAV-10). `internal.rs` maps `Page` ↔ `rusty://<page>` ↔ `https://rusty-internal.localhost/<page>` for display (NAV-10, NAV-09). The wry custom protocol is named `rusty-internal`, because wry claims every `https://<protocol>.` host prefix (`wry-0.58.2/src/custom_protocol_workaround.rs:17-23`) and no public host begins with `rusty-internal.` (R13).
- `tabs.rs`: `TabStrip { tabs: Vec<Tab>, active: usize }` with `insert_after_active`, `close(id) -> CloseOutcome {Activated(id) | Empty}` (TAB-02…TAB-04, TAB-07) and `label(&Tab)` (TAB-06). `Tab { id, view: Option<ViewId>, url, title, state: Live | Suspended | Discarded, hidden_since: Option<Instant>, playing_audio, keep_awake, can_back, can_fwd, loading, address_dirty }`.
- `memory.rs`: `MemoryPolicy { suspend_after: Option<Duration>, discard_after: Option<Duration> }` (where `None` means 0, "never") and `decide(&Tab, now) -> Option<MemAction{Suspend | Discard}>` (MEM-03, MEM-04, MEM-06, MEM-10). The controller calls it for every hidden tab on `Tick`, and resets `hidden_since` when audio stops (MEM-06).
- `settings.rs`: `Settings { suspend_minutes: u32, discard_minutes: u32, paused_hosts: BTreeSet<String> }` with defaults 5 and 15. `parse_minutes(&str) -> Result<u32, SettingsError>` accepts 0…1440 (MEM-08, MEM-09, ADB-10).
- `history.rs`: `History { entries: Vec<Entry{url, title, last_visit: i64, visits: u32}> }` with an index `HashMap<String, usize>`. Provides `record(url, title, at)` (HIST-01, HIST-02, HIST-07: only `http`/`https`, ok loads), `cap()` (HIST-03), `query(text) -> Vec<&Entry>` (HIST-04: newest first, case-insensitive substring on title or URL) and `clear()` (HIST-05).
- `bookmarks.rs`: `Bookmarks { items: Vec<Bookmark{url, title, added: i64}> }` with `toggle(url, title) -> bool` (BOOK-01…BOOK-03), `list()` newest first and `remove(url)` (BOOK-04).
- `extensions.rs`: there is no registry file. The folder `Extensions\<id>` is the record of an extension installed through the browser. `installed(profile_list, folders: &[(ExtensionId, ManifestInfo)]) -> Vec<Listed{id, name, version, enabled, popup, options_page}>` returns the profile entries whose ID has a folder, sorted by name (EXTM-01). Microsoft component extensions have no folder and are hidden. Because WebView2 persists the extension in the profile and the folder is swapped in by rename before `add`, no crash leaves an extension that runs but is not listed (R9). `InstallGuard(HashSet<ExtensionId>)` refuses a duplicate install (EXT-13), and `RemoveExtension` and `SetExtensionEnabled` for a held ID answer "Already installing" (R10). A profile entry whose ID has a folder but whose `add` never finished is listed, can be removed, and is re-added at startup when its folder exists and the profile lacks it.
- `adblock.rs`: `AdBlocker { engine: Option<adblock::Engine>, paused: BTreeSet<String> }` with `check(url, source_url, ResourceKind) -> Verdict{Allow | Block}` (ADB-01, ADB-07, ADB-08). The source rule (R6): for `DOCUMENT` source requests, `source_url` is the owning view's last committed top-level URL (the request URL itself for a main-frame navigation); for `SHARED_WORKER` and `SERVICE_WORKER` source requests it is the worker request's own origin (scheme + host), because WebView2 names no initiator. The paused-host check uses the host of that same `source_url`. Only `http` and `https` request URLs are checked; every other scheme is allowed. `ResourceKind` maps WebView2 `COREWEBVIEW2_WEB_RESOURCE_CONTEXT` to adblock strings: DOCUMENT → `main_frame` for the top frame, `sub_frame` otherwise; STYLESHEET → `stylesheet`; IMAGE → `image`; MEDIA → `media`; FONT → `font`; SCRIPT → `script`; XML_HTTP_REQUEST, FETCH, EVENT_SOURCE → `xmlhttprequest`; WEBSOCKET → `websocket`; PING → `ping`; CSP_VIOLATION_REPORT → `csp_report`; TEXT_TRACK, MANIFEST, SIGNED_EXCHANGE, OTHER → `other`. `cosmetic_css(url) -> Option<String>` (ADB-02: `{selectors} { display: none !important; }`, `None` when paused or empty) and `load_dat(&[u8]) -> Result<(), _>`. `FilterLists` holds the `lists.json` state `{etag per list, fetched_at}`. `needs_fetch(now) -> bool` is true at no cache or more than 7 days old (ADB-03, ADB-04). `build_engine(texts) -> Vec<u8>` runs on a worker and returns serialized bytes, because the `single-thread` `Engine` is not `Send` (ADB-05).
- `ipc.rs`: `authorize(source: &str) -> bool` is true only for the exact origin `https://rusty-internal.localhost` (scheme `https`, host `rusty-internal.localhost`, no port, no userinfo) (SEC-01). `Command` is a serde-tagged enum: `ListExtensions, InstallExtension{input}, SetExtensionEnabled{id, enabled}, RemoveExtension{id}, QueryHistory{text}, ClearHistory, ListBookmarks, RemoveBookmark{url}, Open{url}, GetSettings, SaveSettings{suspend, discard}`. Replies go back as `eval(view, reply_script(json))`, where `reply_script` produces `if (location.origin === 'https://rusty-internal.localhost' && window.rusty) { window.rusty.receive(<serde_json string>); }`, so the check runs in whatever document the view holds when the script executes (R7). Popup views accept only `{"popupSize":{w,h}}` and never `Command`.
- `store.rs`: `atomic_write(path, bytes)` writes `path.tmp-<pid>`, calls `sync_all`, then `std::fs::rename` over the target (`MoveFileExW` with `MOVEFILE_REPLACE_EXISTING` on Windows) (DATA-01). `load_json<T: Default>(path) -> Loaded<T> { value, quarantined: Option<PathBuf> }` renames an unparsable file to `<name>.corrupt-<unix-time>` (DATA-02).

### rusty-browser binary (`crates/rusty-browser/src/`)

- `main.rs`: sets per-monitor DPI awareness, `OleInitialize`, logging (OBS-01), paths, stores, environment, window, then runs the loop. A non-Windows build prints "Rusty Browser runs on Windows only" and exits 1.
- `paths.rs`: `%LOCALAPPDATA%\RustyBrowser\{Profile, Extensions, data, adblock, logs}`.
- `win/` implements `Shell`:
  - Main window class.
  - Native child controls: a `SysTabControl32` tab strip, `BUTTON`s (back, forward, reload/stop, new tab, star, shield, extensions), an `EDIT` address bar subclassed for Enter, Esc and focus tracking, and a `msctls_statusbar32` for `show_message`.
  - Popup menus from `TrackPopupMenu`: the extensions menu and the tab context menu.
  - Layout on `WM_SIZE` and `WM_DPICHANGED`.
  - An accelerator table for keys while focus is in native controls.
  - Tab middle-click through a subclass of the tab control.
  - An embedded application manifest (comctl32 v6 and per-monitor-v2 DPI) linked by `build.rs` with `/MANIFEST:EMBED /MANIFESTINPUT:`.
- `engine/` implements `Engine` and `ProfileOps`:
  - One `ICoreWebView2Environment` is created at startup and shared by every view (MEM-01).
  - Per view, a wry child web view: tabs are children of the main window, and the popup is a child of a `WS_POPUP` owned window that closes on `WM_ACTIVATE(WA_INACTIVE)` or Esc (EXTP-03).
  - Each view gets the `rusty-internal` custom protocol, `with_https_scheme(true)`, IPC, title and new-window handlers (TAB-07). wry's page-load handler carries no success flag and wry has no source or history events (`wry-0.58.2/src/lib.rs:1453-1458`), so each view also registers through webview2-com: `add_NavigationStarting` → `LoadStarted`, `add_NavigationCompleted` → `LoadFinished{url, ok: IsSuccess}`, `add_SourceChanged` → `UrlChanged`, and `add_HistoryChanged` → `UrlChanged` with `CanGoBack`/`CanGoForward` (R2; HIST-07, NAV-09, TAB-05). Popup views alone also get `with_initialization_script` that posts `{"popupSize":{w: scrollWidth, h: scrollHeight}}` of `document.documentElement` on `load` and on every `ResizeObserver` callback; the controller clamps to 25…800 × 25…600 before `set_bounds_popup` (R12, EXTP-02). It also gets `AcceleratorKeyPressed`, which maps browser shortcuts typed inside a page to `Action`s, and `IsDocumentPlayingAudioChanged` (MEM-06).
  - Request filtering: `AddWebResourceRequestedFilterWithRequestSourceKinds("*", ALL, DOCUMENT | SHARED_WORKER | SERVICE_WORKER)`, with a handler that calls `AdBlocker::check` and, on `Block`, rewrites the request URI to `http://0.0.0.0/`, an address that cannot be connected, so the request fails as a network error and never reaches its server (ADB-01; a 403 answer read as "reachable" to pages, see spec Q21).
  - The `rusty-internal` protocol handler answers 404 unless the reverted URI's host is exactly `localhost` (R13). Otherwise it serves embedded files from `pages/` (`include_str!`), with `Content-Security-Policy: frame-ancestors 'none'; default-src 'self'` and `Content-Type` (SEC-02).
- `pages/`: `extensions.html`, `history.html`, `bookmarks.html`, `settings.html`, and a shared `rusty.js`/`rusty.css`. The pages render only what Rust sends. Searching, sorting and validation run in browser-core (HIST-04, MEM-09), and `confirm()` provides the confirmation for EXTM-04 and HIST-05.
- `net.rs`: `UreqDownloader` implements `Downloader`. It uses an agent with no cookie store, `User-Agent: RustyBrowser/<CARGO_PKG_VERSION>`, a 60 s global timeout, and `max_bytes` enforced while reading (PRIV-02, EXT-10).
- `log.rs`: a tracing-subscriber `fmt` layer writing to `logs\rusty.log`. Its default filter is `warn`, overridden by `RUST_LOG`. If the file is over 5 MiB at startup it is renamed to `rusty.log.1` (OBS-01). URLs are logged only with `debug!`.

---

## Data Models

All files are JSON written by `store::atomic_write`, under `%LOCALAPPDATA%\RustyBrowser\data\` unless noted.

```rust
// history.json
struct HistoryFile { version: u32 /* 1 */, entries: Vec<Entry> }
struct Entry { url: String, title: String, last_visit: i64 /* unix ms */, visits: u32 }

// bookmarks.json
struct BookmarksFile { version: u32, items: Vec<Bookmark> }
struct Bookmark { url: String, title: String, added: i64 }

// settings.json
struct Settings { suspend_minutes: u32 /* 5 */, discard_minutes: u32 /* 15 */, paused_hosts: BTreeSet<String> }

// no extensions.json: Extensions\<id>\manifest.json is the metadata, the WebView2 profile holds enabled state (R9)

// adblock\lists.json, plus adblock\easylist.txt, adblock\easyprivacy.txt, adblock\engine.dat
struct ListsState { fetched_at: i64, engine_version: String /* "adblock-<crate version>" of the build that wrote engine.dat */, lists: BTreeMap<String /* url */, ListState { etag: Option<String> }> }
```

`engine.dat` is `adblock::Engine::serialize()` output. It is loaded only when `engine_version` equals the running build's `adblock-<version>` (from `cargo metadata` at build time via `build.rs`). A differing version, or a failed `deserialize`, rebuilds the engine from the stored `.txt` files (ADB-05, R11).

**Write timing**: settings and bookmarks are written on every change. History is marked dirty and flushed by the tick (every 15 s) and on `WM_CLOSE`. A crash loses at most the last 15 s of visits, and the file stays whole (DATA-01).

---

## Error Handling

- **Install order**: download, then parse, then verify, and only then is anything written to disk (N4). After `unpack` succeeds, `ProfileOps::add` runs. The `InstallGuard` entry is released on every outcome.
- **Fresh install, `add` fails**: `Extensions\<id>` is deleted, nothing is listed (EXT-14).
- **Replace (EXT-12)**: the enabled state is read from the profile snapshot before the job starts and travels with it. The old folder stays as `.old-<id>-<n>` until `add` succeeds, then it is deleted and `Enable(false)` is applied when the extension was disabled. If `add` fails, the new folder is deleted, `.old` is renamed back, `add` runs on it, and the message is EXT-14's; the previous version stays installed and listed (R8). A crash in between is repaired by `unpack::recover` at the next start (R4).
- **Save failure** (R15): if `atomic_write` fails (full disk, file locked), the in-memory store keeps the change and stays dirty, the save is retried on the next tick and on `WM_CLOSE`, the error is logged at `error`, and the status bar shows DATA-04's message once per store until a save succeeds.
- **Filter-list update**: lists are downloaded to memory, the engine is built, and only after `engine.dat` and the `.txt` files are written atomically are the new bytes sent to the UI thread. A failure at any step keeps the current engine (ADB-06).
- **IPC**: a message that fails `authorize` is dropped and logged with its origin at `warn` (SEC-01). An authorized message that fails to deserialize is dropped and logged.
- **Engine errors** (`windows::core::Error` from COM) are logged at `error` and shown in the status bar only when they come from a user action.

---

## Must never

| # | Mechanism |
| --- | --- |
| N1 | `ipc::authorize` in browser-core gates every IPC message before deserialization. It requires the exact origin `https://rusty-internal.localhost`, a URL only the in-process custom protocol handler can serve. Replies carry their own origin check (R7). Popup views handle only the size message. Internal pages send `frame-ancestors 'none'` (SEC-02), so no website can frame them and click through. |
| N2 | `UreqDownloader` is the only HTTP client in the codebase, ureq is built without its `cookies` feature, and the only callers are the install job and the filter-list job (PRIV-01, PRIV-02). There is no telemetry code. The `Downloader` test asserts no `Cookie` header and the exact User-Agent against a local TCP server. |
| N3 | Every write goes through `store::atomic_write` (temporary file, `sync_all`, rename over the target), and unreadable files are quarantined rather than overwritten (DATA-01, DATA-02). Extension folders are swapped in by rename after a complete staging extraction (DATA-03). |
| N4 | Type state: `unpack` accepts only `VerifiedCrx`, which only `crx3::verify` constructs after every proof verified and the ID matched. The install job writes nothing before `verify` returns `Ok` (EXT-06, EXT-07). |

---

## Risks & Concerns

| Concern | Location (file:line) | Impact | Mitigation |
| --- | --- | --- | --- |
| Worker requests: WebView2 says to add worker filters "on one CoreWebView2 per CoreWebView2Profile". If that view is discarded, service-worker requests could go unfiltered. | spec.md External behavior (icorewebview2_22) | Ads from service workers pass. | Add the worker source kinds on every tab view, so whichever view is alive carries them. The engine test `ADB-01` registers a service worker, discards the first tab, and asserts the worker's fetch of a blocked URL never reaches the local server. |
| `WebResourceRequested` runs synchronously on the UI thread for every request. | design `engine/` | Page-load latency if matching is slow. | adblock-rust matching takes microseconds per request. No deferral is taken and nothing in the handler allocates beyond the URL strings. |
| wry injects `window.ipc` into every page, including websites. | `wry-0.58.2/src/webview2/mod.rs:999-1005` | Websites can post messages to the browser. | N1: origin check before deserialization (SEC-01). |
| Mixing `MemoryUsageTargetLevel` with `TrySuspend` is discouraged by Microsoft. | spec.md Assumptions (Q13) | Undefined memory state. | Only `TrySuspend`/`Resume` are used. `set_memory_usage_level` is never called. |
| WebView2 removes an extension whose files change after install. | spec.md External behavior (profile7) | An extension disappears. | Files are only changed before `add`. A replace swaps the folder and then calls `add` again (EXT-12). |
| MV2 extensions may be refused by the WebView2 runtime. | spec.md External behavior | Some store extensions will not install. | EXT-14 shows the engine's error and cleans up. |
| The WebView2 runtime may contact Microsoft services itself (updates, components). | WebView2 data-privacy docs (spec.md External behavior) | Traffic the browser did not start. | PRIV-01 covers the browser's own requests. The environment is created with `--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection` (Integration Points, R3), and the engine test `PRIV-01` reads the arguments back from the created environment options. Runtime self-updates stay outside the shell's control. |
| `unsafe` COM calls. | `crates/rusty-browser/src/engine/` | Undefined behavior on misuse. | All `unsafe` stays in `engine/` and `win/` behind safe wrappers, each with a `// SAFETY:` comment. `unsafe_op_in_unsafe_fn = deny` is set workspace-wide. |
| History rewrites the whole file (up to about 2 MB at 10,000 entries). | `history.rs` | Disk churn. | Debounced flush on tick and on close (Data Models). |

---

## Tech Decisions

| Decision | Choice | Rationale |
| --- | --- | --- |
| Where rules run | All of them in `browser-core` behind `Shell`/`Engine`/`ProfileOps`/`Downloader` traits, and tested with fakes | The Win32 and WebView2 layers cannot be unit-tested, so they stay thin adapters |
| Thread model | UI thread owns all state; workers only download, verify, unpack and build the engine; results return through a channel plus `PostMessage` | COM STA and the `single-thread` adblock engine both demand it; no locks around state |
| Ad-block engine transfer | The worker returns serialized bytes and the UI thread runs `deserialize` | `Engine` is not `Send` with the `single-thread` feature, which is the one that saves memory |
| Internal origin | `https://rusty-internal.localhost` through the `rusty-internal` protocol and `with_https_scheme(true)` | An https origin blocks mixed content, the exact match is the SEC-01 key, and the protocol name cannot capture a real site (R13) |
| Status messages | Native status bar | No web view for UI (MEM-02) |
| Extension enabled state | Read from the WebView2 profile, not stored | One source of truth; `Enable` is persisted by WebView2 |
| Test naming | `snake_case` IDs (`tab_01_…`), mapped to `TAB-01` by the Run line's `sed` | Rust test names cannot contain `-` |
| Engine integration tests | `crates/rusty-browser/tests/engine.rs` with `harness = false`, driving a hidden window and real WebView2, printing `test <ID> … ok` | Proves SESS-02, ADB-01, EXT-08, MEM-01 and the extension pipeline against the real engine |
