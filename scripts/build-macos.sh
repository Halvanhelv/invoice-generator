#!/usr/bin/env bash
# Builds dist/Invoice Generator.app (Release) and dist/invoice-generator-v<version>-macos-universal.dmg
# (the name the in-app updater looks for in a release).
# Signing: ad-hoc (no Developer ID available). The app is NOT notarized.
set -euo pipefail
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
BUILD=$(git rev-list --count HEAD 2>/dev/null || echo 1)
APP="dist/Invoice Generator.app"

targets=(aarch64-apple-darwin)
if rustup target list --installed | grep -q x86_64-apple-darwin; then targets+=(x86_64-apple-darwin); fi
bins=()
for t in "${targets[@]}"; do
  cargo build --release --locked -p invoice-app --target "$t"
  bins+=("target/$t/release/invoice-generator")
done

rm -rf "$APP" && mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
if [ ${#bins[@]} -gt 1 ]; then lipo -create "${bins[@]}" -output "$APP/Contents/MacOS/invoice-generator"; else cp "${bins[0]}" "$APP/Contents/MacOS/invoice-generator"; fi
cp packaging/macos/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"
sed -e "s/@VERSION@/$VERSION/g" -e "s/@BUILD@/$BUILD/g" packaging/macos/Info.plist > "$APP/Contents/Info.plist"
codesign --force --options runtime --entitlements packaging/macos/entitlements.plist --sign - "$APP"
codesign --verify --strict "$APP"
echo "Built $APP ($(lipo -archs "$APP/Contents/MacOS/invoice-generator"))"

DMG="dist/invoice-generator-v$VERSION-macos-universal.dmg"
rm -f dist/Invoice-Generator-*.dmg
STAGE=$(mktemp -d)
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
rm -f "$DMG"
hdiutil create -volname "Invoice Generator" -srcfolder "$STAGE" -ov -format UDZO "$DMG" >/dev/null
rm -rf "$STAGE"
echo "Built $DMG"
