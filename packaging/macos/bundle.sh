#!/usr/bin/env bash
set -euo pipefail

BIN_PATH="${1:?path to ag-crawl-rune binary required}"
VERSION="${2:-0.2.0}"
APP_DIR="dist/AnchorGenius Crawl.app"
ICON_SRC="clients/rune/assets/app-icon-1024.png"

rm -rf dist
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"
cp "$BIN_PATH" "$APP_DIR/Contents/MacOS/ag-crawl-rune"
chmod +x "$APP_DIR/Contents/MacOS/ag-crawl-rune"

ICON_PLIST_ENTRY=""
if [[ -f "$ICON_SRC" ]] && command -v sips >/dev/null 2>&1 && command -v iconutil >/dev/null 2>&1; then
  ICONSET_DIR="dist/AppIcon.iconset"
  mkdir -p "$ICONSET_DIR"
  for sz in 16 32 128 256 512; do
    sips -z "$sz" "$sz" "$ICON_SRC" --out "$ICONSET_DIR/icon_${sz}x${sz}.png" >/dev/null
    sz2=$((sz * 2))
    sips -z "$sz2" "$sz2" "$ICON_SRC" --out "$ICONSET_DIR/icon_${sz}x${sz}@2x.png" >/dev/null
  done
  iconutil -c icns "$ICONSET_DIR" -o "$APP_DIR/Contents/Resources/AppIcon.icns"
  rm -rf "$ICONSET_DIR"
  ICON_PLIST_ENTRY=$'  <key>CFBundleIconFile</key>\n  <string>AppIcon</string>'
fi

cat > "$APP_DIR/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>AnchorGenius Crawl</string>
  <key>CFBundleDisplayName</key>
  <string>AnchorGenius Crawl</string>
  <key>CFBundleIdentifier</key>
  <string>com.anchorgenius.crawl</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleExecutable</key>
  <string>ag-crawl-rune</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
${ICON_PLIST_ENTRY}
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
EOF

hdiutil create \
  -volname "AnchorGenius Crawl" \
  -srcfolder "$APP_DIR" \
  -ov -format UDZO \
  "AnchorGenius-Crawl-${VERSION}-aarch64-apple-darwin.dmg"
