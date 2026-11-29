#!/usr/bin/env sh
# Builds the Linux release packages into dist/:
#   pastel-pdf_amd64.deb  (build/deb.sh)
#   pastel-pdf.x86_64.rpm, pastel-pdf-x86_64.pkg.tar.zst  (the same staged tree, repackaged in
#   fedora:latest / archlinux:latest containers; needs Docker, no Rust inside them)
# With --test, also install, smoke-test (--version, ldd) and remove each package in clean
# ubuntu:22.04, ubuntu:24.04, fedora:latest and archlinux:latest containers.
set -eu
cd "$(dirname "$0")/.."
VER=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
ROOT=target/deb/pastel-pdf_${VER}_amd64
OWN="$(id -u):$(id -g)" # containers run as root; hand the results back to us
./build/deb.sh
mkdir -p dist
cp "$ROOT.deb" dist/pastel-pdf_amd64.deb

docker run --rm -v "$PWD:/src" -w /src fedora:latest sh -euc "
  dnf -y -q install rpm-build >/dev/null 2>&1
  rpmbuild -bb --quiet --define '_topdir /tmp/rpm' --define 'pkgver $VER' --define 'pkgroot /src/$ROOT' \
    packaging/rpm/pastel-pdf.spec
  cp /tmp/rpm/RPMS/x86_64/pastel-pdf-$VER-1.x86_64.rpm dist/pastel-pdf.x86_64.rpm
  chown $OWN dist/pastel-pdf.x86_64.rpm"

docker run --rm -v "$PWD:/src:ro" -v "$PWD/dist:/out" -w /src archlinux:latest sh -euc "
  pacman -Syu --noconfirm --needed fakeroot >/dev/null
  useradd -m b && install -d -o b /tmp/b
  sed 's/^pkgver=.*/pkgver=$VER/' packaging/arch/PKGBUILD > /tmp/b/PKGBUILD
  cd /tmp/b && su b -c 'PASTEL_ROOT=/src/$ROOT makepkg --nodeps'
  cp pastel-pdf-$VER-1-x86_64.pkg.tar.zst /out/pastel-pdf-x86_64.pkg.tar.zst
  chown $OWN /out/pastel-pdf-x86_64.pkg.tar.zst"
ls -l dist/pastel-pdf*

[ "${1:-}" = "--test" ] || exit 0
CHECK='pastel-pdf --version | grep "PDFium: ok"
  if ldd /usr/bin/pastel-pdf /usr/lib/pastel-pdf/libpdfium.so | grep "not found"; then exit 1; fi
  test -f /usr/share/icons/hicolor/256x256/apps/pastel-pdf.png'
GONE='test ! -e /usr/bin/pastel-pdf; test ! -e /usr/lib/pastel-pdf; echo removed cleanly'
for img in ubuntu:22.04 ubuntu:24.04; do
  echo "== $img"
  docker run --rm -v "$PWD/dist:/dist:ro" "$img" sh -euc "
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -qq && apt-get install -y -qq /dist/pastel-pdf_amd64.deb >/dev/null
    $CHECK
    apt-get purge -y -qq pastel-pdf >/dev/null; $GONE"
done
echo "== fedora:latest"
docker run --rm -v "$PWD/dist:/dist:ro" fedora:latest sh -euc "
  dnf -y -q install /dist/pastel-pdf.x86_64.rpm >/dev/null 2>&1
  $CHECK
  dnf -y -q remove pastel-pdf >/dev/null 2>&1; $GONE"
echo "== archlinux:latest"
docker run --rm -v "$PWD/dist:/dist:ro" archlinux:latest sh -euc "
  pacman -Sy --noconfirm >/dev/null && pacman -U --noconfirm /dist/pastel-pdf-x86_64.pkg.tar.zst >/dev/null
  $CHECK
  pacman -R --noconfirm pastel-pdf >/dev/null; $GONE"
echo "all package tests passed"
