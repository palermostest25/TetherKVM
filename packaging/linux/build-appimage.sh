#!/usr/bin/env bash
# Build an AppImage from a release binary.
# Usage: packaging/linux/build-appimage.sh <binary> <x86_64|aarch64> <version> <outdir>
set -euo pipefail
BIN=$1; ARCH=$2; VERSION=$3; OUT=$4
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
WORK=$(mktemp -d)
APPDIR="$WORK/TetherKVM.AppDir"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications" "$APPDIR/usr/share/doc/tetherkvm" "$OUT"
install -m755 "$BIN" "$APPDIR/usr/bin/tetherkvm"
install -m644 "$HERE/tetherkvm.desktop" "$APPDIR/usr/share/applications/"
install -m644 "$HERE/tetherkvm.desktop" "$APPDIR/tetherkvm.desktop"
for s in 16 32 48 64 128 256 512; do
  d="$APPDIR/usr/share/icons/hicolor/${s}x${s}/apps"; mkdir -p "$d"
  install -m644 "$ROOT/app/assets/icon-$s.png" "$d/tetherkvm.png"
done
install -m644 "$ROOT/app/assets/icon-256.png" "$APPDIR/tetherkvm.png"
ln -sf tetherkvm.png "$APPDIR/.DirIcon"
install -m644 "$ROOT/LICENSE" "$APPDIR/usr/share/doc/tetherkvm/LICENSE"
install -m644 "$ROOT/THIRD_PARTY_LICENSES.md" "$APPDIR/usr/share/doc/tetherkvm/"
[ -f "$ROOT/THIRD_PARTY_LICENSES_FULL.txt" ] && install -m644 "$ROOT/THIRD_PARTY_LICENSES_FULL.txt" "$APPDIR/usr/share/doc/tetherkvm/"
install -m644 "$HERE/70-tetherkvm.rules" "$APPDIR/usr/share/doc/tetherkvm/"
cat > "$APPDIR/AppRun" <<'RUN'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
exec "$HERE/usr/bin/tetherkvm" "$@"
RUN
chmod +x "$APPDIR/AppRun"
TOOL="${APPIMAGETOOL:-$WORK/appimagetool}"
if [ ! -x "$TOOL" ]; then
  curl -fsSL -o "$TOOL" "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-${ARCH}.AppImage"
  chmod +x "$TOOL"
fi
# The binary only needs the system's libc, libm, libgcc_s and libasound
# (ALSA, present on every desktop distribution; excluded from AppImages by
# convention). GPU, X11/Wayland and Vulkan libraries are loaded at runtime
# from the host, as they must match its drivers (on X11 that includes
# libxkbcommon-x11, libXcursor and libXi, present on desktop systems).
ARCH=$ARCH APPIMAGE_EXTRACT_AND_RUN=1 "$TOOL" --no-appstream "$APPDIR" "$OUT/TetherKVM-${VERSION}-${ARCH}.AppImage"
rm -rf "$WORK"
echo "built $OUT/TetherKVM-${VERSION}-${ARCH}.AppImage"
