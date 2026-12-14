#!/usr/bin/env bash
set -euo pipefail

BIN_PATH="${1:-target/release/void_hifi}"
OUT_DIR="${2:-release_bundle/VOID.app}"
APP_VERSION="${3:-$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n 1)}"
APP_VERSION="${APP_VERSION:-1.4.0}"

rm -rf "$OUT_DIR"
mkdir -p "$OUT_DIR/Contents/MacOS" "$OUT_DIR/Contents/Resources"
cp "$BIN_PATH" "$OUT_DIR/Contents/MacOS/void_hifi"
chmod +x "$OUT_DIR/Contents/MacOS/void_hifi"

ICON_PLIST=""
if [ -f "assets/void_logo_512.png" ] && command -v sips >/dev/null 2>&1 && command -v iconutil >/dev/null 2>&1; then
  ICONSET_DIR="$(mktemp -d)/AppIcon.iconset"
  mkdir -p "$ICONSET_DIR"
  sips -z 16 16     assets/void_logo_512.png --out "$ICONSET_DIR/icon_16x16.png" >/dev/null
  sips -z 32 32     assets/void_logo_512.png --out "$ICONSET_DIR/icon_16x16@2x.png" >/dev/null
  sips -z 32 32     assets/void_logo_512.png --out "$ICONSET_DIR/icon_32x32.png" >/dev/null
  sips -z 64 64     assets/void_logo_512.png --out "$ICONSET_DIR/icon_32x32@2x.png" >/dev/null
  sips -z 128 128   assets/void_logo_512.png --out "$ICONSET_DIR/icon_128x128.png" >/dev/null
  sips -z 256 256   assets/void_logo_512.png --out "$ICONSET_DIR/icon_128x128@2x.png" >/dev/null
  sips -z 256 256   assets/void_logo_512.png --out "$ICONSET_DIR/icon_256x256.png" >/dev/null
  sips -z 512 512   assets/void_logo_512.png --out "$ICONSET_DIR/icon_256x256@2x.png" >/dev/null
  sips -z 512 512   assets/void_logo_512.png --out "$ICONSET_DIR/icon_512x512.png" >/dev/null
  sips -z 1024 1024 assets/void_logo_512.png --out "$ICONSET_DIR/icon_512x512@2x.png" >/dev/null
  iconutil -c icns "$ICONSET_DIR" -o "$OUT_DIR/Contents/Resources/AppIcon.icns"
  rm -rf "$(dirname "$ICONSET_DIR")"
  ICON_PLIST=$'  <key>CFBundleIconFile</key>\n  <string>AppIcon</string>'
fi

cat > "$OUT_DIR/Contents/Info.plist" << EOF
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
  <string>${APP_VERSION}</string>
  <key>CFBundleShortVersionString</key>
  <string>${APP_VERSION}</string>
  <key>CFBundleExecutable</key>
  <string>void_hifi</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>LSMinimumSystemVersion</key>
  <string>11.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
${ICON_PLIST}
</dict>
</plist>
EOF

if command -v codesign >/dev/null 2>&1; then
  codesign --force --deep --sign - "$OUT_DIR"
  codesign --verify --deep --strict --verbose=2 "$OUT_DIR"
fi

echo "Bundled $OUT_DIR (version ${APP_VERSION})"
