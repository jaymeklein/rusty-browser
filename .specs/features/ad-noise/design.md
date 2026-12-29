# Ad Noise Design

**Spec**: `.specs/features/ad-noise/spec.md`
**Status**: Approved
**Reviewed**: review.md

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

### Integration Points

| System | Integration Method |
| --- | --- |
| Companion | Generated with `noise.json` (`{"port", "token"}`), rewritten at every start once the listener is bound. The 2026-12-28 spike confirmed the worker's `fetch(chrome.runtime.getURL('noise.json'), {cache: 'no-store'})` reads the rewritten file: `TOKEN AAA`, then `TOKEN BBB` after a rewrite |
| AdNauseam feature | `Browser::adnauseam()` returns `Option<Pin>`: `None` unless `set_adnauseam_pin` was called, with no fallback to `adnauseam::PIN` (`browser.rs:270`). `ensure_adnauseam`, the standby path and the pin's Remove refusal all return early on `None`. `app.rs` sets no pin, so nothing downloads AdNauseam (R1). The ADN tests that relied on the fallback call `set_adnauseam_pin(adnauseam::PIN)` (setup only; no assertion changes) |
| Cookie manager | `ICoreWebView2_2::CookieManager` from the profile's first web view |

## Components

### Noise state (browser-core/src/noise.rs, new)

- **Purpose**: the vault and every rule of collecting, clicking and revisiting.
- **Interfaces**:
  - `Vault { ads: Vec<Ad>, pages: BTreeMap<String, i64> }`, serde, `vault.json`. `pages` holds only pages some ad in `ads` came from: dropping an ad (cap or Clear) drops its page when no other ad has it, so `pages` is at most 1,000 entries (R9). `Ad { id, page, site, link, text: Option<String>, image: Option<String>, found_at, state: State, attempts }`. `State`: `Waiting`, `NotSelected`, `Excluded`, `Clicked(i64)`, `Failed`, `Skipped`. `pages` maps a page URL to its last load or revisit time.
  - `record(&mut self, page, found: Vec<Found>, now, settings, roll: f64) -> usize`: drops non-http(s) links (Edge Cases), dedupes on `(page, link)` within 24 h (NOISE-02), applies `Sites never clicked` (NOISE-07, `Excluded`) and the share (NOISE-06, `roll < share`), caps at 1,000 by dropping the oldest (NOISE-03), and stamps `pages[page] = now`.
  - `next_click(&self) -> Option<(u64, String)>`: the oldest `Waiting` ad.
  - `clicked(id, Result<(), ClickError>, now)`: success sets `Clicked(now)`; `ClickError::Local` sets `Skipped` (NOISE-08); any other error adds an attempt, and the third sets `Failed` (NOISE-18). `ads` keeps the order ads were found in, which the cap and the vault list rely on: `next_click` takes the waiting ad with the fewest attempts, oldest first, so a retry waits behind fresh ads without being moved (NOISE-03, NOISE-10, NOISE-18; verification finding 2).
  - `due_revisit(&self, now, days) -> Option<String>`: the oldest page with `pages[page] + days <= now`.
  - `revisited(page, now)`: stamps `pages[page] = now`; called when a revisit completes, never when it starts (R2). `drop_page(page)`: removes a page that may not be revisited (R8). While a revisit is open the vault holds its page (`set_revisiting`, not saved), and `record` does not stamp that page, so ads found during the revisit leave it due if the revisit is cut short (NOISE-15, R2; verification finding 1).
  - `maps(&self, now) -> [String; 3]`: the three ASCII maps of NOISE-11, pure text.
  - `local_host(host) -> bool` and `local_ip(IpAddr) -> bool`: the lists of NOISE-08, shared by URL checks and the shell's resolver. `click_url_ok(url) -> bool`: `http`/`https` and not `local_host` (nor a literal local IP); used by the controller before a click and by the clicker on every redirect hop (R7).
  - `parse_set_cookie(header, request_url) -> Option<Cookie>`: RFC 6265 storage rules. Without `Domain` the cookie is host-only for the request host; with one, it is kept only if the request host equals it or ends with `.` + it, and it is not a public suffix (`adblock::url_parser` domain check). Otherwise it is dropped, so a redirect cannot plant cookies for an unrelated site (R6).
- **Dependencies**: `adblock::url_parser` for domains.
- **Reuses**: the store pattern of `history.rs`.

### Controller (browser.rs)

- `AppEvent::Job(JobResult::AdsFound { page, ads })` calls `Vault::record` with a roll from `Clock::roll`, saves, and arms the next click. `page` is the tab's top-level URL, which the worker takes from `sender.tab.url`, not the frame's own URL, so ads from ad iframes count for the page shown (R4).
- Clicking: `click_at: i64`. On `Tick` or a wake, when `settings.noise.click` is on, nothing is in flight, and `now >= click_at`, it takes `next_click`, checks it with `click_url_ok` (a refusal is `Skipped`), and calls `Jobs::click(id, url)`; `click_at = now + interval`; `wake_in(interval)`. `JobResult::Clicked { id, result }` calls `Vault::clicked`. While clicking is off, `next_click` is never asked (NOISE-09). Switching clicking off calls `Jobs::stop_clicks()`; the clicker checks its stop flag before every hop and ends the click as `ClickError::Stopped`, which leaves the ad `Waiting` with no attempt counted, so no request leaves after the switch (R10).
- Revisits: `revisit: Option<(ViewId, i64)>`. On `Tick` or a wake, when revisits are on, none is open, `now >= revisit_at` (one start per S seconds), and either idle-only is off or `Shell::idle_ms() >= 120_000`, it takes `due_revisit` and asks `Jobs::check_public(url)`, which resolves the host off the UI thread with the clicker's resolver. `JobResult::Public { url, ok }`: when not ok, `drop_page` removes the page and the next due page is tried at the next turn, so a refused page never blocks the queue (R8). When ok, it creates `ViewKind::Revisit` at that URL and wakes in S seconds; when S has passed it closes the view and calls `revisited(page, now)`. A browser closed meanwhile never stamps it, so the page stays due at the next start (NOISE-15, R2).
- On `Listed`, if `adnauseam::PIN.id` is in the listing it calls `profile.remove` once (NOISE-16).
- `rusty://vault`: `Command::GetVault`, `Reply::Vault { rows, maps, clicked, sites }`, `Command::ClearVault` (after `Shell::confirm`, NOISE-12).
- Settings: `Command::SetNoise { .. }`, validated against the ranges of NOISE-17, answered with `Reply::FilterLists`'s pattern: an error string, old values kept.

### Ports (ports.rs, fakes.rs)

- `Jobs::click(&mut self, id: u64, url: String)`: completes with `JobResult::Clicked { id, result: Result<(), ClickError> }`, `ClickError` being `Local`, `Stopped` or `Failed(String)`.
- `Jobs::stop_clicks(&mut self)` (R10) and `Jobs::check_public(&mut self, url: String)`, which completes with `JobResult::Public { url, ok }` (R8).
- `Shell::idle_ms(&self) -> u64`: time since the last input while Rusty is the foreground app, or since Rusty stopped being the foreground app.
- `ViewKind::Revisit`.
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
- `engine`: `ViewKind::Revisit` creates a controller that is never made visible, and calls `ICoreWebView2_8::SetIsMuted(true)`. It is skipped by tab and popup layout.
- `win`: `idle_ms` uses `GetLastInputInfo` while the main window is the foreground window, and the time since `WM_ACTIVATEAPP(false)` otherwise.

### Pages

- `vault.html`/`vault.js`: totals, the three maps in `<pre>` blocks, the list (newest first), and "Clear vault".
- `settings.html`/`settings.js`: the "Ad noise" section of NOISE-17.
- ☰ menu: "Ad Vault" between Bookmarks and Extensions.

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
    pub revisit_days: u32,     // 7, 1..=365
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

## Must never

| # | Mechanism |
| --- | --- |
| N1 | Three layers, every hop included: `click_url_ok` on the ad's link and on each `Location`; the shell's resolver at connect time; and no proxy (`proxy(None)`). The controller refuses URLs whose host is `local_host` or a literal local IP before calling `Jobs::click`. The shell's ureq resolver checks every resolved address with `local_ip` at connect time, per hop, so a public name that resolves to a local address, or a redirect to one, fails as `Local` (closes DNS rebinding). Revisits load only pages the vault recorded from real page loads, and each goes through `check_public`, the same resolver, before its view is created |
| N2 | Collection runs only in the companion's isolated world (`cs.js`) and worker; nothing is written into the page. The channel requires the 32-byte token, which only the companion's files and `data/noise-token` hold. A page that guesses the port still gets `404` without it, and pages cannot read extension files |
| N3 | `Ad` has only text fields; `cs.js` sends `currentSrc` as a string, never image data |
| N4 | `Jobs::click` is called only from the click turn with a vault ad's link, and only while `settings.noise.click` is true. Redirect hops follow only `Location` from that request's own responses |
| N5 | `ViewKind::Revisit` is never shown, never in the tab strip, and is muted on creation |

## Risks

- A page can scan loopback ports and find an open one; it cannot tell what it is (404, no banner). Accepted.
- `innerText` on a large hidden subtree is costly. `cs.js` caps elements per message at 50 and text at 200 characters.
- WebView2's cookie manager is per profile, and the click shares it, which is the point (Q4).
