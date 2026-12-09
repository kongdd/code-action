#!/usr/bin/env bash
# macOS：请先手动退出旧版，再运行此脚本构建并安装。
set -euo pipefail
cd "$(dirname "$0")/app"

[[ $(uname -s) == Darwin ]] || exec npm run app:build

npm run app:build -- --bundles app
target_dir=$(cd src-tauri && cargo metadata --no-deps --format-version 1 |
  node -p 'JSON.parse(require("node:fs").readFileSync(0, "utf8")).target_directory')

# 在目标卷暂存，签名验证通过后再原子发布。
app='/Applications/Code Action.app'
stage=$(mktemp -d /Applications/.code-action.XXXXXX)
trap 'rm -rf "$stage"' EXIT
staged_app="$stage/Code Action.app"
ditto "$target_dir/release/bundle/macos/Code Action.app" "$staged_app"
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
