#!/usr/bin/env bash
# Quit the running app before upgrading. Use build-tauri.sh for the legacy version.
set -euo pipefail
cd "$(dirname "$0")/app-gpui"
cargo build --release
if [[ $(uname -s) != Darwin ]]; then
  echo "GPUI release executable built. See app-gpui/README.md for packaging."
  exit 0
fi
target_dir=$(cargo metadata --no-deps --format-version 1 |
  python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
app='/Applications/Code Action.app'
stage=$(mktemp -d /Applications/.code-action.XXXXXX)
trap 'rm -rf "$stage"' EXIT
staged_app="$stage/Code Action.app"
GPUI_BINARY="$target_dir/release/code-action-gpui" bash packaging/package.sh macos-app "$staged_app"
codesign --verify --deep --strict "$staged_app"
python3 - "$staged_app" "$app" <<'PY'
import ctypes
import os
import sys
source, target = map(os.fsencode, sys.argv[1:])
rename = ctypes.CDLL(None, use_errno=True).renamex_np
RENAME_SWAP, RENAME_EXCL = 0x2, 0x4
if rename(source, target, RENAME_SWAP if os.path.lexists(target) else RENAME_EXCL):
    raise SystemExit(f"安装失败：{os.strerror(ctypes.get_errno())}")
PY
