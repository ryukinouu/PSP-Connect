#!/usr/bin/env python3
"""Runs the in-game menu's GE test (psp/hudtest) in PPSSPP and checks what it drew.

    python tools/hud_ppsspp.py --ppsspp C:/path/to/ppsspp_win

The test app draws a small 3D "game" and has the menu's own code draw on its pictures, in
each of the PSP's four pixel formats (see psp/hudtest/main.c). Here its pictures are turned
into PNG (out/hud-ppsspp) and compared: the game's picture after the menu was open has to be
the same as before, to the last pixel.

PPSSPP has to draw with its software renderer for this, since the menu reads and writes the
picture in memory. That is set in PPSSPP's settings file for the run and put back after it,
along with anything else PPSSPP wrote there meanwhile. The test's folder on PPSSPP's memory
stick (PSP/GAME/PSPConnectHudTest) is removed afterwards.

Build the test first (in the PSP build container):  make -C psp/hudtest
"""

import argparse
import shutil
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "tools" / "hud_preview"))
from to_png import png  # noqa: E402

EXECUTABLES = ("PPSSPPWindows64.exe", "PPSSPPWindows.exe", "PPSSPPSDL", "ppsspp")
FOLDER = "PSPConnectHudTest"
STRIDE, WIDTH, HEIGHT = 512, 480, 272
FORMATS = ("565", "5551", "4444", "8888")
SHOTS = ("before", "menu", "after", "notice", "later")


def colours(fmt, raw):
    """The picture as RGB bytes, without what lies beside the colours."""
    out = bytearray()
    if fmt == "8888":
        for y in range(HEIGHT):
            row = raw[y * STRIDE * 4:(y * STRIDE + WIDTH) * 4]
            for x in range(0, WIDTH * 4, 4):
                out += row[x:x + 3]
        return bytes(out)
    for y in range(HEIGHT):
        row = raw[y * STRIDE * 2:(y * STRIDE + WIDTH) * 2]
        for x in range(0, WIDTH * 2, 2):
            v = row[x] | (row[x + 1] << 8)
            if fmt == "565":
                r, g, b = v & 31, (v >> 5) & 63, (v >> 11) & 31
                out += bytes(((r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2)))
            elif fmt == "5551":
                r, g, b = v & 31, (v >> 5) & 31, (v >> 10) & 31
                out += bytes(((r << 3) | (r >> 2), (g << 3) | (g >> 2), (b << 3) | (b >> 2)))
            else:
                out += bytes(((v & 15) * 17, ((v >> 4) & 15) * 17, ((v >> 8) & 15) * 17))
    return bytes(out)


def differing(a, b):
    return sum(1 for i in range(0, len(a), 3) if a[i:i + 3] != b[i:i + 3])


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--ppsspp", type=Path, required=True, help="folder with the PPSSPP executable and memstick/")
    parser.add_argument("--out", type=Path, default=ROOT / "out" / "hud-ppsspp")
    parser.add_argument("--timeout", type=float, default=180.0)
    args = parser.parse_args()

    eboot = ROOT / "psp" / "hudtest" / "EBOOT.PBP"
    if not eboot.is_file():
        raise SystemExit("psp/hudtest/EBOOT.PBP not found: build the test first (make -C psp/hudtest)")
    exe = next((args.ppsspp / name for name in EXECUTABLES if (args.ppsspp / name).is_file()), None)
    if exe is None:
        raise SystemExit(f"No PPSSPP executable found in {args.ppsspp}")
    settings = args.ppsspp / "memstick" / "PSP" / "SYSTEM" / "ppsspp.ini"
    if not settings.is_file():
        raise SystemExit(f"PPSSPP's settings were not found at {settings}")

    app = args.ppsspp / "memstick" / "PSP" / "GAME" / FOLDER
    shutil.rmtree(app, ignore_errors=True)
    app.mkdir(parents=True)
    shutil.copy2(eboot, app / "EBOOT.PBP")

    kept = settings.read_bytes()
    text = kept.decode("utf-8", errors="surrogateescape")
    if "SoftwareRenderer = False" in text:
        text = text.replace("SoftwareRenderer = False", "SoftwareRenderer = True")
    elif "SoftwareRenderer = True" not in text:
        text = text.replace("[Graphics]", "[Graphics]\nSoftwareRenderer = True", 1)
    process = None
    done = app / "shots" / "done.txt"
    try:
        settings.write_bytes(text.encode("utf-8", errors="surrogateescape"))
        process = subprocess.Popen([str(exe), str(app / "EBOOT.PBP")], cwd=str(args.ppsspp))
        deadline = time.monotonic() + args.timeout
        while not done.exists():
            if process.poll() is not None:
                print(f"PPSSPP exited early with code {process.returncode}")
                break
            if time.monotonic() > deadline:
                print(f"timed out after {args.timeout:.0f} s")
                break
            time.sleep(0.5)
        time.sleep(0.5)
    finally:
        if process is not None and process.poll() is None:
            process.terminate()
            try:
                process.wait(10)
            except subprocess.TimeoutExpired:
                process.kill()
        time.sleep(0.5)
        settings.write_bytes(kept)

    ok = done.exists()
    args.out.mkdir(parents=True, exist_ok=True)
    for fmt in FORMATS:
        pictures = {}
        for shot in SHOTS:
            raw = app / "shots" / f"{fmt}-{shot}.raw"
            if not raw.is_file():
                print(f"{fmt}: no picture '{shot}'")
                ok = False
                continue
            pictures[shot] = colours(fmt, raw.read_bytes())
            (args.out / f"{fmt}-{shot}.png").write_bytes(png(WIDTH, HEIGHT, pictures[shot]))
        if len(pictures) != len(SHOTS):
            continue
        after = differing(pictures["before"], pictures["after"])
        later = differing(pictures["before"], pictures["later"])
        menu = differing(pictures["before"], pictures["menu"])
        notice = differing(pictures["before"], pictures["notice"])
        fine = after == 0 and later == 0 and menu > 100000 and 3000 < notice < 12000
        ok = ok and fine
        print(f"{fmt:5} the menu changed {menu} pixels, the notice {notice}; "
              f"after the menu {after} differ from before, after the notice {later}: {'ok' if fine else 'NOT ok'}")

    shutil.rmtree(app, ignore_errors=True)
    print(f"pictures in {args.out}")
    print("all as expected" if ok else "FAILED")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
