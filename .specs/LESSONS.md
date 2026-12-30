# LESSONS - auto-maintained by scripts/lessons.py

> Machine-owned. Do NOT hand-edit. Changes are overwritten on the next `lessons.py` write.
> Canonical state lives in `.specs/lessons.json`. Edit lessons only via the script.
> promote_threshold=2 distinct features · window_days=45 · quarantine_threshold=2

## Confirmed (load these at Plan/Checks)

Corroborated across multiple features. Safe to apply as guidance.

_none_

## Candidates (under observation - do NOT load as guidance yet)

Seen once or not yet corroborated. Tracked, not trusted.

### L-001 - When an adapter must undo an engine-side step to make room (remove before add), the failure path's restore must redo that engine step too, not only the disk step - and the fake must model the removal so a test sees it.
- signal: `ac_gap` · recurrence: 1 feature(s) · scope: `engine adapters` · harmful: 0
- features: browser-mvp
- evidence: EXT-12 / verification.md finding 1 (engine adapters)
- last seen: 2026-12-27T17:36:55Z

### L-002 - Test a lookup keyed by a representative input with rules for that exact input present, so the answer is shown to hold only the rules for the class it stands for
- signal: `weak_test` · recurrence: 1 feature(s) · scope: `adblock` · harmful: 0
- features: filter-lists
- evidence: crates/browser-core/src/companion.rs Key::url; verification.md finding 1 (adblock)
- last seen: 2026-12-28T00:33:58Z

### L-003 - Measure a memory budget only after startup background work has finished, and return freed heap after large transient allocations
- signal: `gate_fail` · recurrence: 1 feature(s) · scope: `memory` · harmful: 0
- features: filter-lists
- evidence: proofs.md C1 at 712a717 and 7ed4d2b; scripts/measure-shell-memory.ps1 (memory)
- last seen: 2026-12-28T00:33:58Z

### L-004 - When a plan-review finding is marked fixed in design.md, add a test that drives the exact failing case it named; a test that skips that case (a revisit finding no ads) passes over unchanged code.
- signal: `weak_test` · recurrence: 1 feature(s) · harmful: 0
- features: ad-noise
- evidence: NOISE-15, verification finding 1
- last seen: 2026-12-29T01:27:48Z

### L-005 - Test ordered collections through every state change that edits them (failure, retry), not only insertion: a retry that moved an item broke the cap and the newest-first list.
- signal: `weak_test` · recurrence: 1 feature(s) · harmful: 0
- features: ad-noise
- evidence: NOISE-03, verification finding 2
- last seen: 2026-12-29T01:27:48Z

### L-006 - Run cargo fmt after the last edit of a slice, including one-line sed fixes, before committing.
- signal: `gate_fail` · recurrence: 1 feature(s) · harmful: 0
- features: ad-noise
- evidence: check_proofs Build: cargo fmt --check
- last seen: 2026-12-29T01:27:48Z

### L-007 - A rule that a hidden web view reaches no local address must name every transport (HTTP, WebSocket, WebRTC UDP), and each needs its own test: a proxy carries none of the UDP, and WebView2 ignores Chromium's --force-webrtc-ip-handling-policy.
- signal: `ac_gap` · recurrence: 1 feature(s) · scope: `webview2` · harmful: 0
- features: ad-noise
- evidence: NOISE-20 (webview2)
- last seen: 2026-12-30T01:09:31Z

### L-008 - When two environments share one extension, give each its own secret: posts told apart by page site let a tab's data pass as the other environment's.
- signal: `ac_gap` · recurrence: 1 feature(s) · scope: `noise-channel` · harmful: 0
- features: ad-noise
- evidence: NOISE-25 (noise-channel)
- last seen: 2026-12-30T01:09:31Z

### L-009 - Copying cookies into a long-lived profile must first clear it, or a cookie the source lost (a logout) is copied back.
- signal: `ac_gap` · recurrence: 1 feature(s) · scope: `cookies` · harmful: 0
- features: ad-noise
- evidence: NOISE-13 (cookies)
- last seen: 2026-12-30T01:09:31Z

### L-010 - A fixture with one instance of a thing proves no selection logic: put two look-alikes (same origin, same kind) on the test page so picking the first one fails.
- signal: `weak_test` · recurrence: 1 feature(s) · scope: `tests/engine` · harmful: 0
- features: ad-noise
- evidence: NOISE-28 engine scenario (tests/engine)
- last seen: 2026-12-30T12:22:39Z

### L-011 - Behaviour that depends on a third party (an ad network filling a slot) is checked live before a slice is closed; a local fake server only proves our half.
- signal: `spec_deviation` · recurrence: 1 feature(s) · scope: `live` · harmful: 0
- features: ad-noise
- evidence: 612ecdf NOISE-28 (live)
- last seen: 2026-12-30T12:22:40Z

### L-012 - When a feature compares by site in one place, grep every comparison of the same thing and use the same helper; a host check beside a site check splits the behaviour on www redirects.
- signal: `ac_gap` · recurrence: 1 feature(s) · harmful: 0
- features: ad-noise
- evidence: browser.rs on_revisit
- last seen: 2026-12-30T12:22:40Z

## Quarantined (failed when applied - ignore)

A confirmed lesson that recurred alongside failure. Kept for the maintainer to review.

_none_
