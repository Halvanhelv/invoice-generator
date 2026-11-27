#!/usr/bin/env sh
# Installs for the current user into ~/.local (no root needed).
set -e
cd "$(dirname "$0")"
install -Dm755 invoice-generator "$HOME/.local/bin/invoice-generator"
# Lets the in-app updater replace this copy (Settings › General › Updates).
install -Dm644 invoice-generator-portable.txt "$HOME/.local/bin/invoice-generator-portable.txt"
install -Dm644 invoice-generator.desktop "$HOME/.local/share/applications/invoice-generator.desktop"
install -Dm644 invoice-generator.png "$HOME/.local/share/icons/hicolor/256x256/apps/invoice-generator.png"
echo "Installed. Start “Invoice Generator” from your applications menu."
