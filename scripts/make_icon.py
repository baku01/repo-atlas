"""Draws the app icon (a commit graph on a dark rounded square) as a PNG using only the stdlib.
usage: make_icon.py <out.png> <size>"""
import math
import struct
import sys
import zlib

out, size = sys.argv[1], int(sys.argv[2])
S = size
BG = (28, 30, 35)
LANES = [(21, 160, 191), (6, 105, 247), (142, 0, 194), (46, 206, 157)]


def dist_seg(px, py, ax, ay, bx, by):
    dx, dy = bx - ax, by - ay
    t = max(0.0, min(1.0, ((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)))
    return math.hypot(px - (ax + t * dx), py - (ay + t * dy))


# nodes (x, y, lane) in unit coordinates and edges between them
nodes = [(0.30, 0.22, 0), (0.30, 0.50, 0), (0.30, 0.78, 0), (0.70, 0.36, 1), (0.70, 0.64, 3)]
edges = [(0, 1, 0), (1, 2, 0), (1, 3, 1), (3, 4, 1), (4, 2, 3)]
radius_node, width = 0.075 * S, 0.035 * S
corner = 0.22 * S
rows = []
for y in range(S):
    row = bytearray([0])
    for x in range(S):
        # rounded square mask
        cx, cy = min(max(x, corner), S - corner), min(max(y, corner), S - corner)
        inside = math.hypot(x - cx, y - cy) <= corner
        if not inside:
            row += bytes((0, 0, 0, 0))
            continue
        colour = BG
        for a, b, lane in edges:
            ax, ay, _ = nodes[a]
            bx, by, _ = nodes[b]
            if dist_seg(x, y, ax * S, ay * S, bx * S, by * S) <= width:
                colour = LANES[lane]
        for nx, ny, lane in nodes:
            d = math.hypot(x - nx * S, y - ny * S)
            if d <= radius_node:
                colour = LANES[lane] if d > radius_node * 0.45 else BG
        row += bytes((*colour, 255))
    rows.append(bytes(row))


def chunk(kind, data):
    body = kind + data
    return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body) & 0xFFFFFFFF)


png = b"\x89PNG\r\n\x1a\n"
png += chunk(b"IHDR", struct.pack(">IIBBBBB", S, S, 8, 6, 0, 0, 0))
png += chunk(b"IDAT", zlib.compress(b"".join(rows), 9))
png += chunk(b"IEND", b"")
open(out, "wb").write(png)
