"""Makes the lettering, the symbols and the tile of the in-game menu.

Usage: python make_hud_font.py [--fonts DIR] [--preview sheet.png]

Writes psp/aemu/atpro/raven/rsfont.c, the data the menu in atpro.prx draws
with (psp/aemu/atpro/raven/rsui.c). The plugin has no font engine and little
memory, so everything is drawn here, once, and kept as small pictures of
"how much of this pixel is covered", sixteen steps from nothing to all:

  - three cuts of Raven Suite's typeface for the PSP (Atkinson Hyperlegible
    Next, the reader's ReaderSans, SIL Open Font License), ASCII only;
  - the buttons' symbols, arrows and a few small signs;
  - Raven Suite's tile, the raven, in colour (tools/raven-suite-tile.png,
    the hub's icon).

DIR holds ReaderSans-Regular.ttf and ReaderSans-Bold.ttf; they are in the
PSP-Journal repository (psp_reader/assets/fonts), which is where this looks
when the two repositories are side by side. The output is committed, so this
only has to run when the lettering changes. Needs Pillow.
"""
import argparse
import math
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont


ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "psp" / "aemu" / "atpro" / "raven" / "rsfont.c"
DEFAULT_FONTS = ROOT.parent / "PSP-Journal" / "psp_reader" / "assets" / "fonts"

FIRST, LAST = 32, 126

# name, file, size in pixels
FACES = [
    ("text", "ReaderSans-Regular.ttf", 12),
    ("bold", "ReaderSans-Bold.ttf", 12),
    ("title", "ReaderSans-Bold.ttf", 16),
]

TILE = 20                   # the tile's side in the menu's header
MAX_RADIUS = 10             # the roundest corner a panel can have
SCALE = 8                   # symbols are drawn this much larger and then reduced


def steps(value):
    """Coverage 0..255 as one of sixteen steps."""
    return (value * 15 + 127) // 255


# ---- lettering -------------------------------------------------------------------------------

def face(path, size):
    """The glyphs of one size: (line height, ascent, [(w, h, dx, dy, advance, rows)])."""
    font = ImageFont.truetype(str(path), size)
    ascent, descent = font.getmetrics()
    pad = size
    glyphs = []
    top, bottom = 0, 0
    for code in range(FIRST, LAST + 1):
        ch = chr(code)
        image = Image.new("L", (size * 3, size * 3), 0)
        ImageDraw.Draw(image).text((pad, pad), ch, font=font, fill=255, anchor="ls")
        box = image.point(lambda v: 255 if steps(v) else 0).getbbox()
        advance = int(round(font.getlength(ch)))
        if box is None:
            glyphs.append((0, 0, 0, 0, advance, []))
            continue
        x0, y0, x1, y1 = box
        rows = [[steps(image.getpixel((x, y))) for x in range(x0, x1)] for y in range(y0, y1)]
        glyphs.append((x1 - x0, y1 - y0, x0 - pad, y0 - pad, advance, rows))
        top, bottom = min(top, y0 - pad), max(bottom, y1 - pad)
    # the line: from the highest ink to the lowest, so nothing is cut and nothing wasted
    rise = -top
    line = rise + bottom
    glyphs = [(w, h, dx, dy + rise, adv, rows) for (w, h, dx, dy, adv, rows) in glyphs]
    return line, rise, glyphs


# ---- symbols ---------------------------------------------------------------------------------

def symbol(width, height, paint):
    """A small sign drawn large by `paint(draw, s)` and reduced to `width` x `height`."""
    s = SCALE
    image = Image.new("L", (width * s, height * s), 0)
    paint(ImageDraw.Draw(image), s)
    image = image.resize((width, height), Image.BOX)
    rows = [[steps(image.getpixel((x, y))) for x in range(width)] for y in range(height)]
    return (width, height, 0, 0, width, rows)


def _cross(d, s):
    w = int(1.5 * s)
    d.line([(1.6 * s, 1.6 * s), (8.4 * s, 8.4 * s)], fill=255, width=w)
    d.line([(8.4 * s, 1.6 * s), (1.6 * s, 8.4 * s)], fill=255, width=w)
    for x, y in ((1.6, 1.6), (8.4, 8.4), (8.4, 1.6), (1.6, 8.4)):
        d.ellipse([(x * s - w / 2, y * s - w / 2), (x * s + w / 2, y * s + w / 2)], fill=255)


def _circle(d, s):
    d.ellipse([(1.0 * s, 1.0 * s), (9.0 * s, 9.0 * s)], outline=255, width=int(1.5 * s))


def _triangle(d, s):
    points = [(5.0 * s, 1.2 * s), (9.2 * s, 8.6 * s), (0.8 * s, 8.6 * s)]
    d.line(points + points[:2], fill=255, width=int(1.4 * s), joint="curve")


def _square(d, s):
    d.rectangle([(1.3 * s, 1.3 * s), (8.7 * s, 8.7 * s)], outline=255, width=int(1.4 * s))


def _arrow(angle):
    def paint(d, s):
        c = 4.5 * s
        points = []
        for x, y in ((0, -3.4), (3.6, 2.4), (-3.6, 2.4)):
            a = math.radians(angle)
            points.append((c + (x * math.cos(a) - y * math.sin(a)) * s,
                           c + (x * math.sin(a) + y * math.cos(a)) * s))
        d.polygon(points, fill=255)
    return paint


def _heart(d, s):
    d.ellipse([(0.3 * s, 0.4 * s), (5.0 * s, 5.0 * s)], fill=255)
    d.ellipse([(4.0 * s, 0.4 * s), (8.7 * s, 5.0 * s)], fill=255)
    d.polygon([(0.75 * s, 3.9 * s), (8.25 * s, 3.9 * s), (4.5 * s, 8.4 * s)], fill=255)


def _speaker(d, s):
    d.polygon([(0.6 * s, 3.2 * s), (2.6 * s, 3.2 * s), (5.2 * s, 0.9 * s), (5.2 * s, 8.1 * s),
               (2.6 * s, 5.8 * s), (0.6 * s, 5.8 * s)], fill=255)
    d.arc([(3.4 * s, 1.6 * s), (9.2 * s, 7.4 * s)], -50, 50, fill=255, width=int(1.1 * s))


def _dot(d, s):
    d.ellipse([(0.5 * s, 0.5 * s), (5.5 * s, 5.5 * s)], fill=255)


def _caret(d, s):
    d.rectangle([(0, 0), (1 * s, 11 * s)], fill=255)


# the order is the order of RS_SIGN_* in rsui.h
SIGNS = [
    ("cross", 10, 10, _cross),
    ("circle", 10, 10, _circle),
    ("triangle", 10, 10, _triangle),
    ("square", 10, 10, _square),
    ("up", 9, 9, _arrow(0)),
    ("left", 9, 9, _arrow(-90)),
    ("down", 9, 9, _arrow(180)),
    ("right", 9, 9, _arrow(90)),
    ("heart", 9, 9, _heart),
    ("speaker", 10, 9, _speaker),
    ("dot", 6, 6, _dot),
]


# ---- corners ---------------------------------------------------------------------------------

def corner(radius):
    """How much of each pixel of a panel's top left corner the panel covers, row after row."""
    fine = 16
    cover = []
    for j in range(radius):
        for i in range(radius):
            hit = 0
            for sy in range(fine):
                for sx in range(fine):
                    dx = radius - (i + (sx + 0.5) / fine)
                    dy = radius - (j + (sy + 0.5) / fine)
                    hit += dx * dx + dy * dy <= radius * radius
            cover.append(steps(round(hit * 255 / (fine * fine))))
    return bytes(cover)


# ---- writing ---------------------------------------------------------------------------------

def pack(rows):
    """Coverage, four bits a pixel, row after row; a glyph starts on a byte."""
    flat = [v for row in rows for v in row]
    if len(flat) % 2:
        flat.append(0)
    return bytes((flat[i] << 4) | flat[i + 1] for i in range(0, len(flat), 2))


def c_bytes(data, indent="\t"):
    lines = []
    for i in range(0, len(data), 20):
        lines.append(indent + ",".join(str(b) for b in data[i:i + 20]) + ",")
    return "\n".join(lines)


def table(name, line, rise, first, glyphs):
    bits = bytearray()
    rows = []
    for (w, h, dx, dy, adv, pixels) in glyphs:
        rows.append(f"\t{{{len(bits)},{w},{h},{dx},{dy},{adv}}},")
        bits += pack(pixels)
    assert len(bits) < 65536
    text = [f"static const unsigned char {name}_bits[] = {{", c_bytes(bits), "};",
            f"static const RsGlyph {name}_glyphs[] = {{", *rows, "};",
            f"const RsFont rs_{name} = {{{line}, {rise}, {first}, {len(glyphs)}, {name}_glyphs, {name}_bits}};",
            ""]
    return "\n".join(text), len(bits) + 8 * len(glyphs)


def tile_pixels():
    """Raven Suite's tile, the hub's icon made small: red, green, blue, cover for each pixel."""
    icon = Image.open(ROOT / "tools" / "raven-suite-tile.png").convert("RGBA")
    return icon.resize((TILE, TILE), Image.LANCZOS).tobytes()


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--fonts", type=Path, default=DEFAULT_FONTS)
    parser.add_argument("--preview", type=Path)
    args = parser.parse_args()
    missing = [f for (_, f, _) in FACES if not (args.fonts / f).is_file()]
    if missing:
        sys.exit(f"{args.fonts} has no {missing[0]}: give the folder of ReaderSans with --fonts")

    out = ["// Made by tools/make_hud_font.py: do not edit. The lettering, the symbols and the tile of",
           "// Raven Suite's in-game menu, as pictures of how much of each pixel is covered (four bits",
           "// a pixel, row after row).",
           "//",
           "// The lettering is Atkinson Hyperlegible Next, Copyright 2020 Braille Institute of America,",
           "// Inc., under the SIL Open Font License 1.1 (raven/OFL.txt). The rest is Raven Suite's.",
           "",
           '#include "rsui.h"',
           ""]
    total = 0
    faces = {}
    for name, file, size in FACES:
        line, rise, glyphs = face(args.fonts / file, size)
        faces[name] = (line, rise, glyphs)
        text, used = table(f"font_{name}", line, rise, FIRST, glyphs)
        out.append(f"// {file}, {size} px: a line is {line} px")
        out.append(text)
        total += used
    signs = [symbol(w, h, paint) for (_, w, h, paint) in SIGNS]
    text, used = table("signs", max(h for (_, _, h, _) in SIGNS), 0, 0, signs)
    out.append("// " + ", ".join(name for (name, _, _, _) in SIGNS))
    out.append(text)
    total += used
    tile = tile_pixels()
    assert len(tile) == TILE * TILE * 4
    out += [f"// Raven Suite's tile, {TILE} x {TILE}: red, green, blue and cover of each pixel",
            f"const unsigned char rs_tile[{TILE} * {TILE} * 4] = {{", c_bytes(tile), "};", ""]
    total += len(tile)
    out.append("// The corners of panels: how much of each pixel is covered, for every radius")
    for radius in range(1, MAX_RADIUS + 1):
        data = corner(radius)
        out += [f"static const unsigned char corner_{radius}[] = {{", c_bytes(data), "};"]
        total += len(data)
    out += [f"const unsigned char * const rs_corner[{MAX_RADIUS} + 1] = {{",
            "	0, " + ", ".join(f"corner_{r}" for r in range(1, MAX_RADIUS + 1)) + ",", "};", ""]
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text("\n".join(out), encoding="ascii", newline="\n")
    print(f"{OUT.relative_to(ROOT)}: {total} bytes of data")
    for name, (line, rise, _) in faces.items():
        print(f"  {name}: line {line}, rise {rise}")

    if args.preview:
        args.preview.parent.mkdir(parents=True, exist_ok=True)
        sheet = Image.new("L", (520, 40 * len(FACES) + 40), 0)
        y = 4
        sample = "Raven Suite  The quick brown fox, 0123456789 !?.,"
        for name, (line, rise, glyphs) in faces.items():
            x = 4
            for ch in sample:
                w, h, dx, dy, adv, rows = glyphs[ord(ch) - FIRST]
                for r, row in enumerate(rows):
                    for c, v in enumerate(row):
                        if v:
                            sheet.putpixel((x + dx + c, y + dy + r), v * 17)
                x += adv
            y += 40
        x = 4
        for (w, h, dx, dy, adv, rows) in signs:
            for r, row in enumerate(rows):
                for c, v in enumerate(row):
                    sheet.putpixel((x + c, y + r), v * 17)
            x += w + 6
        sheet.resize((sheet.width * 3, sheet.height * 3), Image.NEAREST).save(args.preview)


if __name__ == "__main__":
    main()
