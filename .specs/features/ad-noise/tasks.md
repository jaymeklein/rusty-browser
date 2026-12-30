# Ad Noise Tasks

**Approved**: 2026-12-30 - user: "approve as written, as long as the clicks are working" (S13, S14 for Q35-Q37; earlier 2026-12-29 - user: "Approve spec and tasks" for S12; earlier: 2026-12-29 - user: "yes, reopen it and keep going. I wanna see it working" (S11; S7-S10 approved 2026-12-29 and S1-S6 2026-12-28 - user: "Approve the tasks"))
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
- [x] **S7** History revisits and the vault queues: same-site links dropped, revisits per host from history with the "Revisit page" pick and the renamed days setting, Clear keeps revisit dates, "Waiting to be clicked" and "Sites to revisit" on the vault - NOISE-01, NOISE-12, NOISE-13, NOISE-17, NOISE-21
  Where: `noise.rs` `record` (same site), `revisited` per host (alias `pages`), `revisit_page`, `due_revisits`, `waiting`, `clear`; `settings.rs` `revisit_every_days`, `revisit_page`; `browser.rs` revisit turn over history with `skip`, `Public { ok: false }` stamps, `Reply::Vault` queues, Clear confirm text; `pages/vault.*`, `pages/settings.*`
- [x] **S8** The revisit environment behind the Rusty proxy: ads load in the revisit view, every connection checked at connect time, cookies copied in and out, prompts and downloads cancelled - NOISE-14, NOISE-15, NOISE-19, NOISE-20
  Where: `rusty-browser/proxy.rs` (CONNECT and absolute-form, `PublicOnly` resolve, connect to the checked address, limits); `engine/mod.rs` second `WebContext` on `Profile-revisit` with proxy arguments and the companion, cookie copy, no blocker in revisit views, worker requests always blocked in tabs, N5 handlers; `tests/engine.rs` a revisit page whose ad a tab blocks is collected, while a local target server sees nothing from a revisit (fetch, image, iframe, WebSocket, redirect) and a tab still reaches it
- [x] **S9** The shield's count and the counters: per-tab blocked count reset on each navigation, today and all-time counts kept in `stats.json` - NOISE-22, NOISE-24
  Where: `ports.rs` `EngineEvent::Blocked`, `Shell::set_shield_count`, `Clock::local_day`; `browser.rs` per-tab counts, `Stats` store; `engine/mod.rs` coalesced deltas flushed before `LoadStarted`; `win/mod.rs` shield text
- [x] **S10** The shield widget: counters, top blocked domains, noise status, switches, links, lists; replaces the one-click pause - NOISE-23
  Where: `ports.rs` `ViewKind::Widget`; `internal.rs` `Page::Shield`; `ipc.rs` `GetShield`, `TogglePause`, `CloseWidget`; `browser.rs` `ToggleShield` opens and closes the widget; `engine/mod.rs` widget build; `win/popup.rs` anchor; `pages/shield.*`
- [x] **S11** Ads in frames during revisits: the companion reads cross-site links in subframes, the core files them only for the running revisit's site and only when the lists would block the frame or the link - NOISE-25
  Where: `companion/cs.js` subframe links; `companion/sw.js` forwards the frame; `noise.rs` `Found::frame`; `browser.rs` `AdsFound` frame rule; `tests/engine.rs` a revisit whose ad frame holds a link is collected, a tab's frame is not; live check on real sites

- [x] **S12** Revisit only sites where a tab blocked an ad frame, three tries without an ad and a site leaves - NOISE-13, NOISE-26, NOISE-27
  Where: `engine/blocked.rs` counts blocked frames; `browser.rs` fills `Vault.ad_sites` from tabs' blocked frames and reports each finished revisit; `noise.rs` `due_revisits` and `revisit_done`. Tests: browser-core unit tests named NOISE-26 and NOISE-27, NOISE-13 updated, and the NOISE-22 engine scenario asserting the frame count.
- [x] **S13** On-time clicks open the ad in a hidden page with the ad's page as referrer, and record where they landed - NOISE-05, NOISE-18, NOISE-29
  Where: `engine/mod.rs` `devtools`, a click view in the revisit environment; `browser.rs` click in flight, landing and outcome; `noise.rs` `Ad.landing`; vault page. Tests: browser-core NOISE-05/18/29 unit tests; the NOISE-05 engine scenario rewritten (the landing server sees the referrer, the cookie and `Sec-Fetch-User: ?1`, and the view closes); `clicker.rs` removed.
- [x] **S14** Revisits click their ads with a real mouse click - NOISE-28
  Where: the off-screen revisit window back; `engine` shows, clicks and hides; new windows from a revisit load in it; `browser.rs` runs up to 3 clicks per revisit and reloads. Tests: browser-core NOISE-28; an engine scenario where a click in a cross-site frame (`target=_blank` too) reaches the landing server with the frame as referrer.
## Checks

**C1** - The shell process stays at or below 30 MB private bytes with one blank tab and a vault of 1,000 ads (Goals)
Proof: powershell -NoProfile -ExecutionPolicy Bypass -File scripts/measure-shell-memory.ps1 -SeedVault

**C2** - On the six pages of `scripts/compare-with-brave.ps1`, the process tree's private memory with ad noise on is within 5% of the built-in blocker without it, and no new process appears (Goals)
Proof: walk

**C3** - With a revisit open, the whole process tree uses at most 400 MB more private memory than with none open, and within 60 s of the revisit closing it is back within 5% of before (Goals)
Proof: walk

**C4** - C1 and C2 again after S10: the shell at or below 30 MB with a full vault and the widget closed, and six tabs within 5% with ad noise on and no revisit open (Goals)
Proof: walk

## Handoff

**Settled mid-build:** push each slice commit to GitHub - user (browser-mvp): "Start commiting to github: https://github.com/jaymeklein/rusty-browser"; keep build output small - user: "remember to clear the build files, the folder has more than 6gb alreadt"; mute test audio - user: "please mute yours test videos?"
**Reopened 2026-12-29:** S7-S10 for NOISE-19..24 and the amended NOISE-01, -12, -13, -17, -20. Tests and live runs use their own profiles; the user's own vault is never cleared or replaced - user: "While testing, dont remove the ads from my vault. I wanna see it".
**Dispatched (real clicks, round 1):** Verifier at the commit that adds this line (the code of 612ecdf, proofs 37 pass at 612ecdf), diff 89908a6^..that commit (S12-S14 and the fix: NOISE-05, -13, -18, -26, -27, -28, -29), 2026-12-30.
**Dispatched (reopened, round 1):** Verifier at the commit that adds this line (the code of d758b8a, proofs 33 pass at d758b8a), diff 65c6da9..that commit (S7-S11: NOISE-01, -12, -13, -14, -15, -17, -19, -20, -21, -22, -23, -24, -25), writing `verification.md` anew for the reopened scope, 2026-12-29
**Dispatched (round 1):** Verifier at the commit that adds this line (the code of d3901a4 plus the `-SeedVault` read check in `scripts/measure-shell-memory.ps1`), diff c5c1f5d^..that commit, 2026-12-28
**Walked (S11):** 2026-12-29, release builds, throwaway profiles, audio muted. C3: a revisit of edition.cnn.com, process tree before 166.7 MB, peak 530.7 MB (+364.0 MB) - passes at most +400 MB (Q31); 60 s after closing 168.6 MB (+1.2%) - passes within 5%. NOISE-25 live: three revisits of www.accuweather.com in a kept test profile (its consent cookie set) collected 7, 5 and 5 real `googleadservices.com/pagead/aclk` links from Google's safeframe, each then clicked; a profile without the site's consent cookie got none filled.
**Walked (reopened):** 2026-12-29 at 463b8eb and ee86fec, release builds, throwaway profiles, audio muted. C1/C4: `measure-shell-memory.ps1 -SeedVault`, 1,000-ad vault read, widget closed: 25.6 MB - passes at most 30 MB. C4 (C2 again): six pages, three alternating 90 s runs, ad noise off 770.8 / 758.7 / 750.4 MB, median 758.7; on 762.9 / 756.8 / 741.4 MB, median 756.8: -0.3% - passes within 5%; 15 processes in both. C3 FAILS: a revisit of edition.cnn.com, process tree before 166.7 MB, peak with the revisit open 576.2 MB (+409.5 MB); with `--disable-gpu` (ee86fec) 164.7 to 505.4 MB (+340.7 MB) - over the 300 MB limit; the revisit engine's own processes cost ~80 MB and CNN with its ads ~240 MB in four renderers (WebView2 keeps site isolation; `--renderer-process-limit` is ignored). After closing: back within 5% at once (+1.3%) - passes. Also found: revisits of edition.cnn.com, www.accuweather.com and www.dailymail.co.uk collected 0 ads; the companion collects links inside hidden elements, and on real sites an ad is a cross-site iframe whose link lives in the ad network's document, not in the hidden element - escalated to the user.
**Walked (real clicks):** 2026-12-30, release builds, a kept throwaway profile with the site's consent cookie, audio muted. NOISE-05/NOISE-28/NOISE-29 live: a revisit of www.accuweather.com collected Google `googleadservices.com/pagead/aclk` ads from its safeframes and clicked four of them in the page; each landed on the advertiser (go.crowdstrike.com) and the vault shows "clicked - go.crowdstrike.com". Four earlier revisits with slots never hidden filled no ads.
**Walked:** 2026-12-28 at d3901a4, release build. C1: `measure-shell-memory.ps1 -SeedVault`, a 1,000-ad vault seeded and read (no `vault.json.corrupt-*`), one blank tab, filter engine and companion built: 25.8 MB private bytes (an earlier run without the read check: 26.2 MB) - passes at most 30 MB. C2: the six pages of `scripts/compare-with-brave.ps1`, minimized with warmed profiles, three alternating runs, process-tree private bytes over the last 10 of 90 s. Ad noise off (`settings.json` click and revisit off) 1,093.1 / 717.0 / 719.6 MB, median 719.6; ad noise on (defaults) 1,071.9 / 729.5 / 706.8 MB, median 729.5: +1.4% - passes within 5%. 15 processes in both (16 in each first run), so no new process. The run collected 3 ads and clicked all 3 with ad noise on, and collected 6 and clicked none with it off.
