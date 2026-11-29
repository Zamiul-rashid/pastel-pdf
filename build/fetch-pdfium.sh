#!/usr/bin/env sh
# Downloads the prebuilt PDFium into ./pdfium/ and verifies its checksum.
# Bindings are pdfium-render's `pdfium_8125`; newer PDFium builds keep that ABI (checked by `cargo test`).
# To bump: change VER and the hashes (`gh api repos/bblanchon/pdfium-binaries/releases/tags/chromium/<VER>`
# lists each asset's sha256 digest), then run the tests.
set -eu
VER=8179
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64)  PKG=pdfium-linux-x64   SHA=b4766a6bf2856efbcc6c3cc7d6ae9022bdc6bb36ddc1acdd92d1f1873f773f4b ;;
  Linux-aarch64) PKG=pdfium-linux-arm64 SHA=18bb6d568257b28d14f6c3b8bfb48caf73d4615b319ca4d43b424c2a03431d9f ;;
  Darwin-arm64)  PKG=pdfium-mac-arm64   SHA=44b7c6f55dd33454d0909728bd0adf6c86a8e141b36f07a6b6f50e228e1dfb46 ;;
  Darwin-x86_64) PKG=pdfium-mac-x64     SHA=b29bbfe37efcad5b443fa3556c0485ec96fc1992d5b19d84df49d48fbed1d0d2 ;;
  *) echo "unsupported host: $(uname -s)-$(uname -m)" >&2; exit 1 ;;
esac
cd "$(dirname "$0")/.."
rm -rf pdfium && mkdir pdfium
curl -fsSL -o pdfium.tgz "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F$VER/$PKG.tgz"
if command -v sha256sum >/dev/null; then echo "$SHA  pdfium.tgz" | sha256sum -c -; else echo "$SHA  pdfium.tgz" | shasum -a 256 -c -; fi
tar -xzf pdfium.tgz -C pdfium && rm pdfium.tgz
echo "PDFium $VER -> $(pwd)/pdfium/lib"
