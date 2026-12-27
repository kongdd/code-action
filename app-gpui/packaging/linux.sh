#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
binary=${GPUI_BINARY:-target/release/code-action-gpui}
test -x "$binary"

libraries=$(ldd "$binary")
printf '%s\n' "$libraries"
[[ $libraries != *'not found'* ]]

version=$(awk -F '"' '/^version = "/ { print $2; exit }' Cargo.toml)
arch=$(dpkg --print-architecture)
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
root="$stage/deb"
install -Dm755 "$binary" "$root/usr/bin/code-action-gpui"
install -Dm644 ../assets/bundle/128x128.png "$root/usr/share/icons/hicolor/128x128/apps/code-action.png"
mkdir -p "$root/DEBIAN" "$root/usr/share/applications"
cat > "$root/DEBIAN/control" <<EOF
Package: code-action-gpui
Version: $version
Architecture: $arch
Maintainer: kongdd
Depends: libc6, libgcc-s1, libfontconfig1, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libxcb1, libvulkan1
Description: Code Action native project and file launcher
EOF
cat > "$root/usr/share/applications/code-action-gpui.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Code Action
Exec=code-action-gpui
Icon=code-action
Terminal=false
Categories=Utility;Development;
EOF

mkdir -p dist
deb="dist/code-action-gpui-linux-$arch.deb"
dpkg-deb --root-owner-group --build "$root" "$deb"
dpkg-deb --info "$deb"
dpkg-deb --contents "$deb"
