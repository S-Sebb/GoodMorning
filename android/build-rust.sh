#!/usr/bin/env bash
# Wrapper around `rust/scripts/build_android_lib.py` to cross-compile `gm_android`.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
exec python3 "$REPO_ROOT/rust/scripts/build_android_lib.py" "$@"
