"""Draws the PSP-Connect application icon and writes it as a Windows .ico file.

Usage: python make_icon.py <output.ico> [preview.png]

The same look as the other Raven Suite apps (psp-projector): a dark tile with a
white PSP and a blue screen. PSP-Connect's badge is green with wireless arcs
(ad hoc play). Pure Python: shapes are signed-distance functions, so edges are
smooth at every size.
"""
import math
import struct
import sys
import zlib


def rounded_box(px, py, cx, cy, hx, hy, r):
    """Signed distance from (px, py) to a rounded rectangle."""
    qx = abs(px - cx) - (hx - r)
    qy = abs(py - cy) - (hy - r)
    ox, oy = max(qx, 0.0), max(qy, 0.0)
    return (ox * ox + oy * oy) ** 0.5 + min(max(qx, qy), 0.0) - r


def circle(px, py, cx, cy, r):
    return ((px - cx) ** 2 + (py - cy) ** 2) ** 0.5 - r


def arc(px, py, cx, cy, r, width, half_angle):
    """An arc of radius r opening upwards (within half_angle of straight up), round ends."""
    dx, dy = px - cx, py - cy
    if -dy >= abs(dx) / math.tan(half_angle) and dy < 0:
        return abs((dx * dx + dy * dy) ** 0.5 - r) - width / 2
    ex, ey = r * math.sin(half_angle), -r * math.cos(half_angle)
    return min(((dx - ex) ** 2 + (dy - ey) ** 2) ** 0.5, ((dx + ex) ** 2 + (dy - ey) ** 2) ** 0.5) - width / 2


def over(dst, src, a):
    """Blend colour `src` with coverage `a` over straight-alpha RGBA `dst`."""
    r, g, b, da = dst
    oa = a + da * (1 - a)
    if oa <= 0:
        return (0.0, 0.0, 0.0, 0.0)
    return ((src[0] * a + r * da * (1 - a)) / oa,
            (src[1] * a + g * da * (1 - a)) / oa,
            (src[2] * a + b * da * (1 - a)) / oa, oa)


def hexc(s):
    return tuple(int(s[i:i + 2], 16) / 255.0 for i in (1, 3, 5))


def lerp(a, b, t):
    return tuple(a[i] + (b[i] - a[i]) * t for i in range(3))


def render(n):
    """Return n*n RGBA bytes (top row first)."""
    out = bytearray()
    bg0, bg1 = hexc("#343a4a"), hexc("#14161c")
    body = hexc("#eef1f6")
    body_shade = hexc("#c9cfda")
    scr0, scr1 = hexc("#4f9bff"), hexc("#2456d6")
    key = hexc("#8f98a8")
    badge = hexc("#4dd973")
    white = (1.0, 1.0, 1.0)
    bx, by = 0.775, 0.245
    detail = n >= 32           # the arcs only where there are pixels for them
    for y in range(n):
        for x in range(n):
            u, v = (x + 0.5) / n, (y + 0.5) / n
            aa = 1.0 / n

            def cov(d):
                return min(1.0, max(0.0, 0.5 - d / aa))

            c = (0.0, 0.0, 0.0, 0.0)
            c = over(c, lerp(bg0, bg1, v), cov(rounded_box(u, v, 0.5, 0.5, 0.47, 0.47, 0.22)))
            c = over(c, lerp(body, body_shade, min(1.0, max(0.0, (v - 0.36) / 0.36))),
                     cov(rounded_box(u, v, 0.5, 0.56, 0.40, 0.185, 0.185)))
            c = over(c, lerp(scr0, scr1, min(1.0, max(0.0, (v - 0.44) / 0.24))),
                     cov(rounded_box(u, v, 0.5, 0.56, 0.205, 0.122, 0.025)))
            c = over(c, key, cov(circle(u, v, 0.195, 0.56, 0.045)))
            c = over(c, key, cov(circle(u, v, 0.805, 0.56, 0.045)))
            # Badge: green, with a dark ring so it reads on the light body.
            c = over(c, bg1, cov(circle(u, v, bx, by, 0.135)))
            c = over(c, badge, cov(circle(u, v, bx, by, 0.105)))
            if detail:
                cy = by + 0.045
                c = over(c, white, cov(circle(u, v, bx, cy, 0.016)))
                c = over(c, white, cov(arc(u, v, bx, cy, 0.042, 0.017, math.radians(48))))
                c = over(c, white, cov(arc(u, v, bx, cy, 0.074, 0.017, math.radians(48))))
            out += bytes((int(c[0] * 255 + 0.5), int(c[1] * 255 + 0.5),
                          int(c[2] * 255 + 0.5), int(c[3] * 255 + 0.5)))
    return bytes(out)


def png(n, rgba):
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))
    raw = b"".join(b"\0" + rgba[y * n * 4:(y + 1) * n * 4] for y in range(n))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", n, n, 8, 6, 0, 0, 0)) +
            chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def dib(n, rgba):
    """32-bit bitmap as stored inside an .ico: bottom-up BGRA plus an empty mask."""
    head = struct.pack("<IiiHHIIiiII", 40, n, n * 2, 1, 32, 0, 0, 0, 0, 0, 0)
    rows = []
    for y in range(n - 1, -1, -1):
        row = bytearray()
        for x in range(n):
            r, g, b, a = rgba[(y * n + x) * 4:(y * n + x) * 4 + 4]
            row += bytes((b, g, r, a))
        rows.append(bytes(row))
    mask_row = b"\0" * (((n + 31) // 32) * 4)
    return head + b"".join(rows) + mask_row * n


def main():
    sizes = [16, 20, 24, 32, 40, 48, 64, 256]
    images = []
    big = None
    for n in sizes:
        rgba = render(n)
        if n >= 256:
            big = png(n, rgba)
            images.append(big)
        else:
            images.append(dib(n, rgba))
    header = struct.pack("<HHH", 0, 1, len(sizes))
    offset = 6 + 16 * len(sizes)
    entries = b""
    for n, img in zip(sizes, images):
        entries += struct.pack("<BBBBHHII", n % 256, n % 256, 0, 0, 1, 32, len(img), offset)
        offset += len(img)
    with open(sys.argv[1], "wb") as f:
        f.write(header + entries + b"".join(images))
    if len(sys.argv) > 2:
        with open(sys.argv[2], "wb") as f:
            f.write(big)


if __name__ == "__main__":
    main()
