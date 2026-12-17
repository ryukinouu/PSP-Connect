#!/usr/bin/env python3
"""Turns the PPM pictures that tools/hud_preview/run.sh wrote into PNG (and removes the PPM).

    python tools/hud_preview/to_png.py [folder] [--scale N] [--sheet FILE --of NAME ...]

The default folder is out/hud-preview. With --scale each pixel becomes N by N.
With --sheet the pictures named after --of (as "06-room-chat") are also put side by side, two in
a row, into FILE at their own size: docs/menu.png, the README's picture, is made like that from
03-online, 06-room-chat, 11-quitting and 19-notice-lobby.
Needs only Python 3.
"""

import argparse
import struct
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent


def read_ppm(path):
    data = path.read_bytes()
    parts, at = [], 0
    while len(parts) < 4:                       # P6, width, height, 255
        end = at
        while data[end:end + 1] not in (b" ", b"\n"):
            end += 1
        parts.append(data[at:end])
        at = end + 1
    assert parts[0] == b"P6" and parts[3] == b"255", path
    return int(parts[1]), int(parts[2]), data[at:]


def png(width, height, rgb):
    def chunk(tag, body):
        return struct.pack(">I", len(body)) + tag + body + struct.pack(">I", zlib.crc32(tag + body))
    rows = b"".join(b"\0" + rgb[y * width * 3:(y + 1) * width * 3] for y in range(height))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)) +
            chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b""))


def scaled(width, height, rgb, n):
    out = bytearray()
    for y in range(height):
        row = bytearray()
        for x in range(width):
            row += rgb[(y * width + x) * 3:(y * width + x) * 3 + 3] * n
        out += bytes(row) * n
    return width * n, height * n, bytes(out)


def sheet(pictures, columns=2, gap=8, ground=(7, 8, 12)):
    """Pictures of one size (width, height, rgb) as one picture, in rows on Raven Suite's ink."""
    width, height = pictures[0][0], pictures[0][1]
    rows = -(-len(pictures) // columns)
    w = columns * width + (columns + 1) * gap
    h = rows * height + (rows + 1) * gap
    out = bytearray(bytes(ground) * (w * h))
    for i, (_, _, rgb) in enumerate(pictures):
        left = gap + (i % columns) * (width + gap)
        top = gap + (i // columns) * (height + gap)
        for y in range(height):
            at = ((top + y) * w + left) * 3
            out[at:at + width * 3] = rgb[y * width * 3:(y + 1) * width * 3]
    return w, h, bytes(out)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("folder", nargs="?", type=Path, default=ROOT / "out" / "hud-preview")
    parser.add_argument("--scale", type=int, default=1)
    parser.add_argument("--sheet", type=Path, help="also write some of the pictures as one, to this file")
    parser.add_argument("--of", nargs="+", default=[], metavar="NAME", help="the pictures for --sheet")
    args = parser.parse_args()
    if args.sheet:
        width, height, rgb = sheet([read_ppm(args.folder / f"{name}.ppm") for name in args.of])
        args.sheet.write_bytes(png(width, height, rgb))
        print(args.sheet)
    for path in sorted(args.folder.glob("*.ppm")):
        width, height, rgb = read_ppm(path)
        if args.scale > 1:
            width, height, rgb = scaled(width, height, rgb, args.scale)
        path.with_suffix(".png").write_bytes(png(width, height, rgb))
        path.unlink()
        print(path.with_suffix(".png").name)


if __name__ == "__main__":
    main()
