# Rusty Browser MVP Tasks

**Approved**: 2026-12-27 - user: "Approve the tasks"
**Slice gate**: `bash scripts/test-ids.sh --workspace`
**Run core**: `bash scripts/test-ids.sh -p crx -p browser-core`
**Run app**: `bash scripts/test-ids.sh -p rusty-browser`
**Build**: `bash scripts/cargo.sh build --workspace --all-targets; bash scripts/cargo.sh clippy --workspace --all-targets -- -D warnings; bash scripts/cargo.sh fmt --all --check; bash scripts/cargo.sh test --workspace`

Before S1, one scaffolding commit holds the specs, `scripts/cargo.sh`, `scripts/test-ids.sh`, the workspace manifests (lint inheritance, the dependency features design.md names) and `.gitignore`. It contains no feature code.

## Slices

- [x] **S1** Walking skeleton: the native window opens with one tab in the shared engine, and the address bar navigates it - TAB-01, NAV-01..05, MEM-01, MEM-02, SESS-01
  Where: `browser-core/{browser,ports,tabs,omnibox}.rs`; `rusty-browser/{lib,main,paths}.rs`, `win/`, `engine/` (environment, tab view), `build.rs` + app manifest; `tests/engine.rs` harness; `scripts/measure-shell-memory.ps1`
- [x] **S2** Tabs and navigation: new, close, select, titles, popups-as-tabs, back/forward/reload/stop, address-bar focus and URL sync - TAB-02..07, NAV-06..09
  Where: `browser.rs`, `tabs.rs`; `win/` tab control, buttons, accelerators, AcceleratorKeyPressed; `engine/` navigation events (design R2)
- [x] **S3** Memory policy: suspend, discard, re-create, audio exemption, keep awake - MEM-03..07, MEM-10
  Where: `memory.rs`, `browser.rs` tick; `win/` tab context menu and WM_TIMER; `engine/` TrySuspend, audio events
- [x] **S4** Data stores and internal pages, then history on top: atomic writes, quarantine, the `rusty-internal` protocol, origin-gated IPC - DATA-01, DATA-02, DATA-04, SEC-01, SEC-02, NAV-10, HIST-01..07
  Where: `store.rs`, `ipc.rs`, `internal.rs`, `history.rs`; `rusty-browser/pages/{rusty.js,rusty.css,history.html}`, `engine/` protocol handler
- [x] **S5** Bookmarks and the settings page - BOOK-01..05, MEM-08, MEM-09
  Where: `bookmarks.rs`, `settings.rs`; `pages/{bookmarks,settings}.html`; `win/` star button
- [x] **S6** CRX3 verification and safe unpacking in the `crx` crate - EXT-02, EXT-03, EXT-05, EXT-06, EXT-07, EXT-09, DATA-03
  Where: `crates/crx/src/*`, `crates/crx/tests/fixtures/` (RSA and P-256 test keys)
- [x] **S7** Install from the Chrome Web Store end to end: menu entry on store pages, download, add to the profile, replace, failures - EXT-01, EXT-04, EXT-08, EXT-10..14, PRIV-02
  Where: `extensions.rs`, `browser.rs` install flow; `rusty-browser/net.rs`, `engine/` ProfileOps, `win/` extensions menu; `tests/engine.rs` EXT-08 with a locally signed CRX
- [x] **S8** Manage extensions and open popups - EXTM-01..04, EXTP-01..04
  Where: `pages/extensions.html`; `engine/` popup window and its init script (design R12)
- [x] **S9** Native ad blocking with adblock-rust: request blocking, cosmetic CSS, weekly lists, cached engine, per-site shield - ADB-01..10, PRIV-01
  Where: `adblock.rs`; `engine/` WebResourceRequested (all source kinds), environment arguments (design R3); filter-list job; `win/` shield button
- [x] **S10** Signed-in sessions survive restart, and logging - SESS-02, OBS-01
  Where: `tests/engine.rs` cookie scenario across two engine starts on one profile; `rusty-browser/log.rs`

## Checks

**C1** - The shell process stays at or below 30 MB private bytes with one tab on a blank page (MEM-02)
Proof: powershell -NoProfile -ExecutionPolicy Bypass -File scripts/measure-shell-memory.ps1

**C2** - uBlock Origin Lite installs from the real Chrome Web Store with ID `ddkjiahejlhfcafbddmgiahcphecmpfh` and its popup opens (EXT-04, EXT-08, EXTP-02)
Proof: bash scripts/cargo.sh test -p rusty-browser --test engine -- --online

**C3** - With 10 tabs, 9 left hidden past the discard time, the process tree grows no more than 10% over one tab (MEM-04)
Proof: walk

## Handoff

**Settled mid-build:** push each slice commit to GitHub - user: "start commiting to github", then "Start commiting to github: https://github.com/jaymeklein/rusty-browser" (remote `origin`, branch `main`)
**Dispatched:** Verifier at 229873b (2026-12-27), range e47797b..229873b
**Walked:** C3 on 2026-12-27 at 229873b, scripted in hidden windows (no focus taken): one tab 197.7 MB process tree; ten tabs loaded 615.3 MB; ten tabs with nine discarded 201.4 MB, +1.9% over one tab (limit 10%) - pass
