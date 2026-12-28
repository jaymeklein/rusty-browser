# browser-mvp proofs

**HEAD**: 7079a1b
**Tree**: clean
**Shell**: C:/Program Files/Git\bin\bash.exe -o pipefail
**Result**: 89 pass, 0 fail

| Check | Proof | Result |
| --- | --- | --- |
| C1 | `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/measure-shell-memory.ps1` | pass |
| C2 | `bash scripts/cargo.sh test -p rusty-browser --test engine -- --online` | pass |
| C3 | `walk` | pass (Walked) |
| TAB-01 | `run core` | pass |
| TAB-02 | `run core` | pass |
| TAB-03 | `run core` | pass |
| TAB-04 | `run core` | pass |
| TAB-05 | `run core` | pass |
| TAB-06 | `run core` | pass |
| TAB-07 | `run core` | pass |
| NAV-01 | `run core` | pass |
| NAV-02 | `run core` | pass |
| NAV-03 | `run core` | pass |
| NAV-04 | `run core` | pass |
| NAV-05 | `run core` | pass |
| NAV-06 | `run core` | pass |
| NAV-07 | `run core` | pass |
| NAV-08 | `run core` | pass |
| NAV-09 | `run core` | pass |
| NAV-10 | `run core` | pass |
| MEM-01 | `run app` | pass |
| MEM-02 | `run core` | pass |
| MEM-03 | `run core` | pass |
| MEM-04 | `run core` | pass |
| MEM-05 | `run core` | pass |
| MEM-06 | `run core` | pass |
| MEM-07 | `run core` | pass |
| MEM-08 | `run core` | pass |
| MEM-09 | `run core` | pass |
| MEM-10 | `run core` | pass |
| SESS-01 | `run app` | pass |
| SESS-02 | `run app` | pass |
| EXT-01 | `run core` | pass |
| EXT-02 | `run core` | pass |
| EXT-03 | `run core` | pass |
| EXT-04 | `run core` | pass |
| EXT-05 | `run core` | pass |
| EXT-06 | `run core` | pass |
| EXT-07 | `run core` | pass |
| EXT-08 | `run core` | pass |
| EXT-09 | `run core` | pass |
| EXT-10 | `run core` | pass |
| EXT-11 | `run core` | pass |
| EXT-12 | `run core` | pass |
| EXT-13 | `run core` | pass |
| EXT-14 | `run core` | pass |
| EXTM-01 | `run core` | pass |
| EXTM-02 | `run core` | pass |
| EXTM-03 | `run core` | pass |
| EXTM-04 | `run core` | pass |
| EXTP-01 | `run core` | pass |
| EXTP-02 | `run core` | pass |
| EXTP-03 | `run core` | pass |
| EXTP-04 | `run core` | pass |
| HIST-01 | `run core` | pass |
| HIST-02 | `run core` | pass |
| HIST-03 | `run core` | pass |
| HIST-04 | `run core` | pass |
| HIST-05 | `run core` | pass |
| HIST-06 | `run core` | pass |
| HIST-07 | `run core` | pass |
| BOOK-01 | `run core` | pass |
| BOOK-02 | `run core` | pass |
| BOOK-03 | `run core` | pass |
| BOOK-04 | `run core` | pass |
| BOOK-05 | `run core` | pass |
| ADB-01 | `run core` | pass |
| ADB-02 | `run core` | pass |
| ADB-03 | `run core` | pass |
| ADB-04 | `run core` | pass |
| ADB-05 | `run core` | pass |
| ADB-06 | `run core` | pass |
| ADB-07 | `run core` | pass |
| SEC-01 | `run core` | pass |
| SEC-02 | `run app` | pass |
| PRIV-01 | `run core` | pass |
| PRIV-02 | `run app` | pass |
| DATA-01 | `run core` | pass |
| DATA-02 | `run core` | pass |
| DATA-03 | `run core` | pass |
| DATA-04 | `run core` | pass |
| OBS-01 | `run app` | pass |
| ADB-08 | `run core` | pass |
| ADB-09 | `run core` | pass |
| ADB-10 | `run core` | pass |
| Build | `bash scripts/cargo.sh build --workspace --all-targets` | pass |
| Build | `bash scripts/cargo.sh clippy --workspace --all-targets -- -D warnings` | pass |
| Build | `bash scripts/cargo.sh fmt --all --check` | pass |
| Build | `bash scripts/cargo.sh test --workspace` | pass |

## Output

`Run core` - exit 0

```
test unpack::tests::EXT-09 entries_escaping_the_folder_are_refused_and_nothing_is_left ... ok

test result: ok. 26 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.46s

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
   Compiling crypto-primes v0.7.2
   Compiling idna_adapter v1.2.2
   Compiling ecdsa v0.17.1
   Compiling idna v1.1.0
   Compiling primeorder v0.14.0
   Compiling rsa v0.10.0
   Compiling url v2.5.9
   Compiling p256 v0.14.0
   Compiling adblock v0.14.0
   Compiling crx v0.1.0 (D:\Projects\rusty-browser\crates\crx)
   Compiling browser-core v0.1.0 (D:\Projects\rusty-browser\crates\browser-core)
   Compiling rustls-webpki v0.103.17
   Compiling ureq v3.6.1
   Compiling webview2-com v0.39.1
    Finished `release` profile [optimized] target(s) in 1m 43s
```

`bash scripts/cargo.sh test -p rusty-browser --test engine -- --online` - exit 0

```
    uBlock Origin 1.78.2: 205 scriptlets and stand-ins
    Complete: 85
    without the blocker 12%, with the default lists 85%
test ADB-01 ADB-02 ADB-03 superadblocktest.com scores higher with EasyList and EasyPrivacy than without ... ok
    installed uBlock Origin Lite 2026.1223.54; popup popup.html is 273x223
test EXT-04 EXT-08 C2 uBlock Origin Lite installs from the real Chrome Web Store with its store ID ... ok
    youtube.com without the blocker: /watch?v=dQw4w9WgXcQ fields=[adPlacements playerAds] ad-showing=false | click /watch?v=djV11Xbc914&list=RDdjV11Xbc914&start_radio=1&pp=oAcB | /watch?v=djV11Xbc914&list=RDdjV11Xbc914&start_radio=1 fields=[playerAds adSlots] ad-showing=true
    testyourbrowser.com: element filtering and ad network request Blocked|Blocked
    adblockbench.com: Test complete. Score 83 out of 100. Cosmetic results: ["Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked", "Cosmetic: Blocked"]
    youtube.com with the blocker: /watch?v=dQw4w9WgXcQ fields=[adPlacements] ad-showing=false | click /watch?v=yPYZpwSpKmA&list=RDyPYZpwSpKmA&start_radio=1&pp=oAcB | /watch?v=yPYZpwSpKmA&list=RDyPYZpwSpKmA&start_radio=1 fields=[] ad-showing=false
test FLT-17 FLT-18 C2 with the default lists and the companion, testyourbrowser.com and adblockbench.com see ads and bait hidden and blocked, and YouTube plays no ad on a loaded or clicked video ... ok

test result: ok. 0 failed
    Finished `test` profile [unoptimized + debuginfo] target(s) in 0.51s
     Running tests\engine.rs (target\debug\build\rusty-browser/160ff91acbe71c29\out\engine-160ff91acbe71c29.exe)
```
