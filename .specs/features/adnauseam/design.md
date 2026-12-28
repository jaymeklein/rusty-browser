# AdNauseam by Default Design

**Spec**: `.specs/features/adnauseam/spec.md`
**Status**: Approved
**Reviewed**: review.md

---

## Architecture Overview

AdNauseam goes through the store install's machinery from the point the package is unpacked: the same `Extensions` state machine (`begin` → `prepared` → `added`), the same `ProfileOps::add`, the same replace-and-restore (EXT-12) and the same startup completion of an interrupted install. Only the source differs: a pinned GitHub zip checked by SHA-256 instead of a store CRX checked by signature.

```mermaid
graph LR
    L[first JobResult::Listed] -->|AdNauseam folder missing, or its version is not the pin| B[Extensions::begin ID]
    B --> J[Jobs::install_adnauseam]
    J -->|worker: get pinned URL, SHA-256, unpack_zip_folder| P[JobResult::Prepared]
    P --> A[ProfileOps::add]
    A --> D[JobResult::Added -> profile.list]
    D --> S[Listed: AdNauseam enabled?]
    S -->|yes, and 5 s since start or add| OFF[Blocker standby, companion out of the profile, shield greyed with tip]
    S -->|no or missing| ON[Blocker on, companion enabled, shield as before]
```

## Code Reuse Analysis

### Existing Components to Leverage

| Component | Location | How it is used |
| --- | --- | --- |
| `Extensions` install state | `browser-core/src/extensions.rs` | `begin`, `prepared`, `added` unchanged: they keep the enabled state over a replace (ADN-07) and restore the old folder when the engine refuses the new one, which leaves the installed AdNauseam as it was (ADN-02) |
| `ProfileOps::add` | `rusty-browser/src/engine/profile.rs` | Changed: an extension already in the profile whose folder is the same path is added over without `Remove`, which keeps its storage (spec External behavior). Store updates use the same path, so they keep their data too |
| Safe extraction | `crx/src/unpack.rs` `extract`, `swap_in`, `recover` | Reused by a new `unpack_zip_folder` |
| `Downloader::get` with a byte cap | `browser-core/src/install.rs`, `rusty-browser/src/net.rs` | The 256 MiB cap (`MAX_CRX_BYTES`); ureq follows GitHub's 302 |
| `ExtensionId::from_public_key` | `crx/src/id.rs` | Checks the manifest `key` gives the pinned ID |
| `Blocker::check` | `browser-core/src/adblock.rs` | Gains a standby switch |
| Companion id and `ProfileOps::set_enabled` | `companion.rs`, `ports.rs` | Disable/enable the companion |

### Integration Points

| System | Integration method |
| --- | --- |
| WebView2 profile | `AddBrowserExtension` on `Extensions\dkoaabhijcomjinndlgbmfnmnjnmdeeb` (MV2 accepted, spike) |
| `rusty://extensions` | `ExtensionRow` gains `removable`; the page omits Remove when false |
| `rusty://settings` | The filters reply gains `adnauseam: bool`; the page shows the ADN-06 note above Filter lists |
| Shell | `set_shield(None)` plus `set_shield_tip`: a disabled button with a tooltip |

## Components

### Pin (browser-core/src/adnauseam.rs, new)

- `ID = "dkoaabhijcomjinndlgbmfnmnjnmdeeb"`, `VERSION = "3.29.6"`, `URL` (the v3.29.6 chromium asset), `SHA256` (hex), `ROOT = "adnauseam.chromium"`.
- `prepare(downloader, extensions_dir) -> Result<Unpacked, String>`: `downloader.get(URL, MAX_CRX_BYTES)` ("Download failed: …"), SHA-256 compare ("checksum mismatch"), then `crx::unpack::unpack_zip_folder(bytes, ROOT, &id, dir)`. Every error string is the `<reason>` of ADN-02.
- `needs_install(extensions_dir) -> bool`: true when `Extensions\<ID>\manifest.json` is missing or its version is not `VERSION` (ADN-01, ADN-07).
- `messages`: `failed(reason)` = "AdNauseam could not be installed: <reason>. Trying again at the next start."; `SHIELD_TIP`; `SETTINGS_NOTE` (ADN-06).

### Zip-folder unpack (crx/src/unpack.rs)

`unpack_zip_folder(archive, root, id, extensions_dir)`: `extract` into a staging folder with every existing check (no `..`, drives, links, 512 MiB cap), then require `staging/<root>/manifest.json`, require its `key` to decode and `ExtensionId::from_public_key(key) == id` (`CrxError::Manifest` otherwise), remove `_metadata`, and `swap_in` `staging/<root>` as `<id>`; the rest of staging is deleted. The manifest is not rewritten: AdNauseam ships its own `key`.

### Controller (browser.rs)

- First `JobResult::Listed`: after the existing completion of interrupted installs, when `adnauseam::needs_install` and `!extensions.is_installing(ID)`, `extensions.begin(ID)` and `out.jobs.install_adnauseam()`. No status message while it runs (it is not the user's install); a `Next::Done(error)` for AdNauseam shows `adnauseam::failed(error)` instead of the store wording.
- Handover (Q7): `handover_at = start + 5 s`, reset to `now + 5 s` on a successful `JobResult::Added` for ID. `start_with` asks the shell for a one-shot wake at `handover_at` (`Shell::wake_in(ms)`, a second `WM_TIMER` that posts `AppEvent::Tick`).
- `standby = active && now >= handover_at`, where `active = profile has ID enabled && Extensions\ID is a folder` from the latest `JobResult::Listed`. It is recomputed on every `Listed` and every `Tick`. When it changes: `blocker.set_standby(standby)`; on entering standby, `profile.remove(companion)`; on leaving it, `profile.add(companion, companion.current)`; then `show_star` (shield) and `send_filters` (settings note).
- Companion jobs while standby: a finished generation becomes `companion.current` and is not added to the profile, so no regeneration runs Rusty's hiding or scriptlets next to AdNauseam; it is added when standby ends. The first-listing re-add of a missing companion is skipped while standby A generation finished while standby replaces `companion.current` at once, and the old generation's folder is deleted, as `companion_added` does after a successful add. `JobResult::Removed` for the companion only relists: it neither deletes a folder nor clears the status bar.
- `manage(ID, None)` (Remove) does nothing but refresh the page: AdNauseam is never removed (ADN-04).
- `extensions_reply`: `removable = id != adnauseam::ID`.
- `show_star`: while standby, `set_shield(None)` and `set_shield_tip(SHIELD_TIP)`; `toggle_shield` returns at once while standby.

### Blocker (adblock.rs)

`set_standby(bool)`; `check` returns `Verdict::Allow` while standby, before any rule lookup, so no request is blocked or redirected (ADN-03). The engine stays loaded, so switching AdNauseam off restores blocking at once, without a restart or rebuild.

### Jobs (ports.rs, jobs.rs)

`Jobs::install_adnauseam()`: a worker thread runs `adnauseam::prepare(downloader, extensions_dir)` and sends `JobResult::Prepared { id: ID, result }`. The fake records the call.

### Shell (ports.rs, win/mod.rs)

`set_shield(None)` already shows the shield disabled; `set_shield_tip(Option<&str>)` sets its tooltip, and `wake_in(ms)` arms a one-shot `WM_TIMER` that posts `AppEvent::Tick`. A disabled child gets no mouse messages, so the tooltip is a rect tool on the main window (`TTF_SUBCLASS`), its rect kept on the shield's rect by `layout`; with no tip its text is empty and nothing shows.

### Pages

`extensions.js` omits the Remove button when `row.removable === false`. `settings.js` shows `SETTINGS_NOTE` above the Filter lists section when the filters reply's `adnauseam` is true.

## Must never

| # | Mechanism |
| --- | --- |
| N1 | `adnauseam::prepare` returns an `Unpacked` only after the downloaded bytes' SHA-256 equals the pinned constant and the manifest `key` derives the pinned ID; the URL is a constant. Nothing reaches `swap_in` otherwise (ADN-02). |
| N2 | One boolean, `standby = active && now >= handover_at`, recomputed on each listing and tick, drives both sides: the blocker's standby and whether the companion is in the profile. A failed or missing install leaves `active` false, so Rusty's blocker stays on; both block only before `handover_at`, the 5 s Q7 allows and the spike's 1.5-2.0 s readiness fits in (ADN-03). |
| N3 | The only new call into `Downloader` is `adnauseam::prepare` with the constant `URL`; browser-mvp's PRIV-01 source guard is extended to count it. AdNauseam's own requests are made by the extension inside WebView2, not by Rusty's code. |

## Risks

| Risk | Handling |
| --- | --- |
| Microsoft removes Manifest V2 from WebView2 | `AddBrowserExtension` then fails: `Next::Done(refused)` shows the ADN-02 message and Rusty's blocker stays on (N2). Retried at each start |
| AdNauseam takes longer than 5 s to be ready on a slow machine | Pages loaded in the remainder are not blocked; measured 1.5-2.0 s here. The 5 s is Q7's answer |
| `swap_in` renames the live folder before the re-add | The re-add follows at once from the controller; the same order store updates already use |
