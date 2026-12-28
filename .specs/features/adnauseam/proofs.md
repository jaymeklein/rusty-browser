# adnauseam proofs

**HEAD**: 069e529
**Tree**: clean
**Shell**: C:/Program Files/Git\bin\bash.exe -o pipefail
**Result**: 14 pass, 0 fail

| Check | Proof | Result |
| --- | --- | --- |
| C1 | `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/measure-shell-memory.ps1` | pass |
| C2 | `bash scripts/cargo.sh test -p rusty-browser --test engine -- --online --only=adnauseam` | pass |
| C3 | `walk` | pass (Walked) |
| ADN-01 | `run core` | pass |
| ADN-02 | `run core` | pass |
| ADN-07 | `run core` | pass |
| ADN-03 | `run core` | pass |
| ADN-06 | `run core` | pass |
| ADN-04 | `run core` | pass |
| ADN-05 | `run core` | pass |
| Build | `bash scripts/cargo.sh build --workspace --all-targets` | pass |
| Build | `bash scripts/cargo.sh clippy --workspace --all-targets -- -D warnings` | pass |
| Build | `bash scripts/cargo.sh fmt --all --check` | pass |
| Build | `bash scripts/cargo.sh test --workspace` | pass |

## Output

`Run core` - exit 0

```
test unpack::tests::EXT-09 entries_escaping_the_folder_are_refused_and_nothing_is_left ... ok

test result: ok. 28 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.42s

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
     Running tests\helper.rs (target\debug\build\rusty-browser/87b5b3b25febe689\out\helper-87b5b3b25febe689.exe)

running 2 tests
test FLT-17 c1_the_helper_writes_a_new_companion_generation_after_a_refresh ... ok
test FLT-04 c1_a_refresh_in_the_helper_saves_the_engine_and_reports_the_list ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.13s

   Doc-tests rusty_browser

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

`powershell -NoProfile -ExecutionPolicy Bypass -File scripts/measure-shell-memory.ps1` - exit 0

```
rusty-browser.exe private bytes: 26.5 MB (budget 30 MB)
   Compiling browser-core v0.1.0 (D:\Projects\rusty-browser\crates\browser-core)
   Compiling rusty-browser v0.1.0 (D:\Projects\rusty-browser\crates\rusty-browser)
    Finished `release` profile [optimized] target(s) in 42.94s
```

`bash scripts/cargo.sh test -p rusty-browser --test engine -- --online --only=adnauseam` - exit 0

```
installed AdNauseam 3.29.6
test ADN-01 C2 adnauseam: the real pinned release downloads from GitHub, matches its checksum and runs ... ok

test result: ok. 0 failed
    Finished `test` profile [unoptimized + debuginfo] target(s) in 0.97s
     Running tests\engine.rs (target\debug\build\rusty-browser/62b2dfedac493175\out\engine-62b2dfedac493175.exe)
```
