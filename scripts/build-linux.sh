#!/usr/bin/env bash
# Builds dist/invoice-generator-v<version>-<arch>-unknown-linux-gnu.tar.gz (the name the in-app
# updater looks for) on a Linux machine (or in Docker:
#   docker run --rm -v "$PWD":/src -w /src rust:1.99 scripts/build-linux.sh).
set -euo pipefail
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
ARCH=$(uname -m)
cargo build --release --locked -p invoice-app
OUT="dist/invoice-generator-v$VERSION-$ARCH-unknown-linux-gnu"
rm -rf "$OUT" && mkdir -p "$OUT"
cp target/release/invoice-generator packaging/linux/invoice-generator.desktop packaging/linux/invoice-generator.png "$OUT/"
cp packaging/linux/install.sh "$OUT/"
# Beside the program, the marker lets the updater replace it (data stays in the XDG folders).
cp packaging/linux/invoice-generator-portable.txt "$OUT/"
tar -C dist -czf "$OUT.tar.gz" "$(basename "$OUT")"
echo "Built $OUT.tar.gz"
