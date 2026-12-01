#!/usr/bin/env bash
# Build a Debian package from a release binary.
# Usage: packaging/linux/build-deb.sh <binary> <amd64|arm64> <version> <outdir>
set -euo pipefail
BIN=$1; DEBARCH=$2; VERSION=$3; OUT=$4
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
WORK=$(mktemp -d)
PKG="$WORK/dezkvm-desktop_${VERSION}_${DEBARCH}"
mkdir -p "$PKG/DEBIAN" "$PKG/usr/bin" "$PKG/usr/share/applications" "$PKG/usr/share/doc/dezkvm-desktop" "$PKG/usr/lib/udev/rules.d" "$OUT"
install -m755 "$BIN" "$PKG/usr/bin/dezkvm-desktop"
install -m644 "$HERE/dezkvm-desktop.desktop" "$PKG/usr/share/applications/"
for s in 16 32 48 64 128 256 512; do
  d="$PKG/usr/share/icons/hicolor/${s}x${s}/apps"; mkdir -p "$d"
  install -m644 "$ROOT/app/assets/icon-$s.png" "$d/dezkvm-desktop.png"
done
install -m644 "$HERE/70-dezkvm-desktop.rules" "$PKG/usr/lib/udev/rules.d/"
cp "$ROOT/../LICENSE" "$PKG/usr/share/doc/dezkvm-desktop/copyright"
install -m644 "$ROOT/THIRD_PARTY_LICENSES.md" "$PKG/usr/share/doc/dezkvm-desktop/"
[ -f "$ROOT/THIRD_PARTY_LICENSES_FULL.txt" ] && gzip -9c "$ROOT/THIRD_PARTY_LICENSES_FULL.txt" > "$PKG/usr/share/doc/dezkvm-desktop/THIRD_PARTY_LICENSES_FULL.txt.gz"
SIZE=$(du -sk "$PKG/usr" | cut -f1)
cat > "$PKG/DEBIAN/control" <<CTRL
Package: dezkvm-desktop
Version: ${VERSION}
Section: utils
Priority: optional
Architecture: ${DEBARCH}
Installed-Size: ${SIZE}
Depends: libc6 (>= 2.35), libasound2t64 | libasound2, libxkbcommon0, libxkbcommon-x11-0, libx11-6, libxcursor1, libxi6
Recommends: mesa-vulkan-drivers | libvulkan1 | libgl1, libwayland-client0
Maintainer: DezKVM Desktop contributors <noreply@users.noreply.github.com>
Homepage: https://github.com/palermostest25/DezKVM-Go
Description: Lightweight offline USB KVM client
 Control a headless computer from this one through a USB HDMI capture card
 (UVC) and a CH9329 UART-to-USB-HID keyboard/mouse controller. Native
 application: no browser, no web server, no network access, no telemetry.
CTRL
cat > "$PKG/DEBIAN/postinst" <<'SH'
#!/bin/sh
set -e
if command -v udevadm >/dev/null 2>&1; then
  udevadm control --reload-rules >/dev/null 2>&1 || true
  udevadm trigger --subsystem-match=tty >/dev/null 2>&1 || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then update-desktop-database -q || true; fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then gtk-update-icon-cache -q /usr/share/icons/hicolor || true; fi
exit 0
SH
cp "$PKG/DEBIAN/postinst" "$PKG/DEBIAN/postrm"
chmod 755 "$PKG/DEBIAN/postinst" "$PKG/DEBIAN/postrm"
dpkg-deb --root-owner-group --build "$PKG" "$OUT/dezkvm-desktop_${VERSION}_${DEBARCH}.deb"
rm -rf "$WORK"
