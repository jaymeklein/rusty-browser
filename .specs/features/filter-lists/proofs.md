# filter-lists proofs

**HEAD**: 6f63c5b
**Tree**: clean
**Shell**: C:/Program Files/Git\bin\bash.exe -o pipefail
**Result**: 30 pass, 0 fail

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
| FLT-22 | `run core` | pass |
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

test result: ok. 28 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.26s

   Doc-tests browser_core

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

   Doc-tests crx

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

`Run app` - exit 0

```

test result: ok. 0 failed
     Running tests\helper.rs (target\debug\build\rusty-browser/b1e5d2eef7c7f99b\out\helper-b1e5d2eef7c7f99b.exe)

running 2 tests
test FLT-17 c1_the_helper_writes_a_new_companion_generation_after_a_refresh ... ok
test FLT-04 c1_a_refresh_in_the_helper_saves_the_engine_and_reports_the_list ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.08s

   Doc-tests rusty_browser

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

`powershell -NoProfile -ExecutionPolicy Bypass -File scripts/measure-shell-memory.ps1` - exit 0

```
rusty-browser.exe private bytes: 25.8 MB (budget 30 MB)
    Finished `release` profile [optimized] target(s) in 0.18s
```

`bash scripts/cargo.sh test -p rusty-browser --test engine -- --online` - exit 0

```
    Complete: 91
    without the blocker 12%, with the default lists 91%
test ADB-01 ADB-02 ADB-03 superadblocktest.com scores higher with EasyList and EasyPrivacy than without ... ok
    installed uBlock Origin Lite 2026.1228.1533; popup popup.html is 273x223
test EXT-04 EXT-08 C2 uBlock Origin Lite installs from the real Chrome Web Store with its store ID ... ok
    youtube.com without the blocker: /watch?v=dQw4w9WgXcQ fields=[adPlacements playerAds] ad-showing=false | click /watch?v=Xe4O_JbQ7-M&list=RDXe4O_JbQ7-M&start_radio=1&pp=oAcB | /watch?v=Xe4O_JbQ7-M&list=RDXe4O_JbQ7-M&start_radio=1 fields=[adPlacements playerAds adSlots] ad-showing=true
    testyourbrowser.com: element filtering and ad network request Blocked|Blocked
    adblockbench.com: Test complete. Score 83 out of 100. Cosmetic results: ["Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked"]
    youtube.com with the blocker: /watch?v=dQw4w9WgXcQ fields=[adPlacements] ad-showing=false | click /watch?v=djV11Xbc914&list=RDdjV11Xbc914&start_radio=1&pp=oAcB | /watch?v=djV11Xbc914&list=RDdjV11Xbc914&start_radio=1 fields=[playerAds] ad-showing=false
    weather.com ad-blocker messages: []
test FLT-17 FLT-18 C2 with the default lists and the companion, testyourbrowser.com and adblockbench.com see ads and bait hidden and blocked, and YouTube plays no ad on a loaded or clicked video (weather.com's ad-blocker message is printed) ... ok

test result: ok. 0 failed
    Finished `test` profile [unoptimized + debuginfo] target(s) in 0.18s
     Running tests\engine.rs (target\debug\build\rusty-browser/934acacd2a40db2d\out\engine-934acacd2a40db2d.exe)
```
