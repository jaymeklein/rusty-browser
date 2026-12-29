# ad-noise proofs

**HEAD**: d3901a4
**Tree**: clean
**Shell**: C:/Program Files/Git\bin\bash.exe -o pipefail
**Result**: 24 pass, 0 fail

| Check | Proof | Result |
| --- | --- | --- |
| C1 | `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/measure-shell-memory.ps1 -SeedVault` | pass |
| C2 | `walk` | pass (Walked) |
| NOISE-01 | `run core` | pass |
| NOISE-02 | `run core` | pass |
| NOISE-03 | `run core` | pass |
| NOISE-04 | `run core` | pass |
| NOISE-05 | `run core` | pass |
| NOISE-06 | `run core` | pass |
| NOISE-07 | `run core` | pass |
| NOISE-08 | `run core` | pass |
| NOISE-09 | `run core` | pass |
| NOISE-18 | `run core` | pass |
| NOISE-16 | `run core` | pass |
| NOISE-13 | `run core` | pass |
| NOISE-14 | `run core` | pass |
| NOISE-15 | `run core` | pass |
| NOISE-10 | `run core` | pass |
| NOISE-11 | `run core` | pass |
| NOISE-12 | `run core` | pass |
| NOISE-17 | `run core` | pass |
| Build | `bash scripts/cargo.sh build --workspace --all-targets` | pass |
| Build | `bash scripts/cargo.sh clippy --workspace --all-targets -- -D warnings` | pass |
| Build | `bash scripts/cargo.sh fmt --all --check` | pass |
| Build | `bash scripts/cargo.sh test --workspace` | pass |

## Output

`Run core` - exit 0

```
test unpack::tests::EXT-09 entries_escaping_the_folder_are_refused_and_nothing_is_left ... ok

test result: ok. 28 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.45s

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
     Running tests\helper.rs (target\debug\build\rusty-browser/c67aac2be32fb0e7\out\helper-c67aac2be32fb0e7.exe)

running 2 tests
test FLT-04 c1_a_refresh_in_the_helper_saves_the_engine_and_reports_the_list ... ok
test FLT-17 c1_the_helper_writes_a_new_companion_generation_after_a_refresh ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.08s

   Doc-tests rusty_browser

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

`powershell -NoProfile -ExecutionPolicy Bypass -File scripts/measure-shell-memory.ps1 -SeedVault` - exit 0

```
   Compiling icu_normalizer v2.4.0
   Compiling ecdsa v0.17.1
   Compiling primeorder v0.14.0
   Compiling p256 v0.14.0
   Compiling rsa v0.10.0
   Compiling idna_adapter v1.2.2
   Compiling idna v1.1.0
   Compiling url v2.5.9
   Compiling crx v0.1.0 (D:\Projects\rusty-browser\crates\crx)
   Compiling adblock v0.14.0
   Compiling browser-core v0.1.0 (D:\Projects\rusty-browser\crates\browser-core)
   Compiling rustls-webpki v0.103.17
   Compiling ureq v3.6.1
   Compiling webview2-com v0.39.1
    Finished `release` profile [optimized] target(s) in 1m 46s
```
