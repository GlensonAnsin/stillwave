"""Writes a 1024x1024 placeholder app icon (teal disc with a white wave).

Usage: python scripts/make_icon.py out.png
"""
import math
import struct
import sys
import zlib

N = 1024
rows = []
for y in range(N):
    row = bytearray([0])
    for x in range(N):
        dx, dy = x - N / 2, y - N / 2
        r = math.hypot(dx, dy)
        if r > N / 2 - 8:
            px = (0, 0, 0, 0)
        else:
            wave = N / 2 + math.sin((x / N) * 4 * math.pi) * N * 0.12
            on_wave = abs(y - wave) < N * 0.035 and r < N * 0.38
            px = (255, 255, 255, 255) if on_wave else (14, 143, 138, 255)
        row += bytes(px)
    rows.append(bytes(row))


def chunk(tag, data):
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)


png = (
    b"\x89PNG\r\n\x1a\n"
    + chunk(b"IHDR", struct.pack(">IIBBBBB", N, N, 8, 6, 0, 0, 0))
    + chunk(b"IDAT", zlib.compress(b"".join(rows), 9))
    + chunk(b"IEND", b"")
)
open(sys.argv[1] if len(sys.argv) > 1 else "icon-source.png", "wb").write(png)
