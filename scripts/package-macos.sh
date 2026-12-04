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

# Icon: generated procedurally so the repository needs no binary assets.
icon_dir="$root/dist/icon.iconset"
rm -rf "$icon_dir" && mkdir -p "$icon_dir"
python3 "$root/scripts/make_icon.py" "$icon_dir/icon_512x512@2x.png" 1024
for size in 16 32 64 128 256 512; do
  sips -z "$size" "$size" "$icon_dir/icon_512x512@2x.png" --out "$icon_dir/icon_${size}x${size}.png" >/dev/null
done
cp "$icon_dir/icon_32x32.png" "$icon_dir/icon_16x16@2x.png"
cp "$icon_dir/icon_64x64.png" "$icon_dir/icon_32x32@2x.png"
cp "$icon_dir/icon_256x256.png" "$icon_dir/icon_128x128@2x.png"
cp "$icon_dir/icon_512x512.png" "$icon_dir/icon_256x256@2x.png"
rm -f "$icon_dir/icon_64x64.png"
iconutil -c icns "$icon_dir" -o "$app/Contents/Resources/AppIcon.icns"

# Ad-hoc signature: required on Apple Silicon. Without a Developer ID the first launch of a
# downloaded copy needs "Open Anyway" in System Settings (see docs/RELEASING.md).
codesign --force --deep --sign - "$app"
codesign --verify --deep --strict "$app"

mkdir -p "$root/dist"
ditto -c -k --keepParent "$app" "$root/dist/repo-atlas-v${version}-macos-${arch}.zip"
ls -la "$root/dist"
