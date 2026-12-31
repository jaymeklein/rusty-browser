# Ad Noise Design

**Spec**: `.specs/features/ad-noise/spec.md`
**Status**: Draft (reopened 2026-12-29 for NOISE-19..24 and the amended NOISE-01, -13, -17)
**Reviewed**: review.md (round 1: review-1.md)

---

## Architecture Overview

Ad noise runs on top of filter-lists' hidden companion extension. It adds no process: collection runs in the companion's existing page script and worker, and clicks run in the shell's own code with no renderer. One loopback channel, locked by a per-install secret, carries collected ads from the companion's worker to the shell, the only route the spike found (External behavior: `WebResourceRequested` never sees an extension worker's requests).

```mermaid
graph LR
  CS[companion cs.js<br/>isolated world] -- class/id names --> SW[companion sw.js]
  SW -- insertCSS --> Page[page]
  SW -- "hidden selectors (reply)" --> CS
  CS -- "ads: link, text or img, page" --> SW
  SW -- "POST /ads + X-Rusty-Noise: secret<br/>127.0.0.1:port from noise.json" --> L[shell: noise listener thread]
  L -- AppEvent::Job(AdsFound) --> C[browser-core: Noise state]
  C -- vault.json --> D[(data dir)]
  C -- "Tick: next click" --> K[shell: clicker]
  K -- GetCookies / AddOrUpdateCookie --> CM[WebView2 cookie manager]
  K -- "GET via ureq, own resolver<br/>refusing local addresses" --> Net[ad server]
  C -- "revisit due" --> E[engine: hidden muted web view]
```

Reopened (Q17-Q30): revisits come from history, one site at a time, and the revisit view's requests are not blocked, so real ads load and are collected there. Tabs keep blocking everything. A revisit runs in its own short-lived WebView2 environment (a second data folder, `Profile-revisit`), whose only route to the network is a Rusty proxy that refuses local addresses at connect time, WebSockets included (Q28). The user's cookies are copied into that environment before the page loads and back afterwards, so the noise still reaches the user's profile (Q4). The 2026-12-29 spike showed each part works: two environments with different arguments in one process, every request of the proxied one through the proxy (loopback and WebSockets too, via `--proxy-bypass-list=<-loopback>`), and all cookies read with `GetCookies("")` and written with `AddOrUpdateCookie`. The 🛡 shield shows the active tab's blocked count and opens a widget: an internal page in the extension popup's borderless window.

```mermaid
graph LR
  T[tab request] -- blocker verdict --> H[engine request handler]
  R[revisit environment] -- "every connection" --> P["Rusty proxy: resolve, refuse local, connect to the checked address"]
  P --> Net2[sites and ads]
  H -- "blocked counts per view, coalesced 250 ms" --> C2[controller: per-tab counts, stats.json]
  C2 -- set_shield_count --> S[🛡 button]
  S -- click --> W["widget: rusty://shield in a popup window"]
  W -- getShield / togglePause / setNoise --> C2
```

The controller (browser-core) owns every rule: dedupe, the 1,000-ad cap, selection, the click queue and its pace, retries, local-address refusal of URLs, revisit due dates, settings ranges and the ASCII maps. The shell carries out I/O only, so every rule runs where the repo's tests reach it (skill rule 7).

## Code Reuse Analysis

### Existing Components to Leverage

| Component | Location | How to Use |
| --- | --- | --- |
| Companion generator | `browser-core/src/companion.rs`, `companion/cs.js`, `companion/sw.js` | `cs.js` already reports class and id names and `sw.js` already resolves the hiding selectors per frame; the worker now answers with those selectors and forwards found ads |
| Atomic stores | `browser-core/src/store.rs`, `ports::Storage` | `vault.json` saved like history (DATA-01), retried on failure (DATA-04) |
| Internal pages | `browser-core/src/internal.rs`, `rusty-browser/pages/` | `rusty://vault` is a new `Page`; the ☰ menu (MENU-01) gets "Ad Vault" |
| Settings | `browser-core/src/settings.rs`, `pages/settings.*` | New `Noise` fields with ranges, saved in `settings.json` |
| HTTP client | `ureq` 3.6 in `rusty-browser` | Clicks use an `Agent` built with `Agent::with_parts(config, connector, resolver)`: redirects off (the clicker follows them itself, to send cookies per hop) and a resolver that refuses local addresses |
| Registrable domain | `adblock::url_parser::parse_url(..).domain()` (adblock 0.14) | The page's site and an ad's network |
| Tick | `AppEvent::Tick` (15 s) and `Shell::wake_in` | `wake_in` arms the next click or revisit at its exact time |
| Hidden views | `WebEngine::create` | A new `ViewKind::Revisit`: a controller that is never shown, muted |
| Removing an extension | `ProfileOps::remove` | NOISE-16 removes AdNauseam's ID |
| History | `browser-core/src/history.rs` (at most 10,000 entries, tabs only: `browser.rs` records on a tab's `LoadFinished`) | The sites to revisit and their last visit (NOISE-13). A revisit view is not a tab, so it adds no history |
| Extension popup window | `win/popup.rs`, `ViewKind::Popup`, `WebEngine::build_popup` | The widget: the same borderless window, sized to its content, closed when it loses activation (EXTP-03); anchored under the shield instead of the Extensions button |
| Request handler | `engine/mod.rs`, `WebResourceRequested` | Counts blocked requests per tab view; a revisit view's handler skips the blocker and fails only non-`http(s)` URLs |
| Address checks | `noise::local_ip`, `noise::local_host`, the clicker's `PublicOnly` resolver | The proxy resolves with the same resolver and refuses the same addresses (NOISE-08, NOISE-20) |

### Integration Points

| System | Integration Method |
| --- | --- |
| Companion | Generated with `noise.json` (`{"port", "token"}`), rewritten at every start once the listener is bound. The 2026-12-28 spike confirmed the worker's `fetch(chrome.runtime.getURL('noise.json'), {cache: 'no-store'})` reads the rewritten file: `TOKEN AAA`, then `TOKEN BBB` after a rewrite |
| AdNauseam feature | `Browser::adnauseam()` returns `Option<Pin>`: `None` unless `set_adnauseam_pin` was called, with no fallback to `adnauseam::PIN` (`browser.rs:270`). `ensure_adnauseam`, the standby path and the pin's Remove refusal all return early on `None`. `app.rs` sets no pin, so nothing downloads AdNauseam (R1). The ADN tests that relied on the fallback call `set_adnauseam_pin(adnauseam::PIN)` (setup only; no assertion changes) |
| Cookie manager | `ICoreWebView2_2::CookieManager` from the profile's first web view; the revisit environment's own manager for the copy in and out |

## Components

### Noise state (browser-core/src/noise.rs, new)

- **Purpose**: the vault and every rule of collecting, clicking and revisiting.
- **Interfaces**:
  - `Vault { ads: Vec<Ad>, revisited: BTreeMap<String, i64> }`, serde, `vault.json`. `revisited` maps a host to its last completed revisit (serde `alias = "pages"`; the old URL keys match no host and are pruned when the vault saves, keeping only hosts in history). At most one entry per history host, so at most 10,000. `Ad { id, page, site, link, text: Option<String>, image: Option<String>, found_at, state: State, attempts }`. `State`: `Waiting`, `NotSelected`, `Excluded`, `Clicked(i64)`, `Failed`, `Skipped`.
  - `record(&mut self, page, found: Vec<Found>, now, settings, roll: f64) -> usize`: drops non-http(s) links (Edge Cases) and links whose registrable domain equals the page's (NOISE-01, Q17), dedupes on `(page, link)` within 24 h (NOISE-02), applies `Sites never clicked` (NOISE-07, `Excluded`) and the share (NOISE-06, `roll < share`), and caps at 1,000 by dropping the oldest (NOISE-03). It stamps nothing: revisits are due from history.
  - `next_click(&self) -> Option<(u64, String)>`: the `Waiting` ad with the fewest attempts, oldest first. `ads` keeps the order ads were found in, which the cap and the vault list rely on, so a retry waits behind fresh ads without being moved (NOISE-03, NOISE-10, NOISE-18).
  - `waiting(&self) -> Vec<&Ad>`: the `Waiting` ads in `next_click` order, for the vault (NOISE-21).
  - `clicked(id, Result<(), ClickError>, now)`: success sets `Clicked(now)`; `ClickError::Local` sets `Skipped` (NOISE-08); `Stopped` leaves it `Waiting` with no attempt; any other error adds an attempt, and the third sets `Failed` (NOISE-18).
  - `revisit_page(entries: &[&HistoryEntry], pick: RevisitPick) -> Option<String>`: one host's `http(s)` entries, newest first. `Latest` takes the first; `LatestNoQuery` the first whose URL has no `?`, else `https://<host>/` of the first; `Home` is `https://<host>/` of the first (NOISE-13, Q29).
  - `due_revisits(&self, history: &History, now, settings, skip: &dyn Fn(&str) -> bool) -> Vec<(String /*host*/, String /*page*/, i64 /*due_at*/)>`: groups history's `http(s)` entries by URL host, drops hosts for which `skip(host)` is true, picks each host's page with `revisit_page`, and sets `due_at = max(last_visit, revisited[host]) + days`. Sorted by `due_at`. The controller takes the first with `due_at <= now`; the vault shows the list (NOISE-13, NOISE-21). `skip` is built by the controller: the host is in `paused_hosts` (shield pauses are per host, browser.rs:1522), or the host or one of its parent domains is in `Sites never clicked`, or `local_host(host)` or a literal local IP (R11).
  - `revisited(host, now)`: stamps it. Called when a revisit completes or its page is refused as local; a revisit cut short stamps nothing, so the host stays due at the next start (NOISE-15).
  - `clear(&mut self)`: removes every ad; `revisited` is kept (NOISE-12, Q30).
  - `maps(&self, now) -> [String; 3]`: the three ASCII maps of NOISE-11, pure text.
  - `local_host(host) -> bool` and `local_ip(IpAddr) -> bool`: the lists of NOISE-08, shared by URL checks, the clicker's resolver and the proxy. `click_url_ok(url) -> bool`: `http`/`https` and not `local_host` (nor a literal local IP); used before a click and on every redirect hop.
  - `parse_set_cookie(header, request_url) -> Option<Cookie>`: RFC 6265 storage rules. Without `Domain` the cookie is host-only for the request host; with one, it is kept only if the request host equals it or ends with `.` + it, and it is not a public suffix (`adblock::url_parser` domain check). Otherwise it is dropped, so a redirect cannot plant cookies for an unrelated site.
- **Dependencies**: `adblock::url_parser` for domains.
- **Reuses**: the store pattern of `history.rs`.

### Controller (browser.rs)

- `AppEvent::Job(JobResult::AdsFound { page, ads })` calls `Vault::record` with a roll from `Clock::roll`, saves, and arms the next click. `page` is the tab's top-level URL, which the worker takes from `sender.tab.url`, not the frame's own URL, so ads from ad iframes count for the page shown (R4).
- Clicking: `click_at: i64`. On `Tick` or a wake, when `settings.noise.click` is on, nothing is in flight, and `now >= click_at`, it takes `next_click`, checks it with `click_url_ok` (a refusal is `Skipped`), and calls `Jobs::click(id, url)`; `click_at = now + interval`; `wake_in(interval)`. `JobResult::Clicked { id, result }` calls `Vault::clicked`. While clicking is off, `next_click` is never asked (NOISE-09). Switching clicking off calls `Jobs::stop_clicks()`; the clicker checks its stop flag before every hop and ends the click as `ClickError::Stopped`, which leaves the ad `Waiting` with no attempt counted, so no request leaves after the switch (R10).
- Revisits: `revisit: Option<(ViewId, String /*host*/, i64 /*opened_at*/)>`. On `Tick` or a wake, when revisits are on, none is open, `now >= revisit_at` (one start per S seconds), and either idle-only is off or `Shell::idle_ms() >= 120_000`, it takes the first due entry of `due_revisits` over `self.history` and asks `Jobs::check_public(page)` (kept from round 1: it saves starting the revisit environment for a page whose host is local). `JobResult::Public { ok: false }` stamps the host with `revisited`, so it is tried again after D days and never blocks the queue. `ok: true` calls `Engine::create(view, ViewKind::Revisit, page)`; from then on the proxy checks every connection, the page's own included. When S seconds have passed it closes the view and calls `revisited(host, now)`. A browser closed meanwhile never stamps it (NOISE-15).
- Blocked counts (NOISE-22, NOISE-24): `EngineEvent::Blocked { counts: Vec<(String, u32)> }` per view adds to that tab's `BTreeMap<host, u32>`, which the tab's `EngineEvent::LoadStarted` clears (it comes from `NavigationStarting`, top-level only, engine/mod.rs:458). Before the engine emits `LoadStarted` it flushes that view's pending delta as a `Blocked` event, so a block from the old page is counted before the clear and never against the new page (R2). Revisit views send none. The active tab's total goes to `Shell::set_shield_count(Option<u32>)`: `None` when the page is not `http(s)` or the host is paused. Every blocked request also adds to `Stats { day, blocked_today, clicked_today, blocked_all, clicked_all }`, saved as `stats.json` (a `StoreId`, flushed like the others). `JobResult::Clicked` with success adds to the clicked counters. The day is the local calendar day from `Clock::local_day(unix_ms)`; a new day zeroes the today counters.
- The widget (NOISE-23): `Action::ToggleShield` now opens a `ViewKind::Widget` view at `rusty://shield` (a `Page::Shield`), remembering the active tab as the widget's tab; a second click closes it. Its IPC is accepted like an internal page's, not a popup's size-only rule (that rule stays for extension popups). `Command::GetShield` → `Reply::Shield { page: {blocked, clicked}, today, all, top: [(host, n)] (five), clicking, waiting, next_click_at, sites_due, lists: [(title, updated_at)], paused }`. `Command::TogglePause` runs the old one-click pause (ADB-08) on the widget's tab, then closes the widget. `Command::SetNoise { key: "click" }` is the NOISE-17 setting. `OpenPage(Vault | Settings)` opens it in a new tab and closes the widget. Esc in the page sends `Command::CloseWidget`; losing activation closes it as for extension popups. "This page" clicked counts the vault ads whose `page` is the widget tab's URL and whose state is `Clicked`.
- `rusty://vault` (NOISE-21): `Reply::Vault` adds `waiting: Vec<VaultRow>` (the `waiting()` order), `next_click_at: Option<i64>` (`None` while clicking is off), `due: Vec<{site, page, due_at}>` and `revisits_on`.
- On `Listed`, if `adnauseam::PIN.id` is in the listing it calls `profile.remove` once (NOISE-16).
- `rusty://vault`: `Command::GetVault`, `Reply::Vault { rows, maps, clicked, sites, .. }`, `Command::ClearVault` (after `Shell::confirm` with "Remove every collected ad from the vault? Revisits keep their dates.", which calls `Vault::clear`, NOISE-12).
- Settings: `Command::SetNoise { .. }`, validated against the ranges of NOISE-17, answered with `Reply::FilterLists`'s pattern: an error string, old values kept.

### Ports (ports.rs, fakes.rs)

- `Jobs::click(&mut self, id: u64, url: String)`: completes with `JobResult::Clicked { id, result: Result<(), ClickError> }`, `ClickError` being `Local`, `Stopped` or `Failed(String)`.
- `Jobs::stop_clicks(&mut self)` and `Jobs::check_public(&mut self, url: String)` (unchanged), which completes with `JobResult::Public { url, ok }`.
- `EngineEvent::Blocked { counts: Vec<(String /*host*/, u32)> }` (NOISE-22, NOISE-24).
- `Shell::idle_ms(&self) -> u64`: time since the last input while Rusty is the foreground app, or since Rusty stopped being the foreground app.
- `ViewKind::Revisit`, and `ViewKind::Widget`: an internal page in the popup's borderless window, anchored under the shield button (R12).
- `Shell::set_shield_count(&mut self, count: Option<u32>)` (NOISE-22).
- `Clock::local_day(&self, unix_ms: i64) -> i64`: days since 1970-01-01 in local time (the shell uses `GetTimeZoneInformation`'s bias; fakes return UTC days plus a set offset) (NOISE-24).
- A random roll: add `fn roll(&self) -> f64` to `Clock` (it is borrowed shared; the shell keeps its generator in a `Cell`, and fakes return a set value).

### Companion (companion/cs.js, companion/sw.js, companion.rs)

- `sw.js`: after `insertCSS` succeeds, it answers the message (`sendResponse`) with the inserted selectors. On `{ads, page}` from `cs.js` it reads `noise.json` and posts `{page, ads}` to `http://127.0.0.1:<port>/ads` with the header `X-Rusty-Noise: <token>`. It does nothing while `noise.json` is missing.
- `cs.js` runs in every frame (`all_frames: true`). For the selectors in the reply, which it keeps for the frame's life, it runs `document.querySelectorAll(sel)` per selector inside `try`, and does so again at most once a second after a mutation batch. For each element not yet recorded it finds its link (`closest('a[href]')`, else the first `a[href]` inside) and its text (`innerText`, trimmed to 200) or else its first image's `currentSrc`. It sends `{ads}`. Only elements whose ad was sent go into a `WeakSet`; one with no link yet is looked at again on later passes, so an ad whose link arrives after the slot is hidden is still recorded (R5). It works in the isolated world: no attribute, element or global reaches the page (N2).
- `companion.rs`: `noise.json` is not part of a generation's files. The controller holds the channel (`Browser::set_noise_channel`, given the port and secret at start, once the listener binds) and writes `noise.json` into a generation folder (`write_channel`) right before every `profile.add` of the companion, and into `companion::current(..)` when the channel is set, so the folder always has it when it is added (R12).

### Shell (rusty-browser)

- `noise_server.rs` (new): one thread with `TcpListener::bind("127.0.0.1:0")`. Per connection: read at most 64 KiB, require `POST /ads` and the header equal to the token (NOISE-04), parse JSON, send `AppEvent::Job(AdsFound)` through the event sink, answer `204`. Anything else gets `404` and is closed. The token is 32 random bytes in hex, made once and stored in `data/noise-token`.
- `clicker.rs` (new): `Clicker` is owned by the shell's `Jobs` implementation on the UI thread. It holds the `ICoreWebView2CookieManager` and the User-Agent, both taken from the first tab's web view when `WebEngine` creates it (`WebEngine::cookie_manager()`), an `Arc<AtomicBool>` stop flag, and the `ureq::Agent`. A click is a state machine driven by `Msg::Click(ClickStep)` posted through the existing `EventSink` to the UI loop; each network step runs on a short-lived `std::thread` that sends its `ClickStep` back the same way. Only one click is in flight (the controller's rule), so a step needs no lock beyond the flag (R11). The steps:
  1. UI thread: `CookieManager.GetCookies(url)` builds the `Cookie` header.
  2. Worker thread: a `GET` with that header and the browser's User-Agent (`ICoreWebView2Settings2::UserAgent`, read once). The agent has `max_redirects(0)`, `proxy(None)` so no environment proxy is used (R7), a 20 s global timeout, and a resolver that wraps `DefaultResolver` and fails with `ClickError::Local` when any address is `noise::local_ip`. It reads at most 256 KiB and returns status, `Location` and the `Set-Cookie` values.
  3. UI thread: each `Set-Cookie` goes through `noise::parse_set_cookie` (browser-core: name, value, Domain, Path, Expires or Max-Age, Secure, HttpOnly, SameSite) to `CreateCookie`, its properties, then `AddOrUpdateCookie`. A 3xx with `Location` repeats from 1 with the resolved URL, up to 10 hops, after `noise::click_url_ok` accepts it (a refusal ends the click as `Local`, R7). The result goes back as `JobResult::Clicked`.
- `engine`, revisit environment (NOISE-13, NOISE-19, NOISE-20, Q28):
  - `ViewKind::Revisit` creates, on first use, a second `WebContext` on `<data>/Profile-revisit` with browser arguments `--mute-audio --proxy-server=http://127.0.0.1:<proxy port> --proxy-bypass-list=<-loopback>`, the companion added to its profile (`AddBrowserExtension` with the current generation folder), and one hidden window. The view is never made visible and is muted with `ICoreWebView2_8::SetIsMuted(true)`. When the revisit view closes, the environment's controller and window are dropped, so its browser processes exit between revisits.
  - Cookies: before `Navigate`, every cookie of the main profile (`GetCookies("")`) is written into the revisit profile with `AddOrUpdateCookie`; after S seconds and before closing, every cookie of the revisit profile is written back into the main profile. A cookie deleted during the revisit is not deleted in the main profile. The main profile's cookie store is read through a tab's web view, and a closed web view's store stops answering (0x8007139F, live 2026-12-31), so closing that tab takes the store again from another open tab; the same goes for the profile handle extensions use.
  - The request handler of a revisit view does not ask the blocker (NOISE-19) and fails only URLs that are not `http(s)` (`SetUri(BLOCKED_URI)`); everything else is the proxy's job. Requests from service and shared workers are always given to the blocker in tab views, whatever view raises them, so a worker a revisit registered cannot load a blocked ad in a tab (N6, R8; the 2026-12-29 spike showed worker requests arrive with source kind `SERVICE_WORKER` in the registering view's handler).
  - Revisit views also: cancel `DownloadStarting`, `SetAreDefaultScriptDialogsEnabled(false)`, deny `PermissionRequested`, cancel `BasicAuthenticationRequested` and `NewWindowRequested` (N5, R9).
- `proxy.rs` (new, NOISE-20): one thread with `TcpListener::bind("127.0.0.1:0")`, started with the revisit environment and stopped with it. Per connection (at most 32 at once; more are closed): read the request line and headers (at most 16 KiB). `CONNECT host:port` (HTTPS and WebSockets over TLS) and absolute-form requests (`http://`, `ws://` upgrades) are accepted; anything else gets `400`. The host is resolved with the clicker's `PublicOnly` resolver; when it is `local_host`, or any resolved address is `local_ip`, the answer is `403` and nothing is contacted. Otherwise the proxy connects to the first resolved address itself, never resolving again, so a name that answers public and then local cannot slip through (DNS rebinding, R6). A `CONNECT` gets `200` and the two sockets are piped; an absolute-form request is rewritten to origin form and piped. Idle tunnels close after 60 s. A page whose own host is refused simply fails to load; the revisit closes after S seconds and stamps its host as usual.
- `engine`, widget (R12): `ViewKind::Widget` builds like `build_popup` but with the internal-page protocol and IPC route of a tab (`with_custom_protocol`, `with_https_scheme`, as `build`), and `popup::place` anchors it under the shield.
- `win`: `set_shield_count` sets the shield's text to `🛡 N` (`99+` above 99), or `🛡` alone. `popup::place` takes the anchor button (Extensions for `Popup`, the shield for `Widget`).
- `win`: `idle_ms` uses `GetLastInputInfo` while the main window is the foreground window, and the time since `WM_ACTIVATEAPP(false)` otherwise.

### Pages

- `vault.html`/`vault.js`: totals, the three maps in `<pre>` blocks, the list (newest first), and "Clear vault" (ads only, NOISE-12).
- `settings.html`/`settings.js`: the "Ad noise" section of NOISE-17.
- ☰ menu: "Ad Vault" between Bookmarks and Extensions.
- `vault.html`/`vault.js`, reopened: "Waiting to be clicked" (the queue with the next click's time, or "clicking is off") and "Sites to revisit" (site, page, due date, or "revisits are off") above the maps (NOISE-21).
- `shield.html`/`shield.js` (new, `Page::Shield`): the counters table (This page / Today / All time × blocked / clicked), the top five blocked domains, noise status, the two switches, the two links and the lists with their last update (NOISE-23, NOISE-24). Plain HTML, no external resources, under the internal pages' CSP (SEC-02).

## Data Models

```rust
#[derive(Serialize, Deserialize)]
pub struct Ad {
    pub id: u64,
    pub page: String,
    pub site: String,
    pub link: String,
    pub text: Option<String>,
    pub image: Option<String>,
    pub found_at: i64,
    pub state: State,
    pub attempts: u8,
}
// `Default` is written by hand with the values below, and the struct is
// `#[serde(default)]`, so a settings.json from before this feature loads with
// clicking and revisits on and in-range numbers; `sanitized()` resets any
// out-of-range value to its default (R3).
#[derive(Serialize, Deserialize)]
pub struct NoiseSettings {
    pub click: bool,           // true
    pub interval_secs: u32,    // 30, 5..=3600
    pub share_percent: u8,     // 100, 0..=100
    pub never_click: Vec<String>,
    pub revisit: bool,         // true
    pub revisit_every_days: u32, // 1 (Q27), 1..=365. Renamed from `revisit_days`, whose
                                 // stored 7 was the old default the user never chose: the old
                                 // key is ignored, so Q27's 1 applies to existing profiles (R4)
    pub revisit_page: RevisitPick, // Latest (Q29); LatestNoQuery, Home
    pub revisit_secs: u32,     // 60, 10..=600
    pub idle_only: bool,       // false
}
```

## Error Handling Strategy

| Error Scenario | Handling | User Impact |
| --- | --- | --- |
| The listener cannot bind | Log a warning and do not write `noise.json`; the worker posts nothing | No ads collected this session; hiding works |
| `vault.json` unreadable | Empty vault plus a warning (DATA-02) | History of ads lost |
| A click fails | An attempt is counted, retried at a later turn, `Failed` after 3 (NOISE-18) | Shown as "failed" in the vault |
| A resolved address is local | `Skipped` (NOISE-08) | "skipped: local address" |
| The cookie manager errors | The hop goes without cookies or without storing them, and a warning is logged | That click adds less noise |
| A malformed `Set-Cookie` | Skipped | None |
| A revisit's host cannot be resolved | The proxy answers `502`; the page fails to load, is closed after S seconds and its host stamped | That site adds no ads today |
| The proxy cannot bind, or the revisit environment fails to start | No revisit starts this session; a warning is logged | No revisits until restart |
| A cookie copy fails | The revisit still runs; a warning is logged | That revisit adds less noise |
| `stats.json` unreadable | Counters start at zero plus a warning (DATA-02) | Counts restart |

## Must never

| # | Mechanism |
| --- | --- |
| N1 | Three layers, every hop included: `click_url_ok` on the ad's link and on each `Location`; the shell's resolver at connect time; and no proxy (`proxy(None)`). The controller refuses URLs whose host is `local_host` or a literal local IP before calling `Jobs::click`. The shell's ureq resolver checks every resolved address with `local_ip` at connect time, per hop, so a public name that resolves to a local address, or a redirect to one, fails as `Local` (closes DNS rebinding). Revisits: see N1 (reopened) |
| N2 | Collection runs only in the companion's isolated world (`cs.js`) and worker; nothing is written into the page. The channel requires the 32-byte token, which only the companion's files and `data/noise-token` hold. A page that guesses the port still gets `404` without it, and pages cannot read extension files |
| N3 | `Ad` has only text fields; `cs.js` sends `currentSrc` as a string, never image data |
| N4 | `Jobs::click` is called only from the click turn with a vault ad's link, and only while `settings.noise.click` is true. Redirect hops follow only `Location` from that request's own responses |
| N5 | `ViewKind::Revisit` is never shown, never in the tab strip, is muted on creation, and cancels downloads, script dialogs, permission and authentication prompts and new windows |
| N1 (reopened) | Revisits run in their own environment whose only network route is the Rusty proxy (`--proxy-server`, with `<-loopback>` so loopback is proxied too). The proxy resolves each host once, refuses local names and addresses, and connects to the checked address itself: every connection, WebSockets included, and no DNS-rebinding window. Non-`http(s)` URLs are failed in the request handler |
| N6 | The blocker is skipped only in the revisit environment, a separate WebView2 environment that has no tabs; every request in the main environment, worker requests included, goes to the blocker |

## Risks

- A page can scan loopback ports and find an open one; it cannot tell what it is (404, no banner). Accepted.
- `innerText` on a large hidden subtree is costly. `cs.js` caps elements per message at 50 and text at 200 characters.
- WebView2's cookie manager is per profile, and the click shares it, which is the point (Q4).
- A revisit runs the site's trackers in the background with the user's cookies, which Q18 and Q26 accepted; it is one page at a time, at most once a day per site.
- A revisit starts a second set of browser processes for S seconds; the memory goal (+400 MB while open, Q31) covers it and is measured.
- Ads in frames (NOISE-25): the companion's content script already runs in every frame. In a subframe it gathers the cross-site `http(s)` links (at most 20 per frame, each once) and sends them with the frame's address (`location.ancestorOrigins[0]` for an `about:blank` or `srcdoc` frame); the worker posts them with the tab's page as today. The core files such an ad only while a revisit is open and the post's page is on the revisit's site, and only when the blocker would block the frame's address or the link as a subframe of the page; everything else is dropped. Tabs never load ad frames, so their posts are dropped by the same rule; the cost there is one loopback post per cross-site-linking frame. Ad-disclosure links (Google's "Why this ad?" and help pages, AdChoices, opt-out pages) are dropped: they sit in every ad frame and are not ads. The revisit environment loads its own copy of the companion generation (`Companion-revisit/<generation>`, beside its profile) whose `noise.json` carries a second secret, made at each start; the channel drops every framed link from a post that carries the tabs' secret, so a tab never files one even while its site is being revisited. Lazy ad slots load only when scrolled near, so the hidden revisit page is scrolled down most of a screen every 2.5 s, eight screens at most; it fetches no images, video, audio or fonts, which nobody sees and an ad's link does not need (C3). Showing the page in a window off every screen was tried and cost about 165 MB more with no more ads: a hidden page fills as well once the site's consent cookie is there. WebView2 refuses a new environment on the revisit profile while the last one's browser is still exiting (`0x8007139F`), so a closed revisit's environment is kept 20 s and reused by a revisit right after it. WebRTC's STUN packets are UDP, which the proxy never carries, and WebView2 ignores Chromium's `--force-webrtc-ip-handling-policy`, so a script installed with `AddScriptToExecuteOnDocumentCreated` removes `RTCPeerConnection` and its companions from every document of a revisit page, frames included, before any page script runs; the revisit is not opened if it cannot be installed. The revisit profile keeps its cookies between revisits, so they are all deleted before the user's are copied in: a cookie the user's profile has since lost (a logout) is not copied back home. Measured on www.accuweather.com: real `googleadservices.com/pagead/aclk` links collected from Google's safeframe and clicked; a profile without the site's consent cookie gets no ads filled.
- Copying every cookie in and out takes a moment per revisit; a profile with tens of thousands of cookies makes it slower, not wrong.
- Admiral-style anti-adblock (weather.com) is not addressed here: filter-lists' known limitation.

## The revisit list (Q32-Q34: NOISE-13, NOISE-26, NOISE-27)

- The engine's block tally (`engine/blocked.rs`) also counts blocked `sub_frame` requests; `EngineEvent::Blocked` gains `frames: u32`.
- On a tab's `Blocked` with `frames > 0`, the controller puts the host of the tab's page on `Vault.ad_sites` (host -> tries left, `#[serde(default)]`, so an older vault reads with an empty list) with 3 tries, unless the host is paused, in "Sites never clicked" or local. Revisit views have no tab, so their blocks never add a site.
- `Vault::due_revisits` considers only hosts on `ad_sites`; the page is still picked from history (Q29), so a site with no `http(s)` history entry left is not revisited.
- The controller notes whether `vault.record` filed at least one ad while a revisit of that host was open. When the revisit completes its full time, `Vault::revisit_done(host, found)` resets the tries to 3 when `found`, else takes one away and drops the host at 0. A revisit cut short or refused as local does not count (NOISE-15).
- The existing list built from history is not carried over: after this change the list starts empty and fills as tabs block ad frames.

## Real clicks (Q35-Q37: NOISE-05, NOISE-18, NOISE-28, NOISE-29)

- Measured (spike, 2026-12-29): a DevTools `Input.dispatchMouseEvent` press and release on a *hidden* web view reaches no frame; on a *shown* one it opens the link inside a cross-site frame, sent by Chromium with the frame as referrer and `Sec-Fetch-User: ?1`. A DevTools `Page.navigate` with `referrer` is sent with the referrer (cut to its origin by the default referrer policy, as a real click's is) and `Sec-Fetch-User: ?1`.
- `WebEngine::devtools(view, method, params)` runs one DevTools command (`CallDevToolsProtocolMethod`) and pumps until it answers.
- Revisit views are parented to a window far off every screen (no taskbar button, never activated, the one removed in d758b8a) and stay hidden; for a NOISE-28 click the view is shown for the press and release and hidden again 1 s later, so the extra rendering cost lasts about a second per click. The frame is found by a script in the top document: the first `iframe` whose `src` origin is the ad's frame origin (`Found.frame`), scrolled into view; for an ad in the page itself, the first `a` whose `href` is the link. The click goes to the centre of its `getBoundingClientRect()`.
- Revisit pages hide ad slots like a tab, and the worker lifts that hiding (`removeCSS`) 8 s after it applied it, so the slot is laid out before the click at 10 s. Measured live on www.accuweather.com (2026-12-30): with the slots never hidden (the first S14 build) Google filled none in four revisits; hidden then lifted, it filled them and four clicks landed on the advertiser (go.crowdstrike.com).
- A companion generation is written again at start-up when its `sw.js` or `cs.js` differs from the build's (`companion::is_current_code`): a kept profile otherwise runs an older build's page scripts until its lists change (found by the same live run).
- A revisit view's `NewWindowRequested` (an ad with `target=_blank` or `window.open`) is refused as now, and the controller loads its URL in the same revisit view.
- NOISE-05's click view is a revisit-kind view (`ViewKind::Revisit`, the revisit environment and its proxy, cookies in and out, no tab) loaded with `about:blank` then `Page.navigate` to the link with `referrer` = the ad's page. It is never opened while a revisit is open, and a revisit never starts while it is open: one revisit-environment page at a time.
- The controller keeps the click in flight (`clicking`, the ad id, the link, the page, the open time); 10 s after the load starts it asks the engine for the view's address (the last `UrlChanged`), closes the view and applies NOISE-29. `ClickError` keeps its local-address case for NOISE-08 (checked before the view opens, and by the proxy for every hop).
- The shell clicker (`clicker.rs`, ureq) is removed with its User-Agent code. The main profile's cookie access moves to `engine/revisit.rs`, which copies cookies for revisits and clicks, and the public-address check run before a revisit (`resolves_public`) moves to `net.rs`.
- `Ad` gains `#[serde(default)] landing: Option<String>`; the vault page shows "clicked <time> - <landing>".
- Memory: a click view is one page load for 10 s every N seconds while ads wait; C3's limit (+400 MB while open) applies to it as to a revisit.
- What counts as an ad (seen live on a copy of the user's profile, 2026-12-30): a hidden box gives every link it holds, since widgets (Outbrain) carry several ads with their "What is this?" first. Outside an ad frame a link is an ad only when the lists block it (ad networks' click hosts are listed; a hidden cookie banner's privacy pages are not). Disclosure and consent-manager pages never count. A network link whose `adurl` leads back to the page's own site is a house ad and is skipped (Genius filled its Google slots with its own promos). Ads are taken only from a page a tab shows or the revisit's site, never from a click's landing page.
- A frame an ad tag wrote into from the page (`frameElement` reachable) reports no frame address, since it shows the page's; its ad is clicked by its link, searched in same-origin frames at any depth.
