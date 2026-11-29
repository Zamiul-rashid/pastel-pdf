#!/usr/bin/env sh
# Builds dist/Pastel-macOS-<arm64|x64>.dmg (for the host architecture) containing an ad-hoc signed
# Pastel.app: Contents/MacOS/pastel, Frameworks/libpdfium.dylib, Resources/icon.icns.
# Needs macOS (codesign, hdiutil). Not notarized: on first launch macOS blocks it; allow it in
# System Settings > Privacy & Security > "Open Anyway" (or: xattr -dr com.apple.quarantine /Applications/Pastel.app).
set -eu
export PATH="$HOME/.cargo/bin:$PATH" MACOSX_DEPLOYMENT_TARGET=11.0
cd "$(dirname "$0")/.."
VER=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
case "$(uname -m)" in arm64) ARCH=arm64 ;; x86_64) ARCH=x64 ;; *) echo "unsupported arch" >&2; exit 1 ;; esac
[ -f pdfium/lib/libpdfium.dylib ] || ./build/fetch-pdfium.sh
cargo build --release

APP=target/macos/Pastel.app
rm -rf target/macos && mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Frameworks" "$APP/Contents/Resources"
cp target/release/pastel "$APP/Contents/MacOS/pastel"
cp pdfium/lib/libpdfium.dylib "$APP/Contents/Frameworks/"
cp assets/icon.icns "$APP/Contents/Resources/icon.icns"
cp LICENSE "$APP/Contents/Resources/LICENSE"
cp pdfium/LICENSE "$APP/Contents/Resources/PDFium-LICENSE"
cp -R pdfium/licenses "$APP/Contents/Resources/PDFium-licenses"
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Pastel</string>
  <key>CFBundleDisplayName</key><string>Pastel</string>
  <key>CFBundleIdentifier</key><string>io.github.zamiulrashid.pastel</string>
  <key>CFBundleExecutable</key><string>pastel</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleVersion</key><string>$VER</string>
  <key>CFBundleShortVersionString</key><string>$VER</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSHumanReadableCopyright</key><string>Copyright (c) 2026 Zamiul Rashid. GPL-3.0-or-later.</string>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key><string>PDF Document</string>
      <key>CFBundleTypeRole</key><string>Viewer</string>
      <key>LSHandlerRank</key><string>Alternate</string>
      <key>LSItemContentTypes</key><array><string>com.adobe.pdf</string></array>
    </dict>
  </array>
</dict>
</plist>
PLIST
plutil -lint "$APP/Contents/Info.plist"
codesign --force -s - "$APP/Contents/Frameworks/libpdfium.dylib"
codesign --force --deep -s - "$APP"
codesign --verify --deep --strict "$APP"

# Smoke test the bundle itself (hide the dev copy of PDFium so the bundled one must load).
mv pdfium pdfium.dev
OUT=$("$APP/Contents/MacOS/pastel" --version) || true
mv pdfium.dev pdfium
echo "$OUT"
case "$OUT" in *"PDFium: ok"*) ;; *) echo "bundled PDFium failed to load" >&2; exit 1 ;; esac

STAGE=target/macos/dmg
mkdir -p "$STAGE" dist && cp -R "$APP" "$STAGE/" && ln -s /Applications "$STAGE/Applications"
DMG="dist/Pastel-macOS-$ARCH.dmg"
rm -f "$DMG"
for _ in 1 2 3; do # hdiutil sometimes fails with "Resource busy" on CI runners
  hdiutil create -volname Pastel -srcfolder "$STAGE" -fs HFS+ -format UDZO -ov "$DMG" && break
  sleep 5
done
[ -f "$DMG" ]
echo "built $DMG"
