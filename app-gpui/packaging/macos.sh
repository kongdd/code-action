#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
if (( $# > 1 )); then
  echo "usage: $0 [app-destination]" >&2
  exit 2
fi
destination=${1:-}
binary=${GPUI_BINARY:-target/release/code-action-gpui}
test -x "$binary"

fingerprint=889212A448F34BC42B2424035BB9485DE4942F52
identity=${SIGN_IDENTITY:-$(git config --get codeaction.signIdentity || true)}
if [[ ${GITHUB_ACTIONS:-} == true && ${GPUI_CI_SMOKE_TEST:-} == true && -z $identity ]]; then
  identity=-
elif [[ $identity != "$fingerprint" ]] || ! security find-identity -v -p codesigning |
  awk -v id="$fingerprint" '$2 == id { found = 1 } END { exit !found }'; then
  echo "KongDD Code Signing required: SIGN_IDENTITY=$fingerprint" >&2
  exit 1
fi

version=$(awk -F '"' '/^version = "/ { print $2; exit }' Cargo.toml)
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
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
codesign --force --sign "$identity" "$app"
codesign --verify --deep --strict "$app"

if [[ -n $destination ]]; then
  ditto "$app" "$destination"
  codesign --verify --deep --strict "$destination"
  exit 0
fi

mkdir -p dist
ln -s /Applications "$stage/Applications"
dmg="dist/code-action-gpui-macos-$(uname -m).dmg"
# ULMO requires macOS 10.15 or later.
hdiutil create -ov -volname "Code Action" -srcfolder "$stage" -format ULMO "$dmg"
codesign --force --sign "$identity" "$dmg"
codesign --verify --strict "$dmg"
hdiutil verify "$dmg"
