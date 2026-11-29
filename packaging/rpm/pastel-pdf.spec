# Repackages the tree staged by build/deb.sh (no Rust here). Built by build/package-linux.sh:
#   rpmbuild -bb --define "pkgver <version>" --define "pkgroot <staged tree>" pastel-pdf.spec
%global debug_package %{nil}
%global __strip /bin/true
%global _build_id_links none
# The bundled PDFium is private to the app: don't advertise it as a system library.
%global __provides_exclude_from ^/usr/lib/pastel-pdf/.*$

Name:           pastel-pdf
Version:        %{pkgver}
Release:        1
Summary:        Minimal, fast PDF reader with tear-off tabs
License:        GPL-3.0-or-later AND BSD-3-Clause AND Apache-2.0 AND FTL AND IJG AND Zlib AND ICU
URL:            https://zamiul-rashid.github.io/pastel-pdf/
ExclusiveArch:  x86_64
Requires:       hicolor-icon-theme
Requires:       libxkbcommon.so.0()(64bit)
Requires:       (vulkan-loader or libglvnd-egl)
Requires:       (libwayland-client or libX11)
Recommends:     xdg-desktop-portal
Recommends:     mesa-vulkan-drivers

%description
Edge-style PDF viewer built on PDFium: tabs that tear off into windows,
vertical tabs, fuzzy search, highlight/ink annotations, pastel themes.

%install
cp -a %{pkgroot}/usr %{buildroot}/
mkdir -p %{buildroot}%{_licensedir}
mv %{buildroot}%{_docdir}/pastel-pdf %{buildroot}%{_licensedir}/pastel-pdf

%files
/usr/bin/pastel-pdf
/usr/lib/pastel-pdf/
%{_datadir}/applications/pastel-pdf.desktop
%{_datadir}/icons/hicolor/256x256/apps/pastel-pdf.png
%license %{_licensedir}/pastel-pdf/

%changelog
* Sun Nov 29 2026 Zamiul Rashid <noreply@localhost>
- Packaged from the GitHub release; notes: https://github.com/Zamiul-rashid/pastel-pdf/releases
