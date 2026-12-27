# Browser MVP verification

verified_sha: 229873bb1bd2f1268e7b6334c5160994124f94c2
**Verdict**: FAIL
**Proofs**: `proofs.md` at 229873b
**Verifier**: independent sub-agent (author != verifier)
fix_pass_sha: 74fb51e03539fc8e620f80b13ccb6bdb9be12da5

## Findings

| Finding | Probe | Fix | Closed |
| --- | --- | --- | --- |
| A refused update uninstalls the version that was already installed. `Profile::add` (engine/profile.rs) removes the existing extension from the WebView2 profile before it adds the new folder. When the engine refuses the new folder, `Extensions::added` → `crx::unpack::restore` puts the old folder back on disk, but nothing adds it to the profile again. So the previous version stops running, drops out of the Extensions menu and `rusty://extensions`, and only comes back at the next start through the first-listing re-add, and then enabled even if the user had switched it off. This breaks EXT-12 (keep its ID and enabled state) and EXT-14 on a replace, and design R8 ("`.old` is renamed back, `add` runs on it ... the previous version stays installed and listed"). | Real WebView2, scratch copy at HEAD, driven through `browser_core::extensions::Extensions` and `engine::profile::Profile`: install "Title Tagger" 1.0.0, which is listed. Then `prepare` a 2.0.0 package whose manifest names a missing content script; it verifies and unpacks. `profile.add` → `Added Err("... (0x80004005)")`, then `added()` → `Done("The engine refused this extension: ...")`. Profile list afterwards: only the two Microsoft component extensions. `Extensions\<id>` exists with manifest version 1.0.0, and `installed()` is `[]` (expected: 1.0.0 still installed, listed and running, with its enabled state) | After a refused replace, once `restore` has put `.old` back, call `ProfileOps::add` on the restored folder, then apply `Enable(false)` when `was_enabled == Some(false)`. Show EXT-14's message. Turn the probe into an engine test. | 74fb51e - a refusal adds the restored folder back and disables it again if it was off; the probe is the engine test `EXT-12 EXT-14 a refused update puts the previous version back in the engine, still disabled` |

## Notes

- CRX verification held on reading: every proof must verify over `CRX3 SignedData\0 ‖ len ‖ signed_header_data ‖ archive`, the signed `crx_id` must be 16 bytes and equal the requested ID, and a proof key must derive that ID. Nothing is written before `verify` returns, because `unpack` takes only `VerifiedCrx`.
- Windows path tricks in archive entries were probed through `install::prepare`: `.. /x`, `... /x`, `a/.. /.. /x`, `CON` and `a/NUL.js` were refused with "Unsafe extension archive" and left no files. `..∕x` (U+2215) unpacked as an ordinary file inside the extension folder. Nothing escaped.
- Removing an extension was probed against the real engine while its content script was running: `Remove` succeeded and `delete_folder` removed `Extensions\<id>` right away, so a removed extension does not come back through the startup re-add.
- `store::load_json`: when a read fails for a reason other than NotFound (for example a sharing violation), it quarantines, and if that rename also fails it returns the default with `quarantined: None`. The browser then starts that store empty, shows no DATA-02 message, and the next successful save overwrites the original file. Not probed, because it depends on the environment.
- `unpack::restore` deletes the new folder before it renames `.old` back. If the delete fails partway, `.old` stays. At the next start `recover` finds `<id>` present and deletes `.old`, which leaves the refused version in place.
- When the install worker thread cannot be spawned (`jobs.rs`), the `InstallGuard` entry is never released. That ID then answers "Already installing" until restart.
- ADB-08 pause for worker requests: service and shared worker requests use the request's own origin as the source (design R6), so a paused site's worker requests to ad hosts are still blocked. This is a documented design choice.
- HIST-01: `record` takes `tab.title` at `LoadFinished`, which can still be the previous page's title. `retitle` corrects it later only when the new title is not empty, so an untitled page can keep the previous page's title in history.
- Two running instances share `data\*.json`, and each one's flush overwrites the other's history and bookmarks. The spec says nothing about this.
- Logging a refused IPC command: `warn!` says only "ignored a privileged command from a web page", and the origin goes to `debug!` (OBS-01). SEC-01 asks for the warning to name the origin. This trades SEC-01's wording against OBS-01's; it is not a security issue.
