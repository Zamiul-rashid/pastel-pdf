#!/usr/bin/env sh
# User-local install: ~/.local/bin/pastel, PDFium in ~/.local/lib/pastel, a .desktop entry,
# and (optional) Pastel as the default PDF app.  Usage: packaging/install-linux.sh [--default]
set -eu
cd "$(dirname "$0")/.."
[ -f target/release/pastel ] || cargo build --release
[ -f pdfium/lib/libpdfium.so ] || ./build/fetch-pdfium.sh
install -Dm755 target/release/pastel "$HOME/.local/bin/pastel"
install -Dm644 pdfium/lib/libpdfium.so "$HOME/.local/lib/pastel/libpdfium.so"
install -Dm644 packaging/pastel.desktop "$HOME/.local/share/applications/pastel.desktop"
install -Dm644 assets/icon-256.png "$HOME/.local/share/icons/hicolor/256x256/apps/pastel-pdf.png"
update-desktop-database "$HOME/.local/share/applications" 2>/dev/null || true
if [ "${1:-}" = "--default" ]; then
  xdg-mime default pastel.desktop application/pdf
  echo "Pastel is now the default PDF app."
fi
echo "Installed: $HOME/.local/bin/pastel"
