#!/usr/bin/env bash
# Runs `cargo test` and prints each test with its requirement ID in spec form.
#   tab_01_opens_one_tab  ->  TAB-01 opens_one_tab
# Ignored tests are reported as SKIPPED so they never count as proof.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
bash "$here/cargo.sh" test "$@" 2>&1 \
  | sed -E 's/ \.\.\. ignored/ ... SKIPPED/; s/\b([a-z]+)_([0-9]{2})_/\U\1\E-\2 /g'
