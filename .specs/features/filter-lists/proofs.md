# filter-lists proofs

**HEAD**: f36bd68
**Tree**: clean
**Shell**: C:/Program Files/Git\bin\bash.exe -o pipefail
**Result**: 29 pass, 0 fail

| Check | Proof | Result |
| --- | --- | --- |
| C1 | `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/measure-shell-memory.ps1` | pass |
| C2 | `bash scripts/cargo.sh test -p rusty-browser --test engine -- --online` | pass |
| C3 | `walk` | pass (Walked) |
| C4 | `walk` | pass (Walked) |
| FLT-01 | `run core` | pass |
| FLT-02 | `run core` | pass |
| FLT-03 | `run core` | pass |
| FLT-04 | `run core` | pass |
| FLT-05 | `run core` | pass |
| FLT-06 | `run core` | pass |
| FLT-07 | `run core` | pass |
| FLT-08 | `run core` | pass |
| FLT-09 | `run core` | pass |
| FLT-10 | `run core` | pass |
| FLT-11 | `run core` | pass |
| FLT-12 | `run core` | pass |
| FLT-13 | `run core` | pass |
| FLT-14 | `run core` | pass |
| FLT-15 | `run core` | pass |
| FLT-16 | `run core` | pass |
| FLT-17 | `run core` | pass |
| FLT-18 | `run core` | pass |
| FLT-19 | `run core` | pass |
| FLT-20 | `run core` | pass |
| FLT-21 | `run core` | pass |
| Build | `bash scripts/cargo.sh build --workspace --all-targets` | pass |
| Build | `bash scripts/cargo.sh clippy --workspace --all-targets -- -D warnings` | pass |
| Build | `bash scripts/cargo.sh fmt --all --check` | pass |
| Build | `bash scripts/cargo.sh test --workspace` | pass |

## Output

`Run core` - exit 0

```
test unpack::tests::EXT-09 entries_escaping_the_folder_are_refused_and_nothing_is_left ... ok

test result: ok. 26 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.42s

   Doc-tests browser_core

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

   Doc-tests crx

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

`Run app` - exit 0

```
test MEM-08 MEM-09 the settings page shows the times, sends edits and shows the error ... ok
test BOOK-04 BOOK-05 the bookmarks page lists, deletes and shows its empty message ... ok
test EXTM-01 EXTM-02 the extensions page lists rows, shows its empty message and sends switch and remove ... ok
test EXTM-03 EXTP-02 EXTP-03 a switched-off extension stays off after a restart; its popup sizes to content and closes on deactivation ... ok
test SESS-02 a persistent cookie is sent again after the browser restarts ... ok
test ADB-01 blocked requests fail as network errors without reaching the server ... ok
test EXT-08 EXT-11 EXT-12 EXT-14 a verified package loads with its store ID, runs in open tabs, updates in place, and a broken folder is refused ... ok
test EXT-12 EXT-14 a refused update puts the previous version back in the engine, still disabled ... ok

test result: ok. 0 failed
   Doc-tests rusty_browser

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

`powershell -NoProfile -ExecutionPolicy Bypass -File scripts/measure-shell-memory.ps1` - exit 0

```
rusty-browser.exe private bytes: 27.8 MB (budget 30 MB)
    Finished `release` profile [optimized] target(s) in 0.25s
```

`bash scripts/cargo.sh test -p rusty-browser --test engine -- --online` - exit 0

```
    uBlock Origin 1.78.2: 205 scriptlets and stand-ins
    Complete: 85
    without the blocker 12%, with the default lists 85%
test ADB-01 ADB-02 ADB-03 superadblocktest.com scores higher with EasyList and EasyPrivacy than without ... ok
    installed uBlock Origin Lite 2026.1223.54; popup popup.html is 273x223
test EXT-04 EXT-08 C2 uBlock Origin Lite installs from the real Chrome Web Store with its store ID ... ok
    youtube.com without the blocker: /watch?v=dQw4w9WgXcQ fields=[adPlacements playerAds] ad-showing=false | click /watch?v=nMAcZp5Tpjw&list=RDnMAcZp5Tpjw&start_radio=1&pp=oAcB | /watch?v=nMAcZp5Tpjw&list=RDnMAcZp5Tpjw&start_radio=1 fields=[adPlacements playerAds] ad-showing=false
    testyourbrowser.com: element filtering and ad network request Blocked|Blocked
    adblockbench.com: Test complete. Score 83 out of 100. Cosmetic results: ["Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked"]
    youtube.com with the blocker: /watch?v=dQw4w9WgXcQ fields=[] ad-showing=false | click /watch?v=yPYZpwSpKmA&list=RDyPYZpwSpKmA&start_radio=1&pp=oAcB | /watch?v=yPYZpwSpKmA&list=RDyPYZpwSpKmA&start_radio=1 fields=[] ad-showing=false
test FLT-17 FLT-18 C2 with the default lists and the companion, testyourbrowser.com and adblockbench.com see ads and bait hidden and blocked, and YouTube plays no ad on a loaded or clicked video ... ok

test result: ok. 0 failed
    Finished `test` profile [unoptimized + debuginfo] target(s) in 0.26s
     Running tests\engine.rs (target\debug\build\rusty-browser/160ff91acbe71c29\out\engine-160ff91acbe71c29.exe)
```
