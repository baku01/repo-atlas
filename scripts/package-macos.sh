#!/usr/bin/env bash
# Builds "Repo Atlas.app" for one target and zips it as dist/repo-atlas-v<version>-macos-<arch>.zip.
# usage: package-macos.sh <rust-target> <version> <arch>
set -euo pipefail

target="${1:?rust target}"
version="${2:?version}"
arch="${3:?arch label (aarch64|x86_64)}"
root="$(cd "$(dirname "$0")/.." && pwd)"
bin="$root/target/$target/release/repo-atlas"
app="$root/dist/stage/Repo Atlas.app"

rm -rf "$root/dist/stage"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin" "$app/Contents/MacOS/repo-atlas"
sed "s/@VERSION@/$version/g" "$root/packaging/macos/Info.plist.in" > "$app/Contents/Info.plist"
printf 'APPL????' > "$app/Contents/PkgInfo"

if [ -f "$root/packaging/macos/AppIcon.icns" ]; then
  cp "$root/packaging/macos/AppIcon.icns" "$app/Contents/Resources/AppIcon.icns"
else
  # Fallback: generate iconset from packaging/icon.svg via make_icon.py
  python3 "$root/scripts/make_icon.py" --all
  cp "$root/packaging/macos/AppIcon.icns" "$app/Contents/Resources/AppIcon.icns"
fi

# Ad-hoc signature: required on Apple Silicon. Without a Developer ID the first launch of a
# downloaded copy needs "Open Anyway" in System Settings (see docs/RELEASING.md).
codesign --force --deep --sign - "$app"
codesign --verify --deep --strict "$app"

mkdir -p "$root/dist"
ditto -c -k --keepParent "$app" "$root/dist/repo-atlas-v${version}-macos-${arch}.zip"
ls -la "$root/dist"
