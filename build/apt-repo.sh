#!/usr/bin/env sh
# Build a signed apt repository (pool/ + dists/stable) from every .deb found under <deb-dir>.
#   build/apt-repo.sh <deb-dir> <out-dir> [gpg-key-id]
# Debs are searched recursively and copied into the pool as <package>_<version>_<arch>.deb
# (read from each package's control file), so identically named release assets from
# different releases can sit in separate subdirectories and all versions stay downgradable.
# Signs with the given key (default: first secret key in $GNUPGHOME). Needs apt-ftparchive
# (apt-utils), dpkg-deb, gpg.
set -eu
[ $# -ge 2 ] || { echo "usage: $0 <deb-dir> <out-dir> [gpg-key-id]" >&2; exit 2; }
DEBS=$1 OUT=$2
KEY=${3:-$(gpg --batch --with-colons --list-secret-keys | awk -F: '/^fpr/{print $10; exit}')}
[ -n "$KEY" ] || { echo "no secret key in GNUPGHOME=${GNUPGHOME:-~/.gnupg}" >&2; exit 1; }

mkdir -p "$OUT"
rm -rf "$OUT/pool" "$OUT/dists"
BIN="$OUT/dists/stable/main/binary-amd64"
mkdir -p "$BIN"

find "$DEBS" -name '*.deb' -type f | while read -r deb; do
  pkg=$(dpkg-deb -f "$deb" Package) ver=$(dpkg-deb -f "$deb" Version) arch=$(dpkg-deb -f "$deb" Architecture)
  dir="$OUT/pool/main/$(echo "$pkg" | cut -c1)/$pkg"
  mkdir -p "$dir"
  cp "$deb" "$dir/${pkg}_${ver}_${arch}.deb"
done
[ -d "$OUT/pool" ] || { echo "no .deb files under $DEBS" >&2; exit 1; }

cd "$OUT"
apt-ftparchive --arch amd64 packages pool > dists/stable/main/binary-amd64/Packages
gzip -9nkf dists/stable/main/binary-amd64/Packages
apt-ftparchive \
  -o APT::FTPArchive::Release::Origin=Pastel \
  -o APT::FTPArchive::Release::Label=Pastel \
  -o APT::FTPArchive::Release::Suite=stable \
  -o APT::FTPArchive::Release::Codename=stable \
  -o APT::FTPArchive::Release::Architectures=amd64 \
  -o APT::FTPArchive::Release::Components=main \
  -o APT::FTPArchive::Release::Description="Pastel PDF reader" \
  release dists/stable > Release.tmp
mv Release.tmp dists/stable/Release

gpg --batch --yes --local-user "$KEY" --armor --detach-sign -o dists/stable/Release.gpg dists/stable/Release
gpg --batch --yes --local-user "$KEY" --clearsign -o dists/stable/InRelease dists/stable/Release
gpg --batch --export "$KEY" > pastel-archive-keyring.gpg
gpg --batch --armor --export "$KEY" > pastel-archive-keyring.asc
echo "apt repo in $OUT ($(find pool -name '*.deb' | wc -l) debs, signed by $KEY)"
