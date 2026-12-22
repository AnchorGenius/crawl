#!/usr/bin/env bash
set -euo pipefail

BIN_PATH="${1:?path to ag-crawl-rune binary required}"
VERSION="${2:-0.4.0}"
STAGE="dist/AnchorGenius-Crawl-${VERSION}-x86_64-linux"

rm -rf dist
mkdir -p "$STAGE/bin" \
         "$STAGE/share/applications" \
         "$STAGE/share/icons/hicolor/scalable/apps" \
         "$STAGE/share/icons/hicolor/512x512/apps"
cp "$BIN_PATH" "$STAGE/bin/ag-crawl-rune"
chmod +x "$STAGE/bin/ag-crawl-rune"
cp packaging/linux/anchorgenius-crawl.desktop "$STAGE/share/applications/"
cp clients/rune/assets/app-icon.svg "$STAGE/share/icons/hicolor/scalable/apps/anchorgenius-crawl.svg"
cp clients/rune/assets/app-icon-512.png "$STAGE/share/icons/hicolor/512x512/apps/anchorgenius-crawl.png"
cp LICENSE README.md "$STAGE/"

tar -C dist -czf "AnchorGenius-Crawl-${VERSION}-x86_64-unknown-linux-gnu.tar.gz" "$(basename "$STAGE")"
