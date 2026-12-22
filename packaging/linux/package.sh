#!/usr/bin/env bash
set -euo pipefail

BIN_PATH="${1:?path to ag-crawl-rune binary required}"
VERSION="${2:-0.4.1}"
CLI_BIN="${3:-}"
OUT_DIR="${4:-.}"

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "$SCRIPT_DIR/../.." && pwd)"
mkdir -p "$OUT_DIR"
OUT_DIR="$(cd -- "$OUT_DIR" && pwd)"

WORK_DIR="$(mktemp -d)"
trap 'rm -rf "$WORK_DIR"' EXIT

# 1. Portable tar.gz bundle
TAR_NAME="AnchorGenius-Crawl-${VERSION}-x86_64-linux"
TAR_STAGE="${WORK_DIR}/${TAR_NAME}"
mkdir -p "$TAR_STAGE/bin" \
         "$TAR_STAGE/share/applications" \
         "$TAR_STAGE/share/icons/hicolor/scalable/apps" \
         "$TAR_STAGE/share/icons/hicolor/512x512/apps"
install -m 755 "$BIN_PATH" "$TAR_STAGE/bin/ag-crawl-rune"
if [[ -n "$CLI_BIN" && -f "$CLI_BIN" ]]; then
  install -m 755 "$CLI_BIN" "$TAR_STAGE/bin/ag-crawl"
fi
install -m 644 "$REPO_ROOT/packaging/linux/anchorgenius-crawl.desktop" "$TAR_STAGE/share/applications/anchorgenius-crawl.desktop"
install -m 644 "$REPO_ROOT/clients/rune/assets/app-icon.svg" "$TAR_STAGE/share/icons/hicolor/scalable/apps/anchorgenius-crawl.svg"
install -m 644 "$REPO_ROOT/clients/rune/assets/app-icon-512.png" "$TAR_STAGE/share/icons/hicolor/512x512/apps/anchorgenius-crawl.png"
install -m 644 "$REPO_ROOT/LICENSE" "$TAR_STAGE/LICENSE"
install -m 644 "$REPO_ROOT/README.md" "$TAR_STAGE/README.md"

TAR_OUT="${OUT_DIR}/AnchorGenius-Crawl-${VERSION}-x86_64-unknown-linux-gnu.tar.gz"
tar -C "$WORK_DIR" -czf "$TAR_OUT" "$TAR_NAME"
echo "Built: $TAR_OUT"

# 2. Debian / Ubuntu .deb package (when dpkg-deb is available)
if command -v dpkg-deb >/dev/null 2>&1; then
  DEB_STAGE="${WORK_DIR}/deb-root"
  mkdir -p "$DEB_STAGE/DEBIAN" \
           "$DEB_STAGE/usr/bin" \
           "$DEB_STAGE/usr/share/applications" \
           "$DEB_STAGE/usr/share/icons/hicolor/scalable/apps" \
           "$DEB_STAGE/usr/share/icons/hicolor/512x512/apps" \
           "$DEB_STAGE/usr/share/doc/anchorgenius-crawl"

  install -m 755 "$BIN_PATH" "$DEB_STAGE/usr/bin/ag-crawl-rune"
  if [[ -n "$CLI_BIN" && -f "$CLI_BIN" ]]; then
    install -m 755 "$CLI_BIN" "$DEB_STAGE/usr/bin/ag-crawl"
  fi
  install -m 644 "$REPO_ROOT/packaging/linux/anchorgenius-crawl.desktop" "$DEB_STAGE/usr/share/applications/anchorgenius-crawl.desktop"
  install -m 644 "$REPO_ROOT/clients/rune/assets/app-icon.svg" "$DEB_STAGE/usr/share/icons/hicolor/scalable/apps/anchorgenius-crawl.svg"
  install -m 644 "$REPO_ROOT/clients/rune/assets/app-icon-512.png" "$DEB_STAGE/usr/share/icons/hicolor/512x512/apps/anchorgenius-crawl.png"
  install -m 644 "$REPO_ROOT/LICENSE" "$DEB_STAGE/usr/share/doc/anchorgenius-crawl/copyright"

  INSTALLED_KB="$(du -sk "$DEB_STAGE/usr" | awk '{print $1}')"
  cat > "$DEB_STAGE/DEBIAN/control" <<EOF
Package: anchorgenius-crawl
Version: ${VERSION}
Section: utils
Priority: optional
Architecture: amd64
Installed-Size: ${INSTALLED_KB}
Maintainer: AnchorGenius <https://anchorgenius.com>
Homepage: https://anchorgenius.com/docs/crawl
Depends: libc6
Recommends: libvulkan1, libwayland-client0, libxkbcommon0, libx11-6, libfontconfig1
Description: Local-first native SEO crawler and Sounding Desk
 AnchorGenius Crawl is an open-source, local-first SEO crawler with a
 native GPU desktop application (ag-crawl-rune) and headless CLI (ag-crawl).
EOF

  cat > "$DEB_STAGE/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database /usr/share/applications >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true
fi
EOF
  cp "$DEB_STAGE/DEBIAN/postinst" "$DEB_STAGE/DEBIAN/postrm"
  chmod 755 "$DEB_STAGE/DEBIAN" "$DEB_STAGE/DEBIAN/postinst" "$DEB_STAGE/DEBIAN/postrm"
  chmod 644 "$DEB_STAGE/DEBIAN/control"

  DEB_OUT="${OUT_DIR}/AnchorGenius-Crawl-${VERSION}-x86_64.deb"
  dpkg-deb --root-owner-group --build "$DEB_STAGE" "$DEB_OUT" >/dev/null
  echo "Built: $DEB_OUT"
fi

# 3. Fedora / RHEL / openSUSE .rpm package (when rpmbuild is available)
if command -v rpmbuild >/dev/null 2>&1; then
  RPM_TOP="${WORK_DIR}/rpmbuild"
  RPM_SRC="${WORK_DIR}/rpm-stage"
  mkdir -p "$RPM_TOP"/{BUILD,BUILDROOT,RPMS,SOURCES,SPECS,SRPMS} \
           "$RPM_SRC/usr/bin" \
           "$RPM_SRC/usr/share/applications" \
           "$RPM_SRC/usr/share/icons/hicolor/scalable/apps" \
           "$RPM_SRC/usr/share/icons/hicolor/512x512/apps" \
           "$RPM_SRC/usr/share/doc/anchorgenius-crawl"

  install -m 755 "$BIN_PATH" "$RPM_SRC/usr/bin/ag-crawl-rune"
  CLI_RPM_FILE_ENTRY=""
  if [[ -n "$CLI_BIN" && -f "$CLI_BIN" ]]; then
    install -m 755 "$CLI_BIN" "$RPM_SRC/usr/bin/ag-crawl"
    CLI_RPM_FILE_ENTRY="/usr/bin/ag-crawl"
  fi
  install -m 644 "$REPO_ROOT/packaging/linux/anchorgenius-crawl.desktop" "$RPM_SRC/usr/share/applications/anchorgenius-crawl.desktop"
  install -m 644 "$REPO_ROOT/clients/rune/assets/app-icon.svg" "$RPM_SRC/usr/share/icons/hicolor/scalable/apps/anchorgenius-crawl.svg"
  install -m 644 "$REPO_ROOT/clients/rune/assets/app-icon-512.png" "$RPM_SRC/usr/share/icons/hicolor/512x512/apps/anchorgenius-crawl.png"
  install -m 644 "$REPO_ROOT/LICENSE" "$RPM_SRC/usr/share/doc/anchorgenius-crawl/LICENSE"

  # RPM versions cannot contain '-' (map prerelease hyphen to '~' per RPM spec).
  RPM_VERSION="${VERSION//-/\~}"
  SPEC_FILE="${RPM_TOP}/SPECS/anchorgenius-crawl.spec"
  cat > "$SPEC_FILE" <<EOF
%global debug_package %{nil}
%define _build_id_links none

Name:           anchorgenius-crawl
Version:        ${RPM_VERSION}
Release:        1
Summary:        Local-first native SEO crawler and Sounding Desk
License:        MIT
URL:            https://anchorgenius.com/docs/crawl
AutoReqProv:    no
Requires:       libc.so.6()(64bit)

%description
AnchorGenius Crawl is an open-source, local-first SEO crawler with a native GPU
desktop application (ag-crawl-rune) and headless CLI (ag-crawl).

%install
rm -rf %{buildroot}
mkdir -p %{buildroot}
cp -a "${RPM_SRC}/." %{buildroot}/

%files
%defattr(-,root,root,-)
/usr/bin/ag-crawl-rune
${CLI_RPM_FILE_ENTRY}
/usr/share/applications/anchorgenius-crawl.desktop
/usr/share/icons/hicolor/scalable/apps/anchorgenius-crawl.svg
/usr/share/icons/hicolor/512x512/apps/anchorgenius-crawl.png
%dir /usr/share/doc/anchorgenius-crawl
/usr/share/doc/anchorgenius-crawl/LICENSE

%post
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database /usr/share/applications >/dev/null 2>&1 || :
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || :
fi

%postun
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database /usr/share/applications >/dev/null 2>&1 || :
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || :
fi
EOF

  rpmbuild -bb --target x86_64 --define "_topdir ${RPM_TOP}" "$SPEC_FILE" >/dev/null
  BUILT_RPM="$(find "${RPM_TOP}/RPMS" -name '*.rpm' -type f | head -n 1)"
  if [[ -z "$BUILT_RPM" ]]; then
    echo "Error: rpmbuild produced no .rpm output" >&2
    exit 1
  fi
  RPM_OUT="${OUT_DIR}/AnchorGenius-Crawl-${VERSION}-x86_64.rpm"
  cp "$BUILT_RPM" "$RPM_OUT"
  echo "Built: $RPM_OUT"
fi

# 4. Universal Linux .AppImage (when APPIMAGETOOL or appimagetool is available)
APPIMAGETOOL_BIN="${APPIMAGETOOL:-$(command -v appimagetool 2>/dev/null || true)}"
if [[ -n "$APPIMAGETOOL_BIN" && -x "$APPIMAGETOOL_BIN" ]]; then
  APPDIR="${WORK_DIR}/AnchorGenius-Crawl.AppDir"
  mkdir -p "$APPDIR/usr/bin" \
           "$APPDIR/usr/share/applications" \
           "$APPDIR/usr/share/icons/hicolor/scalable/apps" \
           "$APPDIR/usr/share/icons/hicolor/512x512/apps"

  install -m 755 "$BIN_PATH" "$APPDIR/usr/bin/ag-crawl-rune"
  if [[ -n "$CLI_BIN" && -f "$CLI_BIN" ]]; then
    install -m 755 "$CLI_BIN" "$APPDIR/usr/bin/ag-crawl"
  fi
  install -m 644 "$REPO_ROOT/packaging/linux/anchorgenius-crawl.desktop" "$APPDIR/anchorgenius-crawl.desktop"
  install -m 644 "$REPO_ROOT/packaging/linux/anchorgenius-crawl.desktop" "$APPDIR/usr/share/applications/anchorgenius-crawl.desktop"
  install -m 644 "$REPO_ROOT/clients/rune/assets/app-icon-512.png" "$APPDIR/anchorgenius-crawl.png"
  install -m 644 "$REPO_ROOT/clients/rune/assets/app-icon-512.png" "$APPDIR/usr/share/icons/hicolor/512x512/apps/anchorgenius-crawl.png"
  install -m 644 "$REPO_ROOT/clients/rune/assets/app-icon.svg" "$APPDIR/usr/share/icons/hicolor/scalable/apps/anchorgenius-crawl.svg"
  ln -sf anchorgenius-crawl.png "$APPDIR/.DirIcon"

  cat > "$APPDIR/AppRun" <<'EOF'
#!/bin/sh
set -eu
HERE="$(dirname "$(readlink -f "$0")")"
export PATH="${HERE}/usr/bin:${PATH}"
exec "${HERE}/usr/bin/ag-crawl-rune" "$@"
EOF
  chmod 755 "$APPDIR/AppRun"

  APPIMAGE_OUT="${OUT_DIR}/AnchorGenius-Crawl-${VERSION}-x86_64.AppImage"
  ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "$APPIMAGETOOL_BIN" --no-appstream "$APPDIR" "$APPIMAGE_OUT"
  chmod 755 "$APPIMAGE_OUT"
  echo "Built: $APPIMAGE_OUT"
fi
