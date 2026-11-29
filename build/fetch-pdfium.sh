#!/usr/bin/env sh
# Downloads the prebuilt PDFium matching pdfium-render's `pdfium_8125` feature into ./pdfium/
set -eu
VER=8125
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64)  PKG=pdfium-linux-x64 ;;
  Linux-aarch64) PKG=pdfium-linux-arm64 ;;
  Darwin-arm64)  PKG=pdfium-mac-arm64 ;;
  Darwin-x86_64) PKG=pdfium-mac-x64 ;;
  *) echo "unsupported host: $(uname -s)-$(uname -m)" >&2; exit 1 ;;
esac
cd "$(dirname "$0")/.."
rm -rf pdfium && mkdir pdfium
curl -fsSL "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F$VER/$PKG.tgz" | tar -xz -C pdfium
echo "PDFium $VER -> $(pwd)/pdfium/lib"
