#!/bin/bash
# Builds the PSP parts of PSP-Connect. Runs inside the pspconnect-psp container with the repo at /src.
#
#   psp/usblink, psp/usbtest   built in place
#   psp/hudtest                the in-game menu's test for PPSSPP (tools/hud_ppsspp.py), built in place
#   the in-game menu           also built for this PC, drawn and checked (tools/hud_preview);
#                              its pictures go to /src/out/hud-preview
#   psp/aemu (PSP-Connect build: online over USB)
#                              built in a copy under /tmp; the memory stick files go to
#                              /src/out/memstick (kd/ and SEPLUGINS/, as on the memory stick)
set -e
cp /src/psp/aemu/procfw_sdk_prebuilt/include/* /usr/local/pspdev/psp/sdk/include/
cp /src/psp/aemu/procfw_sdk_prebuilt/lib/* /usr/local/pspdev/psp/sdk/lib/
for d in usblink usbtest; do
  echo "== psp/$d"
  make -C "/src/psp/$d" clean >/dev/null
  make -C "/src/psp/$d"
done

echo "== the in-game menu, drawn on this PC"
# Every screen is drawn and checked (tools/hud_preview/preview.c); only the verdict is shown.
if ! bash /src/tools/hud_preview/run.sh >/tmp/hud-preview.log 2>&1; then
  cat /tmp/hud-preview.log
  echo "the in-game menu's checks failed"
  exit 1
fi
tail -n 1 /tmp/hud-preview.log
echo "== psp/hudtest"
make -C /src/psp/hudtest clean >/dev/null
# hud.c is aemu's, with its old warnings: show only errors.
if ! make -C /src/psp/hudtest >/tmp/hudtest-build.log 2>&1; then
  grep -E 'error|Error|undefined reference' /tmp/hudtest-build.log | head -40
  echo "hudtest build failed"
  exit 1
fi

# AEMU_LOG (build.ps1 -PspLog): what aemu writes to ms0:/atpro.log while a game runs.
#   release  nothing (the default: each log line is a memory stick write, which slows games)
#   debug    module loading, lobby and errors: a few lines a second
#   trace    also every ad hoc call: for diagnosis only, games run much slower
AEMU_LOG=${AEMU_LOG:-release}
case "$AEMU_LOG" in
  release) AEMU_FLAGS="RELEASE=1" ;;
  debug)   AEMU_FLAGS="" ;;
  trace)   AEMU_FLAGS="TRACE=1" ;;
  *) echo "AEMU_LOG must be release, debug or trace, not $AEMU_LOG"; exit 1 ;;
esac
echo "== psp/aemu (PSP-Connect build, $AEMU_LOG)"
rm -rf /tmp/psp && mkdir -p /tmp/psp
cp -r /src/psp/aemu /src/psp/usblink /tmp/psp/
cd /tmp/psp/aemu
# aemu has many old warnings: show only errors, and the full log if the build fails.
if ! make CONFIG_660=1 PSPCONNECT=1 $AEMU_FLAGS >/tmp/aemu-build.log 2>&1; then
  grep -E 'error|Error|undefined reference' /tmp/aemu-build.log | head -40
  echo "aemu build failed; the log is /tmp/aemu-build.log in the container"
  exit 1
fi
(cd aemu_postoffice/client && bash build_psp_usb.sh >/tmp/postoffice-build.log 2>&1) || {
  grep -E 'error|Error' /tmp/postoffice-build.log | head -40
  echo "aemu_postoffice build failed"
  exit 1
}

OUT=/src/out/memstick
rm -rf "$OUT"
mkdir -p "$OUT/kd" "$OUT/SEPLUGINS"
for m in memab pspnet_adhoc pspnet_adhoc_auth pspnet_adhoc_matching pspnet_adhocctl pspnet_shims; do
  cp "dist/kd/$m.prx" "$OUT/kd/"
done
cp aemu_postoffice/client/aemu_postoffice.prx "$OUT/kd/"
cp /src/psp/usblink/usblink.prx "$OUT/kd/"
cp dist/seplugins/atpro.prx "$OUT/SEPLUGINS/"
ls -l "$OUT/kd" "$OUT/SEPLUGINS"
