#!/bin/sh
# Developer install: build, copy to ~/.local/bin, optionally sign, restart the LaunchAgent.
# macOS ties privacy grants (Full Disk Access, Automation) to the code signature. Ad-hoc
# signatures change on every build, so set CODESIGN_ID to a stable local code-signing
# certificate (Keychain Access > Certificate Assistant > Create a Certificate > Code Signing)
# to keep those grants across rebuilds.
set -e
cd "$(dirname "$0")/.."
cargo build --release
mkdir -p ~/.local/bin
cp target/release/squirreel ~/.local/bin/squirreel
if [ -n "$CODESIGN_ID" ]; then
  codesign --force -s "$CODESIGN_ID" -i "${CODESIGN_IDENT:-local.squirreel}" ~/.local/bin/squirreel
fi
launchctl kickstart -k "gui/$(id -u)/local.squirreel" 2>/dev/null || echo "service not installed; run: squirreel install-service"
