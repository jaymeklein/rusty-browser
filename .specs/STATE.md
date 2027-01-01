# Project State

## Decisions

None yet. Feature-local decisions live in each feature's design.md.

## Testing

> The repo had no tests or guidelines before `browser-mvp`. This table was proposed with that feature's tasks and is confirmed by their approval.

| Code layer | Test type | Depth | Location | Command |
| --- | --- | --- | --- | --- |
| `crx` (store input, CRX3 parse/verify, unpack, manifest) | unit, with test CRXs built and signed in the tests from fixture keys | every criterion 1:1, every listed edge case and error message | `#[cfg(test)]` modules in `crates/crx/src/`, keys in `crates/crx/tests/fixtures/` | `bash scripts/test-ids.sh -p crx` |
| `browser-core` (controller, models, stores, ad-block, IPC) | unit, with fakes for `Shell`, `Engine`, `ProfileOps`, `Downloader` and an explicit clock | every criterion 1:1, all branches of each rule | `#[cfg(test)]` modules in `crates/browser-core/src/` | `bash scripts/test-ids.sh -p browser-core` |
| `rusty-browser` adapters without a window (`net.rs`, paths, logging) | integration against a local TCP server and temp folders | happy, edge and error path per criterion | `#[cfg(test)]` modules in `crates/rusty-browser/src/` | `bash scripts/test-ids.sh -p rusty-browser --lib` |
| `rusty-browser` engine adapter (real WebView2) | end-to-end in a hidden window, `harness = false`, printing `test <ID> ... ok` | one scenario per criterion that depends on engine behaviour | `crates/rusty-browser/tests/engine.rs` | `bash scripts/test-ids.sh -p rusty-browser --test engine` |
| Win32 controls and layout | none beyond build, clippy and the walk | - | - | - |

Test names start with the requirement ID in snake case (`tab_01_opens_one_tab`). `scripts/test-ids.sh` runs `cargo test` and rewrites `tab_01_` to `TAB-01 ` in the output, and `... ignored` to `... SKIPPED`, so an ignored test never proves anything. `scripts/cargo.sh` puts `~/.cargo/bin` on `PATH` for shells that predate the Rust install.

## Handoff

All four features (`browser-mvp`, `filter-lists`, `adnauseam`, `ad-noise`) are complete: proofs rerun green at `6f63c5b`, and `validate_verification.py` passes for each (tree clean at `0904c91`). Recent fixes also keep Rusty from stealing focus on launch or during tests.
