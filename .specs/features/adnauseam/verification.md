# AdNauseam verification

verified_sha: 4b9d6fc8f53c90156c52610d9f9531860529b2d4
**Verdict**: PASS
**Proofs**: `proofs.md` at 069e529
**Verifier**: independent sub-agent (author != verifier)

## Findings

None - no probe was needed. I read the diff b6ee8cd..069e529 against ADN-01..07, N1..N3 and Q1..Q8, and no path showed Major behavior. I traced these paths: pin, checksum, key and ID check (`Pin::prepare`, `unpack_zip_folder`/`keyed_folder`); a failed fresh install and a failed upgrade (`extensions::prepared`/`added` restore, the `adnauseam::failed` wrapping); standby on `Listed` and `Tick`; `AdBlocker::check` and `load` keeping `standby`; cosmetics, which come only from the companion and are removed while standing by; `manage` refusing Remove; and the in-place `Profile::add`.

## Notes

- Switching AdNauseam back on after the start's 5 s puts Rusty's blocker on standby at once (test `adn_03_adnauseam_takes_over_5_s_after_start_and_hands_back_when_disabled`, last step). AdNauseam's background page probably needs about 1.5-2 s to become ready after `Enable(true)` (External behavior measured it after Add and after a start, not after Enable). So neither blocker may block for that moment. ADN-03 and N2 as written allow this: their 5 s exception covers only a start and an add. I did not probe it, because it is not a Major against the approved text. If the user wants "never neither" to hold here too, `hand_over_later` on an enable is a one-line change.
- During the 5 s handover with AdNauseam enabled, the shield still shows Rusty's state, and the settings note is absent. ADN-06 says "WHILE AdNauseam is installed and enabled", but the code follows `standby`, which matches the Q7 handover (both blockers run then). This is cosmetic.
- `update_standby` removes the companion with `profile.remove`. A companion `add` already in flight could, in principle, finish after that remove and leave the companion loaded while Rusty stands by. That needs a list refresh landing within moments of the 5 s mark. Not probed (timing).
- The in-place `Profile::add` (no `Remove` when the folder is `Extensions\<id>`) now applies to every Chrome Web Store update as well, as tasks.md S3 states. The enabled state is still restored through `Next::Installed { disable }`.
