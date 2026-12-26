#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
binary=${GPUI_BINARY:-target/release/code-action-gpui}
version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -1)
test -x "$binary"
mkdir -p dist
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
case "${1:-}" in
  macos|macos-app)
    app="$stage/Code Action.app"
    mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
    executable="$app/Contents/MacOS/code-action-gpui"
    install -m 755 "$binary" "$executable"
    strip -x "$executable"
    cp ../assets/bundle/icon.icns "$app/Contents/Resources/icon.icns"
    cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>code-action-gpui</string>
<key>CFBundleIdentifier</key><string>io.github.kongdd.code-action</string>
<key>CFBundleName</key><string>Code Action</string>
<key>CFBundleDisplayName</key><string>Code Action</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>CFBundleIconFile</key><string>icon.icns</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
EOF
    plutil -lint "$app/Contents/Info.plist"
    identity=${SIGN_IDENTITY:-$(git config --get codeaction.signIdentity || true)}
    if [[ $1 == macos && ${GITHUB_ACTIONS:-} == true && -z $identity ]]; then
      identity=-  # CI smoke-test artifact only.
    elif ! security find-identity -v -p codesigning |
      awk -v id="$identity" 'length(id) == 40 && $2 == id { found = 1 } END { exit !found }'; then
      echo 'Set SIGN_IDENTITY to a valid code-signing fingerprint.' >&2
      exit 1
    fi
    codesign --force --sign "$identity" "$app"
    codesign --verify --deep --strict "$app"
    if [[ "$1" == macos-app ]]; then
      test -n "${2:-}" || { echo "macos-app requires destination" >&2; exit 2; }
      ditto "$app" "$2"
      codesign --verify --deep --strict "$2"
      exit 0
    fi
    ln -s /Applications "$stage/Applications"
    dmg="dist/code-action-gpui-macos-$(uname -m).dmg"
    # ULMO requires macOS 10.15 or later.
    hdiutil create -ov -volname "Code Action" -srcfolder "$stage" -format ULMO "$dmg"
    codesign --force --sign "$identity" "$dmg"
    codesign --verify --strict "$dmg"
    hdiutil verify "$dmg"
    ;;
  linux)
    root="$stage/deb"
    install -Dm755 "$binary" "$root/usr/bin/code-action-gpui"
    install -Dm644 ../assets/bundle/128x128.png "$root/usr/share/icons/hicolor/128x128/apps/code-action.png"
    mkdir -p "$root/DEBIAN" "$root/usr/share/applications"
    cat > "$root/DEBIAN/control" <<EOF
Package: code-action-gpui
Version: $version
Architecture: $(dpkg --print-architecture)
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
    ldd "$binary" | tee "$stage/ldd.txt"
    if grep -q "not found" "$stage/ldd.txt"; then exit 1; fi
    deb="dist/code-action-gpui-linux-$(dpkg --print-architecture).deb"
    dpkg-deb --root-owner-group --build "$root" "$deb"
    dpkg-deb --info "$deb"
    dpkg-deb --contents "$deb"
    ;;
  *) echo "usage: $0 macos|linux" >&2; exit 2 ;;
esac
