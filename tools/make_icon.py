"""Draws the application icon and writes it as a Windows .ico file.

Usage: python make_icon.py <output.ico> [preview.png]

The icon is the app's tile in Raven Suite: its glyph, in ink, on a rounded
square in its accent colour (AppIcon.svelte and Icon.svelte in the raven-suite
repository). The three apps share this file; only APP differs. Pure Python:
the tile and the glyph's strokes are signed-distance shapes, so edges are
smooth at every size.
"""
import math
import re
import struct
import sys
import zlib

APP = "connect"

# The catalog's accent colour and glyph for each app (raven-suite: catalog/apps.json).
APPS = {
    "project": ("#38bdf8", "cast"),
    "read": ("#f0716a", "book"),
    "connect": ("#a78bfa", "players"),
}

# 24x24 line drawings, as in raven-suite's src/lib/Icon.svelte.
GLYPHS = {
    "cast": [
        "M3 8V6.5A1.5 1.5 0 0 1 4.5 5h15A1.5 1.5 0 0 1 21 6.5v11a1.5 1.5 0 0 1-1.5 1.5H13",
        "M3 12a7 7 0 0 1 7 7",
        "M3 15.5A3.5 3.5 0 0 1 6.5 19",
        "M3 19h.01",
    ],
    "book": [
        "M12 6.5C10.2 5.2 7.7 4.7 4 5v13c3.7-.3 6.2.2 8 1.5",
        "M12 6.5c1.8-1.3 4.3-1.8 8-1.5v13c-3.7-.3-6.2.2-8 1.5",
        "M12 6.5v13",
    ],
    "players": [
        "M6 9.5a2.5 2.5 0 1 0 0 5a2.5 2.5 0 1 0 0-5",
        "M18 3.5a2.5 2.5 0 1 0 0 5a2.5 2.5 0 1 0 0-5",
        "M18 15.5a2.5 2.5 0 1 0 0 5a2.5 2.5 0 1 0 0-5",
        "M8.2 10.9l7.6-3.8",
        "M8.2 13.1l7.6 3.8",
    ],
}

INK = "#07080c"             # the theme's --ink-0: the glyph's colour
RADIUS = 0.28               # corner radius, as a part of the tile's side
GRADIENT_DEG = 140.0        # CSS angle of the tile's gradient
HIGHLIGHT = 0.3             # the light line along the top edge


# ---- colour ----------------------------------------------------------------------------------

def hexc(s):
    return tuple(int(s[i:i + 2], 16) / 255.0 for i in (1, 3, 5))


def _linear(c):
    return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4


def _gamma(c):
    c = min(1.0, max(0.0, c))
    return 12.92 * c if c <= 0.0031308 else 1.055 * c ** (1 / 2.4) - 0.055


def _oklab(rgb):
    r, g, b = (_linear(c) for c in rgb)
    l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b) ** (1 / 3)
    m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b) ** (1 / 3)
    s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b) ** (1 / 3)
    return (0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
            1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
            0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s)


def _srgb(lab):
    L, a, b = lab
    l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3
    m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3
    s = (L - 0.0894841775 * a - 1.2914855480 * b) ** 3
    return (_gamma(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
            _gamma(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
            _gamma(-0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s))


def mix(a, b, part):
    """CSS color-mix(in oklab, a, b part): `part` of b, the rest a."""
    la, lb = _oklab(a), _oklab(b)
    return _srgb(tuple(la[i] + (lb[i] - la[i]) * part for i in range(3)))


def over(dst, src, a):
    """Blend colour `src` with coverage `a` over straight-alpha RGBA `dst`."""
    r, g, b, da = dst
    oa = a + da * (1 - a)
    if oa <= 0:
        return (0.0, 0.0, 0.0, 0.0)
    return ((src[0] * a + r * da * (1 - a)) / oa,
            (src[1] * a + g * da * (1 - a)) / oa,
            (src[2] * a + b * da * (1 - a)) / oa, oa)


# ---- the glyph: SVG paths as line segments -----------------------------------------------------

_TOKEN = re.compile(r"[A-Za-z]|-?(?:\d+\.?\d*|\.\d+)")


def _arc(x0, y0, r, large, sweep, x1, y1, steps=24):
    """Points along an SVG circular arc from (x0, y0) to (x1, y1), the start left out."""
    hx, hy = (x0 - x1) / 2, (y0 - y1) / 2
    r = max(r, math.hypot(hx, hy))                  # too small to reach: grow, as SVG does
    k = math.sqrt(max(0.0, r * r - hx * hx - hy * hy) / max(1e-12, hx * hx + hy * hy))
    if large == sweep:
        k = -k
    cx, cy = (x0 + x1) / 2 + k * hy, (y0 + y1) / 2 - k * hx
    a0 = math.atan2(y0 - cy, x0 - cx)
    da = math.atan2(y1 - cy, x1 - cx) - a0
    if sweep and da < 0:
        da += 2 * math.pi
    if not sweep and da > 0:
        da -= 2 * math.pi
    return [(cx + r * math.cos(a0 + da * i / steps), cy + r * math.sin(a0 + da * i / steps))
            for i in range(1, steps + 1)]


def flatten(d):
    """An SVG path (the commands M L H V C A Z, either case) as lists of points."""
    tokens = _TOKEN.findall(d)
    lines, cmd, x, y, i = [], "", 0.0, 0.0, 0

    def take(count):
        nonlocal i
        values = [float(t) for t in tokens[i:i + count]]
        i += count
        return values

    while i < len(tokens):
        if tokens[i].isalpha():
            cmd = tokens[i]
            i += 1
        rel = cmd.islower()
        ox, oy = (x, y) if rel else (0.0, 0.0)
        kind = cmd.upper()
        if kind == "M":
            x, y = take(2)
            x, y = x + ox, y + oy
            lines.append([(x, y)])
            cmd = "l" if rel else "L"               # further pairs are lines
        elif kind == "L":
            x, y = take(2)
            x, y = x + ox, y + oy
            lines[-1].append((x, y))
        elif kind == "H":
            x = take(1)[0] + ox
            lines[-1].append((x, y))
        elif kind == "V":
            y = take(1)[0] + oy
            lines[-1].append((x, y))
        elif kind == "C":
            x1, y1, x2, y2, x3, y3 = take(6)
            p = ((x, y), (x1 + ox, y1 + oy), (x2 + ox, y2 + oy), (x3 + ox, y3 + oy))
            for step in range(1, 25):
                t = step / 24
                w = ((1 - t) ** 3, 3 * t * (1 - t) ** 2, 3 * t * t * (1 - t), t ** 3)
                lines[-1].append((sum(w[n] * p[n][0] for n in range(4)),
                                  sum(w[n] * p[n][1] for n in range(4))))
            x, y = p[3]
        elif kind == "A":
            r, _ry, _turn, large, sweep, x1, y1 = take(7)       # circular arcs only
            x1, y1 = x1 + ox, y1 + oy
            lines[-1] += _arc(x, y, r, bool(large), bool(sweep), x1, y1)
            x, y = x1, y1
        elif kind == "Z":
            x, y = lines[-1][0]
            lines[-1].append((x, y))
        else:
            raise ValueError(f"path command {cmd!r} is not supported")
    return lines


def segments(glyph, left, top, side):
    """The glyph's strokes as line segments, its 24x24 box placed at (left, top) with `side`."""
    out = []
    for d in GLYPHS[glyph]:
        for line in flatten(d):
            pts = [(left + px * side / 24, top + py * side / 24) for px, py in line]
            for (ax, ay), (bx, by) in zip(pts, pts[1:]):
                dx, dy = bx - ax, by - ay
                length2 = dx * dx + dy * dy
                out.append((ax, ay, dx, dy, 1.0 / length2 if length2 > 1e-12 else 0.0))
    return out


# ---- the tile ------------------------------------------------------------------------------------

def rounded_box(px, py, cx, cy, hx, hy, r):
    """Signed distance from (px, py) to a rounded rectangle."""
    qx = abs(px - cx) - (hx - r)
    qy = abs(py - cy) - (hy - r)
    ox, oy = max(qx, 0.0), max(qy, 0.0)
    return (ox * ox + oy * oy) ** 0.5 + min(max(qx, qy), 0.0) - r


def glyph_fit(n):
    """How large the glyph is on a tile of n pixels, and how heavy its line (in 24ths of it).

    From 40 pixels up this is the hub's own tile; below, the drawing is made larger and
    heavier, or a taskbar icon would be a blur.
    """
    if n >= 40:
        return 0.52, 1.9
    if n >= 32:
        return 0.58, 2.2
    return 0.66, 2.5


def tile(n, accent, glyph, margin=1 / 32):
    """Return n*n RGBA bytes (top row first): the app's tile on a clear background."""
    accent = hexc(accent)
    ink = hexc(INK)
    start, end = mix(accent, (1.0, 1.0, 1.0), 0.24), mix(accent, (0.0, 0.0, 0.0), 0.26)
    angle = math.radians(GRADIENT_DEG)
    gx, gy = math.sin(angle), -math.cos(angle)
    side = n * (1 - 2 * margin)
    half, centre = side / 2, n / 2
    radius = side * RADIUS
    run = side * (abs(gx) + abs(gy))                # the gradient's length, as CSS defines it
    edge = side / 48                                # the highlight: one pixel on a 48 pixel tile

    part, weight = glyph_fit(n)
    box = side * part
    stroke = box * weight / 24 / 2
    segs = segments(glyph, centre - box / 2, centre - box / 2, box)
    reach = box / 2 + stroke + 1

    out = bytearray()
    for y in range(n):
        py = y + 0.5
        for x in range(n):
            px = x + 0.5
            inside = min(1.0, max(0.0, 0.5 - rounded_box(px, py, centre, centre, half, half, radius)))
            if inside <= 0:
                out += b"\0\0\0\0"
                continue
            t = min(1.0, max(0.0, ((px - centre) * gx + (py - centre) * gy) / run + 0.5))
            c = (start[0] + (end[0] - start[0]) * t, start[1] + (end[1] - start[1]) * t,
                 start[2] + (end[2] - start[2]) * t, inside)
            # the highlight: what a copy of the tile, moved down a little, leaves showing
            lower = min(1.0, max(0.0, 0.5 - rounded_box(px, py - edge, centre, centre, half, half, radius)))
            if lower < 1:
                c = over(c, (1.0, 1.0, 1.0), HIGHLIGHT * (1 - lower))[:3] + (inside,)
            if abs(px - centre) < reach and abs(py - centre) < reach:
                best = 1e9
                for ax, ay, dx, dy, inv in segs:
                    u = ((px - ax) * dx + (py - ay) * dy) * inv
                    u = 0.0 if u < 0 else 1.0 if u > 1 else u
                    ex, ey = px - ax - u * dx, py - ay - u * dy
                    d2 = ex * ex + ey * ey
                    if d2 < best:
                        best = d2
                drawn = min(1.0, max(0.0, 0.5 - (best ** 0.5 - stroke)))
                if drawn > 0:
                    c = over(c, ink, drawn)[:3] + (inside,)
            out += bytes((int(c[0] * 255 + 0.5), int(c[1] * 255 + 0.5),
                          int(c[2] * 255 + 0.5), int(c[3] * 255 + 0.5)))
    return bytes(out)


def render(n, app=APP):
    accent, glyph = APPS[app]
    return tile(n, accent, glyph)


# ---- files ---------------------------------------------------------------------------------------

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


def ico(app=APP, sizes=(16, 20, 24, 32, 40, 48, 64, 256)):
    """The .ico file's bytes, and the largest picture as a PNG."""
    images, big = [], b""
    for n in sizes:
        rgba = render(n, app)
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
    return header + entries + b"".join(images), big


def main():
    data, big = ico()
    with open(sys.argv[1], "wb") as f:
        f.write(data)
    if len(sys.argv) > 2:
        with open(sys.argv[2], "wb") as f:
            f.write(big)


if __name__ == "__main__":
    main()
