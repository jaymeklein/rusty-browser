#!/usr/bin/env bash
# Runs cargo with ~/.cargo/bin on PATH, for shells started before rustup was installed.
set -euo pipefail
if ! command -v cargo >/dev/null 2>&1; then
  export PATH="$HOME/.cargo/bin:$PATH"
fi
exec cargo "$@"
