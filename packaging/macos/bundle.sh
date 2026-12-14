#!/usr/bin/env bash
set -euo pipefail

BIN_PATH="${1:?path to ag-crawl-rune binary required}"
VERSION="${2:-0.1.0}"
APP_DIR="dist/AnchorGenius Crawl.app"

rm -rf dist
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"
cp "$BIN_PATH" "$APP_DIR/Contents/MacOS/ag-crawl-rune"
chmod +x "$APP_DIR/Contents/MacOS/ag-crawl-rune"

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
