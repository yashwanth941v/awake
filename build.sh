#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"

out="${1:-$PWD/build}"
mkdir -p "$out"
out="$(cd "$out" && pwd)"

echo "Building pure Rust release binaries..."
cargo build --release --workspace

app="$out/Awake.app"
rm -rf "$app"
mkdir -p "$app/Contents/"{MacOS,Resources}

# Compile app icon and menu bar symbols
xcrun actool --output-format human-readable-text --platform macosx --minimum-deployment-target 14.0 \
  --target-device mac --app-icon Awake --output-partial-info-plist "$out/icon.plist" \
  --compile "$app/Contents/Resources" Packaging/Symbols.xcassets Packaging/Awake.icon >/dev/null

cp target/release/awake-app "$app/Contents/MacOS/Awake"
cp target/release/awake "$out/awake"
cp target/release/awake-guard "$out/com.yashwanth.awake.guard"
cp -R Skills "$app/Contents/Resources/"
cp LICENSE NOTICE "$app/Contents/Resources/"
cp Packaging/Info.plist "$app/Contents/"
cp Packaging/com.yashwanth.awake.guard.plist "$out/"

# Ad-hoc or team codesign
identity="${SIGN_IDENTITY:--}"
codesign --force --sign "$identity" "$app"
codesign --force --sign "$identity" --identifier com.yashwanth.awake.cli "$out/awake"
codesign --force --sign "$identity" --identifier com.yashwanth.awake.guard "$out/com.yashwanth.awake.guard"

echo ""
echo "=== Pure Rust Build Artifacts ==="
ls -lh "$app/Contents/MacOS/Awake" "$out/awake" "$out/com.yashwanth.awake.guard"
du -sh "$app"
