# Ad Noise Tasks

**Approved**: 2026-12-28 - user: "Approve the tasks"
**Slice gate**: `bash scripts/test-ids.sh --workspace`
**Run core**: `bash scripts/test-ids.sh -p crx -p browser-core`
**Run app**: `bash scripts/test-ids.sh -p rusty-browser`
**Build**: `bash scripts/cargo.sh build --workspace --all-targets; bash scripts/cargo.sh clippy --workspace --all-targets -- -D warnings; bash scripts/cargo.sh fmt --all --check; bash scripts/cargo.sh test --workspace`

Testing follows STATE.md `## Testing`. Rules are tested in browser-core with fakes. Engine scenarios run real WebView2 in hidden, muted windows against a local HTTP server: the server plays the page, the ad and the ad server. The clicker's resolver is given a test switch that allows `127.0.0.1` only in tests, so a local server can stand in for a public ad server. A separate test proves that the production resolver refuses it.

## Slices

- [x] **S1** Walking skeleton: a hidden ad on a local page reaches the vault through the companion and the loopback channel; the AdNauseam extension is gone - NOISE-01, NOISE-04, NOISE-16
  Where: `browser-core/noise.rs` (vault, `record`, store); `browser.rs` `AdsFound`, the AdNauseam pin without its fallback (and its tests' setup), its removal on `Listed`; `companion/cs.js`, `companion/sw.js` (reply with selectors, collect, post); `rusty-browser/noise_server.rs` (listener, token, `noise.json`); `jobs.rs` writes `noise.json` into each generation; `app.rs` binds and wires it; `tests/engine.rs` local page, then the ad in the vault, then a forged post refused
- [x] **S2** Collection rules: once per page per day, the 1,000 cap, the top-level page for iframe ads, links that arrive late - NOISE-02, NOISE-03
  Where: `noise.rs` dedupe, cap and page pruning; `sw.js` `sender.tab.url`; `cs.js` re-pass after mutations; engine scenario with an ad iframe and a late link
- [x] **S3** Clicking: the click turn, share and never-click sites, the clicker with cookies and redirects, local-address refusal, retries, stop - NOISE-05, NOISE-06, NOISE-07, NOISE-08, NOISE-09, NOISE-18
  Where: `noise.rs` `next_click`, `clicked`, `local_host`, `local_ip`, `click_url_ok`, `parse_set_cookie`; `ports.rs` `Jobs::click`, `stop_clicks`, `Clock::roll`; `browser.rs` click turn; `rusty-browser/clicker.rs` (hop loop, cookie manager, User-Agent, resolver, `proxy(None)`); `engine` exposes the cookie manager; `tests/engine.rs` local ad server sees the cookie, sets one back, redirect, stop
- [x] **S4** Settings: the "Ad noise" section with ranges, defaults for old settings files - NOISE-17
  Where: `settings.rs` `NoiseSettings`; `ipc.rs` `SetNoise`; `browser.rs`; `pages/settings.*`
- [x] **S5** Revisits: hidden muted view, S seconds, one at a time, idle-only, the public check, a close mid-revisit - NOISE-13, NOISE-14, NOISE-15
  Where: `noise.rs` `due_revisit`, `revisited`, `drop_page`; `ports.rs` `ViewKind::Revisit`, `Shell::idle_ms`, `Jobs::check_public`; `browser.rs` revisit turn; `engine/mod.rs` hidden muted view; `win/mod.rs` idle; `tests/engine.rs` a due page reloaded with no tab and closed
- [x] **S6** The Ad Vault: the list, the three ASCII maps, Clear, the ☰ entry - NOISE-10, NOISE-11, NOISE-12
  Where: `noise.rs` `maps`; `internal.rs` `Page::Vault`; `ipc.rs` `GetVault`, `ClearVault`, `Reply::Vault`; `browser.rs` pages menu; `pages/vault.*`; `scripts/measure-shell-memory.ps1 -SeedVault` writes a 1,000-ad vault into its temporary profile (C1)

## Checks

**C1** - The shell process stays at or below 30 MB private bytes with one blank tab and a vault of 1,000 ads (Goals)
Proof: powershell -NoProfile -ExecutionPolicy Bypass -File scripts/measure-shell-memory.ps1 -SeedVault

**C2** - On the six pages of `scripts/compare-with-brave.ps1`, the process tree's private memory with ad noise on is within 5% of the built-in blocker without it, and no new process appears (Goals)
Proof: walk

## Handoff

**Settled mid-build:** push each slice commit to GitHub - user (browser-mvp): "Start commiting to github: https://github.com/jaymeklein/rusty-browser"; keep build output small - user: "remember to clear the build files, the folder has more than 6gb alreadt"; mute test audio - user: "please mute yours test videos?"
**Dispatched:** Verifier at the commit that adds this line (the code of d3901a4 plus the `-SeedVault` read check in `scripts/measure-shell-memory.ps1`), diff c5c1f5d^..that commit, 2026-12-28
**Walked:** 2026-12-28 at d3901a4, release build. C1: `measure-shell-memory.ps1 -SeedVault`, a 1,000-ad vault seeded and read (no `vault.json.corrupt-*`), one blank tab, filter engine and companion built: 25.8 MB private bytes (an earlier run without the read check: 26.2 MB) - passes at most 30 MB. C2: the six pages of `scripts/compare-with-brave.ps1`, minimized with warmed profiles, three alternating runs, process-tree private bytes over the last 10 of 90 s. Ad noise off (`settings.json` click and revisit off) 1,093.1 / 717.0 / 719.6 MB, median 719.6; ad noise on (defaults) 1,071.9 / 729.5 / 706.8 MB, median 729.5: +1.4% - passes within 5%. 15 processes in both (16 in each first run), so no new process. The run collected 3 ads and clicked all 3 with ad noise on, and collected 6 and clicked none with it off.
