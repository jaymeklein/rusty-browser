# Ad Noise Design

**Spec**: `.specs/features/ad-noise/spec.md`
**Status**: Draft
**Reviewed**: dispatched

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
| AdNauseam feature | `app.rs` no longer sets a pin, so `adnauseam_pin` stays `None` and the standby path never runs. The ADN code and its tests stay as they are; they set their own pin |
| Cookie manager | `ICoreWebView2_2::CookieManager` from the profile's first web view |

## Components

### Noise state (browser-core/src/noise.rs, new)

- **Purpose**: the vault and every rule of collecting, clicking and revisiting.
- **Interfaces**:
  - `Vault { ads: Vec<Ad>, pages: BTreeMap<String, i64> }`, serde, `vault.json`. `Ad { id, page, site, link, text: Option<String>, image: Option<String>, found_at, state: State, attempts }`. `State`: `Waiting`, `NotSelected`, `Excluded`, `Clicked(i64)`, `Failed`, `Skipped`. `pages` maps a page URL to its last load or revisit time.
  - `record(&mut self, page, found: Vec<Found>, now, settings, roll: f64) -> usize`: drops non-http(s) links (Edge Cases), dedupes on `(page, link)` within 24 h (NOISE-02), applies `Sites never clicked` (NOISE-07, `Excluded`) and the share (NOISE-06, `roll < share`), caps at 1,000 by dropping the oldest (NOISE-03), and stamps `pages[page] = now`.
  - `next_click(&self) -> Option<(u64, String)>`: the oldest `Waiting` ad.
  - `clicked(id, Result<(), ClickError>, now)`: success sets `Clicked(now)`; `ClickError::Local` sets `Skipped` (NOISE-08); any other error adds an attempt, and the third sets `Failed` (NOISE-18).
  - `due_revisit(&self, now, days) -> Option<String>`: the oldest page with `pages[page] + days <= now`.
  - `maps(&self, now) -> [String; 3]`: the three ASCII maps of NOISE-11, pure text.
  - `local_host(host) -> bool` and `local_ip(IpAddr) -> bool`: the lists of NOISE-08, shared by URL checks and the shell's resolver.
- **Dependencies**: `adblock::url_parser` for domains.
- **Reuses**: the store pattern of `history.rs`.

### Controller (browser.rs)

- `AppEvent::Job(JobResult::AdsFound { page, ads })` calls `Vault::record` with a roll from the shell's random port, saves, and arms the next click.
- Clicking: `click_at: i64`. On `Tick` or a wake, when `settings.noise.click` is on, nothing is in flight, and `now >= click_at`, it takes `next_click`, checks the URL's host with `local_host`, and calls `Jobs::click(id, url)`; `click_at = now + interval`; `wake_in(interval)`. `JobResult::Clicked { id, result }` calls `Vault::clicked`. While clicking is off, `next_click` is never asked (NOISE-09).
- Revisits: `revisit: Option<(ViewId, i64)>`. On `Tick` or a wake, when revisits are on, none is open, `now >= revisit_at` (one start per S seconds), and either idle-only is off or `Shell::idle_ms() >= 120_000`, it takes `due_revisit`, creates `ViewKind::Revisit` at that URL, stamps `pages[page] = now`, and wakes in S seconds. When S has passed it closes the view. Closing the browser drops it (NOISE-15): nothing is stamped before the view opens, so the page stays due.
- On `Listed`, if `adnauseam::PIN.id` is in the listing it calls `profile.remove` once (NOISE-16).
- `rusty://vault`: `Command::GetVault`, `Reply::Vault { rows, maps, clicked, sites }`, `Command::ClearVault` (after `Shell::confirm`, NOISE-12).
- Settings: `Command::SetNoise { .. }`, validated against the ranges of NOISE-17, answered with `Reply::FilterLists`'s pattern: an error string, old values kept.

### Ports (ports.rs, fakes.rs)

- `Jobs::click(&mut self, id: u64, url: String)`: completes with `JobResult::Clicked`.
- `Shell::idle_ms(&self) -> u64`: time since the last input while Rusty is the foreground app, or since Rusty stopped being the foreground app.
- `ViewKind::Revisit`.
- A random roll: add `fn roll(&self) -> f64` to `Clock` (it is borrowed shared; the shell keeps its generator in a `Cell`, and fakes return a set value).

### Companion (companion/cs.js, companion/sw.js, companion.rs)

- `sw.js`: after `insertCSS` succeeds, it answers the message (`sendResponse`) with the inserted selectors. On `{ads, page}` from `cs.js` it reads `noise.json` and posts `{page, ads}` to `http://127.0.0.1:<port>/ads` with the header `X-Rusty-Noise: <token>`. It does nothing while `noise.json` is missing.
- `cs.js`: for the selectors in the reply, it runs `document.querySelectorAll(sel)` per selector inside `try` and, for each element not seen before, finds its link (`closest('a[href]')`, else the first `a[href]` inside) and its text (`innerText`, trimmed to 200) or else its first image's `currentSrc`. It sends `{ads, page: location.href}`. It works in the isolated world: no attribute, element or global reaches the page (N2). Seen elements are tracked in a `WeakSet`.
- `companion.rs`: `noise.json` is not part of a generation. `noise::write_channel(companion_dir, port, token)` writes it into the current generation folder at start and after each new generation.

### Shell (rusty-browser)

- `noise_server.rs` (new): one thread with `TcpListener::bind("127.0.0.1:0")`. Per connection: read at most 64 KiB, require `POST /ads` and the header equal to the token (NOISE-04), parse JSON, send `AppEvent::Job(AdsFound)` through the event sink, answer `204`. Anything else gets `404` and is closed. The token is 32 random bytes in hex, made once and stored in `data/noise-token`.
- `clicker.rs` (new): a `Jobs::click` runs a hop loop on the UI thread with a worker thread:
  1. UI thread: `CookieManager.GetCookies(url)` builds the `Cookie` header.
  2. Worker thread: a `GET` with that header and the browser's User-Agent (`ICoreWebView2Settings2::UserAgent`, read once). The agent has `max_redirects(0)`, a 20 s global timeout, and a resolver that wraps `DefaultResolver` and fails with `ClickError::Local` when any address is `noise::local_ip`. It reads at most 256 KiB and returns status, `Location` and the `Set-Cookie` values.
  3. UI thread: each `Set-Cookie` goes through `noise::parse_set_cookie` (browser-core: name, value, Domain, Path, Expires or Max-Age, Secure, HttpOnly, SameSite) to `CreateCookie`, its properties, then `AddOrUpdateCookie`. A 3xx with `Location` repeats from 1 with the resolved URL, up to 10 hops. The result goes back as `JobResult::Clicked`.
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
#[derive(Serialize, Deserialize, Default)]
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
| N1 | Two layers. The controller refuses URLs whose host is `local_host` or a literal local IP before calling `Jobs::click`. The shell's ureq resolver checks every resolved address with `local_ip` at connect time, per hop, so a public name that resolves to a local address, or a redirect to one, fails as `Local` (closes DNS rebinding). Revisits load only pages the vault recorded from real page loads, and their URL host goes through the same `local_host` check before the view is created |
| N2 | Collection runs only in the companion's isolated world (`cs.js`) and worker; nothing is written into the page. The channel requires the 32-byte token, which only the companion's files and `data/noise-token` hold. A page that guesses the port still gets `404` without it, and pages cannot read extension files |
| N3 | `Ad` has only text fields; `cs.js` sends `currentSrc` as a string, never image data |
| N4 | `Jobs::click` is called only from the click turn with a vault ad's link, and only while `settings.noise.click` is true. Redirect hops follow only `Location` from that request's own responses |
| N5 | `ViewKind::Revisit` is never shown, never in the tab strip, and is muted on creation |

## Risks

- A page can scan loopback ports and find an open one; it cannot tell what it is (404, no banner). Accepted.
- `innerText` on a large hidden subtree is costly. `cs.js` caps elements per message at 50 and text at 200 characters.
- WebView2's cookie manager is per profile, and the click shares it, which is the point (Q4).
