#!/usr/bin/env bash
set -euo pipefail

BIN_PATH="${1:-target/release/void_hifi}"
OUT_DIR="${2:-release_bundle/VOID.app}"

rm -rf "$OUT_DIR"
mkdir -p "$OUT_DIR/Contents/MacOS" "$OUT_DIR/Contents/Resources"
cp "$BIN_PATH" "$OUT_DIR/Contents/MacOS/void_hifi"
chmod +x "$OUT_DIR/Contents/MacOS/void_hifi"

cat > "$OUT_DIR/Contents/Info.plist" << 'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>VOID</string>
  <key>CFBundleDisplayName</key>
  <string>VOID</string>
  <key>CFBundleIdentifier</key>
  <string>com.noirphoria.void-hifi</string>
  <key>CFBundleVersion</key>
  <string>1.2.0</string>
  <key>CFBundleShortVersionString</key>
  <string>1.2.0</string>
  <key>CFBundleExecutable</key>
  <string>void_hifi</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
EOF

echo "Bundled $OUT_DIR"
