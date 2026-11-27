#!/usr/bin/env bash
# Collects a release's files in dist/release/: the macOS image, any Linux archives already built
# (scripts/build-linux.sh), checksums.txt and its signature. These are exactly the assets the
# in-app updater expects on the GitHub release v<version>.
#
#   scripts/release.sh            # builds the macOS image first
#   SKIP_BUILD=1 scripts/release.sh
set -euo pipefail
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[ -n "${SKIP_BUILD:-}" ] || scripts/build-macos.sh
OUT=dist/release
rm -rf "$OUT" && mkdir -p "$OUT"
shopt -s nullglob
for f in dist/invoice-generator-v"$VERSION"-macos-universal.dmg dist/invoice-generator-v"$VERSION"-*-unknown-linux-gnu.tar.gz; do
  cp "$f" "$OUT/"
done
( cd "$OUT" && shasum -a 256 invoice-generator-v"$VERSION"-* > checksums.txt )
scripts/sign-checksums.sh "$OUT/checksums.txt"
ls -1 "$OUT"
