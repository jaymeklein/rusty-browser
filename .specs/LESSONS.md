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

## Quarantined (failed when applied - ignore)

A confirmed lesson that recurred alongside failure. Kept for the maintainer to review.

_none_
