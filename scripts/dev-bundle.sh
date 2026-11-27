#!/usr/bin/env bash
# Wraps the debug binary in an app bundle for quick visual checks (dist/dev/Invoice Generator.app).
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build -p invoice-app
APP="dist/dev/Invoice Generator.app"
rm -rf "$APP" && mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/debug/invoice-generator "$APP/Contents/MacOS/"
cp packaging/macos/AppIcon.icns "$APP/Contents/Resources/"
sed -e "s/@VERSION@/dev/g" -e "s/@BUILD@/0/g" packaging/macos/Info.plist > "$APP/Contents/Info.plist"
codesign --force --options runtime --entitlements packaging/macos/entitlements.plist --sign - "$APP" 2>/dev/null
echo "$APP"
