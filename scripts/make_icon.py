"""Builds Repo Atlas app icons (macOS .icns/.png and Windows .ico) from packaging/icon*.svg.

Usage:
  make_icon.py --all                # regenerates packaging/macos/AppIcon.icns, AppIcon512.png and packaging/windows/AppIcon.ico
  make_icon.py <out.png> <size>     # renders packaging/icon.svg at <size>x<size> PNG
"""
import os
import shutil
import struct
import subprocess
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
MAC_SVG = os.path.join(ROOT, "packaging", "icon.svg")
WIN_SVG = os.path.join(ROOT, "packaging", "icon-windows.svg")


def rasterize(svg_path: str, out_png: str, size: int) -> None:
    subprocess.run(
        ["rsvg-convert", "-w", str(size), "-h", str(size), svg_path, "-o", out_png],
        check=True,
    )


def build_all() -> None:
    mac_dir = os.path.join(ROOT, "packaging", "macos")
    win_dir = os.path.join(ROOT, "packaging", "windows")
    os.makedirs(mac_dir, exist_ok=True)
    os.makedirs(win_dir, exist_ok=True)

    with tempfile.TemporaryDirectory() as tmp:
        iconset = os.path.join(tmp, "AppIcon.iconset")
        os.makedirs(iconset)
        slots = [
            ("icon_16x16.png", 16),
            ("icon_16x16@2x.png", 32),
            ("icon_32x32.png", 32),
            ("icon_32x32@2x.png", 64),
            ("icon_128x128.png", 128),
            ("icon_128x128@2x.png", 256),
            ("icon_256x256.png", 256),
            ("icon_256x256@2x.png", 512),
            ("icon_512x512.png", 512),
            ("icon_512x512@2x.png", 1024),
        ]
        for filename, size in slots:
            rasterize(MAC_SVG, os.path.join(iconset, filename), size)
        subprocess.run(
            ["iconutil", "-c", "icns", iconset, "-o", os.path.join(mac_dir, "AppIcon.icns")],
            check=True,
        )
        shutil.copyfile(os.path.join(iconset, "icon_512x512.png"), os.path.join(mac_dir, "AppIcon512.png"))

        win_sizes = [16, 24, 32, 48, 64, 128, 256]
        pngs = []
        for size in win_sizes:
            p = os.path.join(tmp, f"win_{size}.png")
            rasterize(WIN_SVG, p, size)
            with open(p, "rb") as f:
                pngs.append(f.read())

        header = struct.pack("<HHH", 0, 1, len(win_sizes))
        offset = 6 + 16 * len(win_sizes)
        entries = bytearray()
        for size, data in zip(win_sizes, pngs):
            dim = 0 if size == 256 else size
            entries += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(data), offset)
            offset += len(data)
        with open(os.path.join(win_dir, "AppIcon.ico"), "wb") as f:
            f.write(header)
            f.write(entries)
            for data in pngs:
                f.write(data)


if __name__ == "__main__":
    if len(sys.argv) == 2 and sys.argv[1] == "--all":
        build_all()
    elif len(sys.argv) == 3:
        rasterize(MAC_SVG, sys.argv[1], int(sys.argv[2]))
    else:
        sys.exit("usage: make_icon.py --all | make_icon.py <out.png> <size>")
