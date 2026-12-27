#!/usr/bin/env bash
# Runs `cargo test` and prints each test with its requirement ID in spec form.
#   tab_01_opens_one_tab  ->  TAB-01 opens_one_tab
#   adb_08_adb_09_shield  ->  ADB-08 ADB-09 shield
# Ignored tests are reported as SKIPPED so they never count as proof.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
bash "$here/cargo.sh" test "$@" 2>&1 \
  | sed -E 's/ \.\.\. ignored/ ... SKIPPED/; :id; s/(^|[^A-Za-z0-9])([a-z]+)_([0-9]{2})_/\1\U\2\E-\3 /; t id'
