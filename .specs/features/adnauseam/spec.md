# AdNauseam by Default Specification

**Approved**: 2026-12-28 - user: "Apply and re-approve" (after plan review R3, R4, R5; earlier: "Approve the spec")

## Problem Statement

The user asked to "install adnauseam by default in the browser" (Q1). AdNauseam (`https://github.com/dhowe/AdNauseam`) is a uBlock Origin-based blocker that also hides ads and clicks them in the background, to pollute tracker profiles. It is not on the Chrome Web Store, so browser-mvp's store install (EXT-01..13) and its CRX signature check cannot deliver it: it ships only as a zip on its GitHub releases, under GPLv3, so it is downloaded at first start rather than built into the MIT/Apache executable. It is a Manifest V2 extension; the WebView2 runtime in use (159) loads it and runs its background page (External behavior).

Rusty's own blocker (browser-mvp ADB-01..10, filter-lists FLT-01..22) would block ads before AdNauseam saw them, and two full blockers cost twice the memory, so AdNauseam takes over while it is enabled (Q3).

## Goals

- [ ] On a fresh profile, AdNauseam is installed and enabled during the first start, with no action from the user.
- [ ] With AdNauseam enabled, the shell process stays at or below 30 MB private bytes with one blank tab (browser-mvp's first Goal).
- [ ] With AdNauseam enabled, the whole process tree's memory for the six pages of `scripts/compare-with-brave.ps1` is measured against the built-in blocker and reported.

## Out of Scope

| Item | Why |
| --- | --- |
| Updating AdNauseam between Rusty builds | Q2: "Pinned release + checksum (Recommended)": a new AdNauseam release comes with a new Rusty build |
| Removing AdNauseam | Q5: "Disable only, never removed" |
| Changing AdNauseam's own settings (clicking, hiding, its lists) | Q4: "Allow it, AdNauseam's defaults"; its own settings page stays available |
| The shield pausing AdNauseam on a site | Q6: AdNauseam's popup has its own per-site switch |
| Running Rusty's blocker and AdNauseam together | Q3: "AdNauseam takes over (Recommended)" |

## Must never

| # | Must never | Criterion |
| --- | --- | --- |
| N1 | Anything but the pinned AdNauseam release, matching its SHA-256, is installed as AdNauseam (Q2) | ADN-02 |
| N2 | Both blockers block at once, except in the first 5 seconds after the browser starts or after AdNauseam is added (Q7), or neither does: Rusty's blocker is off exactly while AdNauseam is installed and enabled and those 5 seconds have passed (Q3) | ADN-03 |
| N3 | Rusty itself, rather than AdNauseam, makes a request outside browser-mvp PRIV-01's and filter-lists FLT-14's list, other than the one pinned AdNauseam download (Q4 allows AdNauseam's own ad visits, which the extension makes) | ADN-01 |

## External behavior

| Behavior relied on | Verified by | Evidence |
| --- | --- | --- |
| `https://github.com/dhowe/AdNauseam/releases/download/v3.29.6/adnauseam-v3.29.6.chromium.zip` serves the v3.29.6 Chromium build: a redirect to `release-assets.githubusercontent.com`, then HTTP 200 | sandbox | 2026-12-28: HTTP 302, then HTTP 200, 8,767,001 bytes, SHA-256 `a8aa9c2ffa9ea20cfd78bb8af5c09c92783e01f3dc305195663d6ea1ecf32b7b`; the latest non-beta release on `api.github.com/repos/dhowe/AdNauseam/releases` (published 2026-12-06) |
| The zip holds one folder, `adnauseam.chromium/`, whose `manifest.json` is Manifest V2 (name "AdNauseam", version 3.29.6, persistent background page, `webRequestBlocking`), carries a `key`, and whose `LICENSE.txt` is GPLv3 | sandbox | 2026-12-28: 827 entries, 32,967,634 bytes unpacked; `browser_action.default_popup` is `menu.html` |
| AdNauseam's filtering engine (`µBlock.readyToFilter`) is ready about 1.5 s after `AddBrowserExtension` and about 2.0 s after the browser process starts with it installed | sandbox | 2026-12-28 spike, hidden window: 1,592 / 1,560 / 1,550 / 1,533 ms after adding; 1,964 / 1,958 / 1,981 ms after process start (three restarts) |
| `AddBrowserExtension` on the folder of an extension already in the profile, without `Remove`, loads the folder's new version and keeps the extension's `chrome.storage`; `Remove` then `AddBrowserExtension` loses it | sandbox | 2026-12-28 spike: a value written to `chrome.storage.local` read back after a re-add with the manifest version changed to 3.29.7 (`v=3.29.7 probe=42`); after Remove + Add it was gone (`probe=undefined`) |
| WebView2 159 loads that folder with `AddBrowserExtension`, gives it ID `dkoaabhijcomjinndlgbmfnmnjnmdeeb` (from its `key`), runs its background page and opens its popup | sandbox | 2026-12-28 spike, hidden window: `AddBrowserExtension hr=Ok`, `menu.html` loaded, `chrome.extension.getBackgroundPage()` present with its `µBlock` and `adnauseam` objects, popup text "ADNAUSEAM ... Ads detected" |

## Assumptions & Open Questions

| Assumption / decision | Chosen default | Rationale | Confirmed? |
| --- | --- | --- | --- |
| A profile that already exists (the user's own) | Gets AdNauseam at its next start, as a fresh one does | "By default" (Q1); Q5 keeps it installed for everyone | y - Q1 |
| A failed download or checksum | Install nothing, keep Rusty's blocker on, tell the user in the status bar, and try again at the next start | N2 forbids being left with no blocker; a retry at start matches filter-lists' failure handling | y - Q3 |
| AdNauseam's own data on a replace (a new pinned release in a new Rusty build) | Kept: the new folder is added over the installed extension without removing it, keeping its ID, enabled state, settings and data | The spike shows a re-add keeps storage and Remove + Add loses it (External behavior) | y - Q8 |

**Open questions:** none - all resolved or logged above.

## Answers

- Q1 Request (2026-12-28): "Now i need you to install adnauseam by default in the browser: https://github.com/dhowe/AdNauseam" - criteria ADN-01, ADN-04, Goals
- Q2 Where AdNauseam comes from (not on the Chrome Web Store, no store signature): "Pinned release + checksum (Recommended)" - criteria ADN-01, ADN-02, ADN-07
- Q3 While AdNauseam is on: "AdNauseam takes over (Recommended)" - criteria ADN-03, ADN-06
- Q4 How ad clicking starts: "Allow it, AdNauseam's defaults" - criteria ADN-01 (installed with its own defaults, nothing changed), N3
- Q5 Can it be disabled or removed: "Disable only, never removed" - criteria ADN-04, ADN-05
- Q6 The shield while AdNauseam blocks: "Greyed, points to AdNauseam (Recommended)" - criteria ADN-06
- Q7 The ~2 s AdNauseam needs at each start (plan review R1, R3): "Both block for the first 5 s (Recommended)" - criteria ADN-03, N2
- Q8 A failed upgrade, and data across an upgrade (plan review R4, R5): "Apply and re-approve" - criteria ADN-02, ADN-07

## User Stories

### P1: AdNauseam is there without asking ⭐ MVP

**User Story**: As a user, I want AdNauseam installed and on from the first start so that ads are blocked, hidden and clicked into noise without my setting anything up.

**Why P1**: Q1.

**Acceptance Criteria**:

1. **ADN-01** WHEN the browser starts and AdNauseam (ID `dkoaabhijcomjinndlgbmfnmnjnmdeeb`) is not installed THEN the system SHALL download the pinned release `https://github.com/dhowe/AdNauseam/releases/download/v3.29.6/adnauseam-v3.29.6.chromium.zip` in the background, unpack its `adnauseam.chromium/` folder with browser-mvp's safe unpacking, and add it to the engine enabled, with AdNauseam's own settings left as it ships them.
2. **ADN-02** WHEN the download fails, is larger than 256 MiB, its SHA-256 is not `a8aa9c2ffa9ea20cfd78bb8af5c09c92783e01f3dc305195663d6ea1ecf32b7b`, or the engine refuses it THEN the system SHALL install nothing and leave what was there unchanged (no AdNauseam and Rusty's blocker on; or the installed AdNauseam as it was), show "AdNauseam could not be installed: <reason>. Trying again at the next start." in the status bar, and try again at the next start.
3. **ADN-07** WHEN the installed AdNauseam's version differs from the pinned release's THEN the system SHALL replace it with the pinned release, keeping its ID, its enabled state, and its settings and data.

**Independent Test**: Start on a fresh profile with a local server serving the pinned zip: see AdNauseam in the Extensions menu, enabled; serve a zip with one byte changed: see the status message, no AdNauseam, and Rusty's blocker blocking.

---

### P1: One blocker at a time ⭐ MVP

**User Story**: As a user, I want AdNauseam to replace Rusty's blocker while it is on, and Rusty's blocker back when I switch AdNauseam off, so that ads are always blocked and never twice.

**Why P1**: Q3, Q6.

**Acceptance Criteria**:

1. **ADN-03** WHILE AdNauseam is installed and enabled, from 5 seconds after the browser starts or after AdNauseam is added, THEN the system SHALL block no request with Rusty's own filter engine and run none of its stand-ins, scriptlets or hiding; WHEN AdNauseam is disabled, or is not installed, THEN the system SHALL apply Rusty's blocker as before, without a restart.
2. **ADN-06** WHILE AdNauseam is installed and enabled THEN the system SHALL show the shield disabled, with the tooltip "AdNauseam is blocking ads. Use its menu (🧩) to pause it on a site.", and SHALL show "AdNauseam is blocking ads; these lists apply while it is switched off." above the Filter lists section of `rusty://settings`.

**Independent Test**: With AdNauseam enabled, load a page requesting a URL on a built-in list: see the request not blocked by Rusty and the shield disabled with its tooltip; disable AdNauseam in `rusty://extensions`: see the same request blocked and the shield back.

---

### P1: Switch it off, never lose it ⭐ MVP

**User Story**: As a user, I want to switch AdNauseam off and on like any extension, and never remove it by mistake.

**Why P1**: Q5.

**Acceptance Criteria**:

1. **ADN-04** WHEN the Extensions menu or `rusty://extensions` lists extensions THEN the system SHALL list AdNauseam, with its popup in the menu and an enable/disable switch on the page, and SHALL offer no Remove for it.
2. **ADN-05** WHEN the user disables or enables AdNauseam THEN the system SHALL keep that choice across restarts, and SHALL not reinstall or re-enable a disabled AdNauseam.

**Independent Test**: Open `rusty://extensions`: see AdNauseam with a switch and no Remove; switch it off, restart: it is still off and Rusty's blocker blocks.

## Sources

| Source | Used for |
| --- | --- |
| `https://github.com/dhowe/AdNauseam` and its releases API | Release, asset URL, license |
| `.specs/features/browser-mvp/spec.md` | EXT-* install and unpack path, PRIV-01, ADB-* blocker and shield |
| `.specs/features/filter-lists/spec.md` | FLT-* lists, companion, FLT-14 |
