#!/bin/sh
# Regenerates every icon of the app and the website from the pictures in resources/icon:
#   icon.png         1024 px, chrome mark and sparks on the macOS plate (824 px body, 100 px margin)
#   icon-small.png   the same for 64 px and below: brighter metal, fewer and bigger sparks
#   icon-square.png  full bleed, for systems that cut their own corners
#   mark.png         the mark alone on a transparent background, for dark pages
# Runs on macOS only (sips, iconutil). The results are committed, so building the app does not need this script.
set -eu
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# render SIZE OUT: the picture meant for that size
render() {
    source=resources/icon/icon.png
    if [ "$1" -le 64 ]; then source=resources/icon/icon-small.png; fi
    sips -s format png -z "$1" "$1" "$source" --out "$2" >/dev/null
}

# macOS
set_dir="$work/AppIcon.iconset"
mkdir "$set_dir"
for size in 16 32 128 256 512; do
    render "$size" "$set_dir/icon_${size}x${size}.png"
    render $((size * 2)) "$set_dir/icon_${size}x${size}@2x.png"
done
iconutil -c icns "$set_dir" -o resources/AppIcon.icns

# Windows
for size in 16 20 24 32 40 48 64 128 256; do render "$size" "$work/$size.png"; done
python3 - "$work" resources/windows/pi-gpui.ico <<'PY'
import struct, sys
from pathlib import Path

sizes = (16, 20, 24, 32, 40, 48, 64, 128, 256)
pictures = [(Path(sys.argv[1]) / f"{size}.png").read_bytes() for size in sizes]
offset = 6 + 16 * len(sizes)
header = struct.pack("<HHH", 0, 1, len(sizes))
for size, picture in zip(sizes, pictures):
    header += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(picture), offset)
    offset += len(picture)
Path(sys.argv[2]).write_bytes(header + b"".join(pictures))
PY

# Linux
render 512 resources/linux/pi-gpui.png

# Website. The app icon keeps the macOS margin around its plate; browsers and home screens expect
# the artwork to fill the canvas, so there it is cropped to the plate.
render 512 site/img/icon-512.png
sips -s format png -c 412 412 resources/icon/icon-small.png --out "$work/plate.png" >/dev/null
sips -z 64 64 "$work/plate.png" --out site/img/favicon-64.png >/dev/null
sips -z 128 128 "$work/plate.png" --out "$work/tab.png" >/dev/null
{
    printf '<svg xmlns="http://www.w3.org/2000/svg" width="128" height="128" viewBox="0 0 128 128">\n  <title>Pi GPUI</title>\n  <image width="128" height="128" href="data:image/png;base64,'
    base64 < "$work/tab.png" | tr -d '\n'
    printf '"/>\n</svg>\n'
} > site/img/icon.svg
sips -z 180 180 resources/icon/icon-square.png --out site/img/apple-touch-icon.png >/dev/null
sips -z 180 180 resources/icon/mark.png --out site/img/mark-hot.png >/dev/null
echo "resources/AppIcon.icns resources/windows/pi-gpui.ico resources/linux/pi-gpui.png site/img"
