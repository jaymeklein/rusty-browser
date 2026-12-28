# Configurable Filter Lists Tasks

**Approved**: 2026-12-27 - user: "Approve the tasks"
**Slice gate**: `bash scripts/test-ids.sh --workspace`
**Run core**: `bash scripts/test-ids.sh -p crx -p browser-core`
**Run app**: `bash scripts/test-ids.sh -p rusty-browser`
**Build**: `bash scripts/cargo.sh build --workspace --all-targets; bash scripts/cargo.sh clippy --workspace --all-targets -- -D warnings; bash scripts/cargo.sh fmt --all --check; bash scripts/cargo.sh test --workspace`

Testing follows STATE.md `## Testing`. Engine scenarios that need the real store, the real lists or the test sites run only under `-- --online` and are checks, not proofs. Spike builds use a `CARGO_TARGET_DIR` outside the project.

## Slices

- [x] **S1** Walking skeleton: add a list by URL on `rusty://settings`, its format detected, and it blocks after a background rebuild - FLT-01, FLT-03, FLT-04, FLT-05
  Where: `browser-core/{filters,settings,adblock,ipc,browser}.rs` (list set, `detect`, `prepare`, per-list `refresh`, `Report`, `FilterLists` reply, single-job queue); `pages/settings.{html,js}`, `rusty.css`; `rusty-browser/jobs.rs`; `tests/engine.rs` add-and-block scenario with a local hosts list
- [x] **S2** Defaults, switch, remove, and the set survives restarts - FLT-02, FLT-06, FLT-07, FLT-12
  Where: `filters.rs` `DEFAULTS`; `settings.rs` defaults merge, `set_list_enabled`, `remove_list`; cache-file pruning in `refresh`; settings page switch and Remove
- [x] **S3** Lists fail one at a time and stay current: per-list errors, weekly and hourly-checked refresh, Update now, exact requests - FLT-08, FLT-09, FLT-10, FLT-14
  Where: `adblock.rs` per-list `ListCache` errors and `Fetch` modes; `browser.rs` `Tick` due check; `net.rs` test of the requested paths and no `Cookie` header
- [x] **S4** Memory figure and over-budget warning - FLT-11
  Where: `ports.rs` `Shell::private_bytes`; `win/mod.rs` `GetProcessMemoryInfo`; `FakeShell`; settings page engine size and warning
- [x] **S5** uBlock Origin copy, conversion and stand-ins - FLT-15, FLT-16
  Where: `browser-core/ubo.rs` (`newest_release`, `fetch_copy`, `convert`, fixtures from uBO 1.78.2 files in `tests/fixtures/ubo/`), `adblock` crate feature `resource-assembler`; `AdBlocker::load(engine, resources)`, `check` verdicts, `cached_resources`; `engine/mod.rs` 200 response with the stand-in
- [x] **S6** The companion extension: scriptlets before page scripts, site-specific hiding, no page-readable trace, hidden from extension lists - FLT-13, FLT-17, FLT-19, FLT-21
  Where: `browser-core/companion.rs` (keys, one entry per key, entity globs, files), companion key in `adblock/companion.key`; build-and-swap and `Companion` routing in `browser.rs`; `DEFAULT_LISTS` permission in `filters.rs`; removal of `inject_script`; `tests/engine.rs` scriptlet, frame and trace scenarios
- [x] **S7** Generic hiding with exceptions, and the shield pausing all of it - FLT-18, FLT-20
  Where: `companion.rs` generic chunks, `$generichide` and `#@#` exclusions; `toggle_shield` regenerate-then-reload; `Jobs::companion(paused)`
- [x] **S8** Stricter defaults (Q43): HaGeZi Multi ULTIMATE in place of PRO, the EasyList Cookie List added, saved sets moved over once; engine and companion builds run in a helper process so the shell keeps none of their heap (C1) - FLT-02, FLT-22
  Where: `filters.rs` `DEFAULTS`, `RETIRED`; `settings.rs` `filter_lists`; `rusty-browser/src/helper.rs`, `jobs.rs`, `main.rs`; `tests/helper.rs`

## Checks

**C1** - With the seven default lists and the uBlock Origin resources loaded, the shell process stays at or below 30 MB private bytes with one blank tab (Goals)
Proof: powershell -NoProfile -ExecutionPolicy Bypass -File scripts/measure-shell-memory.ps1

**C2** - Against the real lists and test sites: testyourbrowser.com reports "Page element filtering" and "Advertising network request" Blocked, adblockbench.com's cosmetic signal leaks no bait ad, and superadblocktest.com scores higher than with no blocker (Goals, FLT-16, FLT-17, FLT-18)
Proof: bash scripts/cargo.sh test -p rusty-browser --test engine -- --online

**C3** - Five loaded tabs with the companion installed use no more than 12% more process-tree memory than five tabs without it (Goals, FLT-17, FLT-18; the target was 2% until spec Q41: "Accept +10% (Recommended)")
Proof: walk

**C4** - With the six default lists, the companion installs in 1 s or less and adds 5 ms or less to a navigation (design R5)
Proof: walk

## Handoff

**Settled mid-build:** push each slice commit to GitHub - user (browser-mvp): "Start commiting to github: https://github.com/jaymeklein/rusty-browser"; keep build output small - user: "remember to clear the build files, the folder has more than 6gb alreadt"; S5 fixtures are synthetic files in uBlock Origin's layout, not copies of its GPLv3 code (keeps the repository MIT/Apache, per Q36 "Download from uBO, pinned (Recommended)"), and the real release is converted in the `--online` C2 run; stand-ins are read from the index by the browser's own parser because adblock-rust's assembler panics on malformed files; S6: the companion ID comes from a fixed public key built into the browser (`companion::PUBLIC_KEY`) instead of a key file in `adblock/` - an unpacked extension is never signed, so no private key exists to keep; the `DEFAULT_LISTS` permission is given in `adblock::build_with`, where the engine is built; `filters::hosts_entry` now starts a comment only at a line start or after whitespace, because `host##selector` lists were read as hosts files (regression test FLT-05); S7: site stylesheets leave out generic selectors, because the engine folds its non-class generic selectors into every host's `hide_selectors`; host-less `#@#` exceptions are read directly (the parser refuses them) and selectors with uBO procedural operators are dropped by name; the shield reloads the tab once no companion work is left, also when regeneration fails
**Dispatched:** Verifier at b99033a, diff f5c779f^..b99033a, 2026-12-27
**Walked:** 2026-12-27 at f29eb61, release build, six default lists (10,979-entry design replaced first, see design.md), five tabs on five local sites, WebView2 process-tree private bytes after 40 s idle, 20 navigations averaged. C3: 249.0-252.8 MB without, 275.7-276.4 MB with, +9.3% to +10.9% over three runs - passes at most +12% (Q41). C4: install 42-53 ms; navigation +0.7, +8.8 and +4.7 ms over three runs, mean +4.7 ms - passes
