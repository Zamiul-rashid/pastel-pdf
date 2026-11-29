#!/usr/bin/env sh
# Build pastel-pdf_<version>_amd64.deb plus a flat apt repo in target/apt.
# (build/package-linux.sh reuses the tree staged here for the .rpm and Arch packages.)
# (Package and command are "pastel-pdf": Ubuntu already ships an unrelated "pastel" color tool.)
# With a host argument, also sync the repo to <host>:/opt/pastel-apt. One-time setup there:
#   sudo mkdir -p /opt/pastel-apt && sudo chown $USER /opt/pastel-apt
#   echo "deb [trusted=yes] file:/opt/pastel-apt ./" | sudo tee /etc/apt/sources.list.d/pastel.list
#   sudo apt update && sudo apt install pastel-pdf     # later builds: sudo apt update && sudo apt upgrade
set -eu
umask 022
export PATH="$HOME/.cargo/bin:$PATH"
cd "$(dirname "$0")/.."
VER=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[ -f pdfium/lib/libpdfium.so ] || ./build/fetch-pdfium.sh
cargo build --release

PKG=target/deb/pastel-pdf_${VER}_amd64
rm -rf "$PKG" && mkdir -p "$PKG/DEBIAN"
install -Dm755 target/release/pastel "$PKG/usr/bin/pastel-pdf"
install -Dm644 pdfium/lib/libpdfium.so "$PKG/usr/lib/pastel-pdf/libpdfium.so"
sed 's/^Exec=pastel /Exec=pastel-pdf /' packaging/pastel.desktop > "$PKG.desktop"
install -Dm644 "$PKG.desktop" "$PKG/usr/share/applications/pastel-pdf.desktop"
install -Dm644 assets/icon-256.png "$PKG/usr/share/icons/hicolor/256x256/apps/pastel-pdf.png"
install -Dm644 LICENSE "$PKG/usr/share/doc/pastel-pdf/LICENSE"
install -Dm644 pdfium/LICENSE "$PKG/usr/share/doc/pastel-pdf/PDFium-LICENSE"
cp -r pdfium/licenses "$PKG/usr/share/doc/pastel-pdf/PDFium-licenses"
SIZE=$(du -sk "$PKG/usr" | cut -f1)
cat > "$PKG/DEBIAN/control" <<CTRL
Package: pastel-pdf
Version: $VER
Architecture: amd64
Maintainer: Pastel <noreply@localhost>
Homepage: https://zamiul-rashid.github.io/pastel-pdf/
Installed-Size: $SIZE
Depends: libc6 (>= 2.35), libgcc-s1, libxkbcommon0, libvulkan1 | libegl1, libwayland-client0 | libx11-6
Recommends: xdg-desktop-portal, mesa-vulkan-drivers
Section: graphics
Priority: optional
Description: Minimal, fast PDF reader with tear-off tabs
 Edge-style PDF viewer built on PDFium: tabs that tear off into windows,
 vertical tabs, fuzzy search, highlight/ink annotations, pastel themes.
CTRL
dpkg-deb --root-owner-group --build "$PKG" >/dev/null

mkdir -p target/apt && rm -f target/apt/*.deb
cp "$PKG.deb" target/apt/
(cd target/apt && dpkg-scanpackages --multiversion . /dev/null 2>/dev/null > Packages && gzip -9kf Packages)
echo "built $PKG.deb"

if [ $# -ge 1 ]; then
  rsync -a --delete target/apt/ "$1:/opt/pastel-apt/"
  echo "synced to $1:/opt/pastel-apt"
fi
