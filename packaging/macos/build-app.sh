#!/usr/bin/env bash
# Build a universal (arm64 + x86_64) .app bundle and a DMG.
# Usage: packaging/macos/build-app.sh <arm64-binary> <x86_64-binary> <version> <outdir>
# Either binary may be "-" to build a single-architecture bundle.
set -euo pipefail
ARM=$1; X64=$2; VERSION=$3; OUT=$4
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
WORK=$(mktemp -d)
APP="$WORK/DezKVM Desktop.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/Licenses" "$OUT"
BINS=()
[ "$ARM" != "-" ] && BINS+=("$ARM")
[ "$X64" != "-" ] && BINS+=("$X64")
if [ ${#BINS[@]} -eq 2 ]; then
  lipo -create -output "$APP/Contents/MacOS/dezkvm-desktop" "${BINS[@]}"
  SUFFIX=universal
else
  cp "${BINS[0]}" "$APP/Contents/MacOS/dezkvm-desktop"
  SUFFIX=$(lipo -archs "${BINS[0]}" | tr ' ' '-')
fi
chmod 755 "$APP/Contents/MacOS/dezkvm-desktop"
sed "s/__VERSION__/${VERSION}/g" "$HERE/Info.plist" > "$APP/Contents/Info.plist"
cp "$ROOT/app/assets/icon.icns" "$APP/Contents/Resources/icon.icns"
cp "$ROOT/../LICENSE" "$APP/Contents/Resources/Licenses/LICENSE.txt"
cp "$ROOT/THIRD_PARTY_LICENSES.md" "$APP/Contents/Resources/Licenses/"
[ -f "$ROOT/THIRD_PARTY_LICENSES_FULL.txt" ] && cp "$ROOT/THIRD_PARTY_LICENSES_FULL.txt" "$APP/Contents/Resources/Licenses/"
# Ad-hoc signature only (required for Apple Silicon to run the binary).
# This is NOT Developer ID signing or notarisation: Gatekeeper will ask the
# user to confirm the first launch (right-click > Open).
codesign --force --deep --sign - "$APP"
ZIP="$OUT/DezKVM_Desktop-${VERSION}-macos-${SUFFIX}.zip"
(cd "$WORK" && ditto -c -k --keepParent "DezKVM Desktop.app" "$ZIP")
DMGROOT="$WORK/dmg"
mkdir -p "$DMGROOT"
cp -R "$APP" "$DMGROOT/"
ln -s /Applications "$DMGROOT/Applications"
hdiutil create -volname "DezKVM Desktop" -srcfolder "$DMGROOT" -ov -format UDZO "$OUT/DezKVM_Desktop-${VERSION}-macos-${SUFFIX}.dmg"
rm -rf "$WORK"
echo "built $OUT/DezKVM_Desktop-${VERSION}-macos-${SUFFIX}.dmg"
