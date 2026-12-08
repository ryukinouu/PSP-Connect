#!/bin/bash
# Builds PSP-Connect's in-game menu for a PC, draws every screen of it and checks how it draws
# (see preview.c). Runs in a container with gcc and bash, the repository at /src:
#
#   docker run --rm -v "<repository>:/src" <image with gcc> bash /src/tools/hud_preview/run.sh
#
# The pictures go to out/hud-preview as PPM; tools/hud_preview/to_png.py makes PNG of them.
set -e
OUT=${1:-/src/out/hud-preview}
A=/src/psp/aemu/atpro
mkdir -p "$OUT"
rm -f "$OUT"/*.ppm "$OUT"/*.png
gcc -std=gnu99 -O1 -g -Wall -Wno-unused-function -fsanitize=undefined -fno-sanitize-recover=undefined \
    -DPSPCONNECT=1 -DRS_TEST=1 -I/src/tools/hud_preview/stubs -I"$A" \
    /src/tools/hud_preview/preview.c "$A/hud.c" "$A/draw.c" "$A/raven/rsui.c" "$A/raven/rsfont.c" \
    -lm -o /tmp/hud_preview
/tmp/hud_preview "$OUT"
