#!/usr/bin/env bash
# Signs a release's checksums.txt for the in-app updater and checks the signature against the
# public key built into the app (packaging/update-public-key.hex).
#
#   scripts/sign-checksums.sh dist/release/checksums.txt
#
# The private Ed25519 key comes from $INVOICE_GENERATOR_UPDATE_SIGNING_KEY (its PEM text, as in CI)
# or, locally, from ~/.config/invoice-generator/update-signing-key.pem. It never enters the repository.
# Writes checksums.txt.sig: the raw 64-byte signature over the file's exact bytes, only once it
# verifies. Needs OpenSSL 3.
set +x
set -euo pipefail
cd "$(dirname "$0")/.."
checksums="${1:?usage: sign-checksums.sh CHECKSUMS}"
public_hex="packaging/update-public-key.hex"
rm -f "$checksums.sig"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
if [ -n "${INVOICE_GENERATOR_UPDATE_SIGNING_KEY:-}" ]; then
  (umask 077 && printf '%s\n' "$INVOICE_GENERATOR_UPDATE_SIGNING_KEY" > "$work/key.pem")
  unset INVOICE_GENERATOR_UPDATE_SIGNING_KEY
else
  key="$HOME/.config/invoice-generator/update-signing-key.pem"
  [ -f "$key" ] || { echo "No signing key: set INVOICE_GENERATOR_UPDATE_SIGNING_KEY or create $key" >&2; exit 1; }
  (umask 077 && cp "$key" "$work/key.pem")
fi
OPENSSL=$(command -v /opt/homebrew/opt/openssl@3/bin/openssl || command -v openssl)
"$OPENSSL" pkeyutl -sign -inkey "$work/key.pem" -rawin -in "$checksums" -out "$work/signature"

hex="$(tr -d '[:space:]' < "$public_hex")"
[[ "$hex" =~ ^[0-9a-fA-F]{64}$ ]] || { echo "$public_hex must hold exactly 64 hex digits" >&2; exit 1; }
printf '%b' "$(printf '%s' "302a300506032b6570032100${hex}" | sed 's/../\\x&/g')" > "$work/public.der"
"$OPENSSL" pkeyutl -verify -pubin -keyform DER -inkey "$work/public.der" -rawin -in "$checksums" -sigfile "$work/signature" >/dev/null
[ "$(wc -c < "$work/signature" | tr -d ' ')" -eq 64 ]
mv "$work/signature" "$checksums.sig"
echo "Signed $checksums"
