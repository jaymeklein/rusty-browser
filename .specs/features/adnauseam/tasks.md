# AdNauseam by Default Tasks

**Approved**: 2026-12-28 - user: "Approve the tasks"
**Slice gate**: `bash scripts/test-ids.sh --workspace`
**Run core**: `bash scripts/test-ids.sh -p crx -p browser-core`
**Run app**: `bash scripts/test-ids.sh -p rusty-browser`
**Build**: `bash scripts/cargo.sh build --workspace --all-targets; bash scripts/cargo.sh clippy --workspace --all-targets -- -D warnings; bash scripts/cargo.sh fmt --all --check; bash scripts/cargo.sh test --workspace`

Testing follows STATE.md `## Testing`. Engine scenarios load a local copy of the AdNauseam zip served by a local HTTP server; the real GitHub download runs only under `-- --online` and is a check, not a proof. Test windows are muted and never take focus. Spike builds use a `CARGO_TARGET_DIR` outside the project.

## Slices

- [x] **S1** Walking skeleton: on a start without AdNauseam, the pinned zip is downloaded, checked, unpacked and added enabled; a failure leaves everything as it was and says so - ADN-01, ADN-02
  Where: `browser-core/adnauseam.rs` (pin, `prepare`, `needs_install`, messages); `crx/unpack.rs` `unpack_zip_folder`; `Jobs::install_adnauseam` in `ports.rs`, `fakes.rs`, `rusty-browser/jobs.rs`; first-`Listed` trigger and failure message in `browser.rs`; `net.rs` PRIV-01 guard counts the new call; `tests/engine.rs` real-WebView2 install from a local server
- [x] **S2** One blocker at a time: standby after the 5 s handover, the companion out of the profile while standby, back when AdNauseam is off; shield deferred with its tooltip; settings note - ADN-03, ADN-06
  Where: `adblock.rs` `set_standby`; `browser.rs` handover, standby recompute on `Listed` and `Tick`, companion routing while standby, `Removed` for the companion; `Shell::wake_in` and `Shield` in `ports.rs`, `fakes.rs`, `win/mod.rs` (one-shot timer, tooltip rect tool); `ipc.rs` filters reply `adnauseam`; `pages/settings.js`
- [x] **S3** Switch it off, never lose it, and upgrades keep its data - ADN-04, ADN-05, ADN-07
  Where: `ipc.rs` `ExtensionRow::removable`; `browser.rs` `manage` refuses Remove for AdNauseam, `extensions_reply`; `pages/extensions.js`; `engine/profile.rs` add over a same-folder extension without `Remove`; `tests/engine.rs` upgrade keeps `chrome.storage` and the disabled state

## Checks

**C1** - With AdNauseam enabled, the shell process stays at or below 30 MB private bytes with one blank tab (Goals)
Proof: powershell -NoProfile -ExecutionPolicy Bypass -File scripts/measure-shell-memory.ps1

**C2** - On a fresh profile, the real pinned release downloads from GitHub, matches its SHA-256 and installs enabled (Goals, ADN-01)
Proof: bash scripts/cargo.sh test -p rusty-browser --test engine -- --online --only=adnauseam

**C3** - With AdNauseam enabled, the whole process tree's memory for the six pages of `scripts/compare-with-brave.ps1` is measured against the built-in blocker and reported (Goals)
Proof: walk

## Handoff

**Settled mid-build:** push each slice commit to GitHub - user (browser-mvp): "Start commiting to github: https://github.com/jaymeklein/rusty-browser"; keep build output small - user: "remember to clear the build files, the folder has more than 6gb alreadt"; mute test audio - user: "please mute yours test videos?"
**Dispatched:** Verifier at 069e529, diff b6ee8cd..069e529, 2026-12-28
**Walked:** 2026-12-28 at 069e529, release build, C3: six pages of `scripts/compare-with-brave.ps1`, both minimized with warmed profiles, three runs each, process-tree private bytes over the last 10 of 90 s. Built-in blocker (the 0946e7a build) 777.8 / 709.2 / 701.4 MB, CPU 11.7 / 10.0 / 10.5 s loading; AdNauseam enabled 1,008.3 / 966.8 / 968.2 MB, CPU 15.9 / 15.5 / 14.7 s loading. Median +259 MB (+37%) with AdNauseam.
