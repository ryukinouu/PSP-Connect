#!/bin/bash
# Builds the PSP parts of PSP-Connect. Runs inside the pspconnect-psp container with the repo at /src.
set -e
cp /src/psp/aemu/procfw_sdk_prebuilt/include/* /usr/local/pspdev/psp/sdk/include/
cp /src/psp/aemu/procfw_sdk_prebuilt/lib/* /usr/local/pspdev/psp/sdk/lib/
for d in usblink usbtest; do
  echo "== psp/$d"
  make -C "/src/psp/$d" clean >/dev/null
  make -C "/src/psp/$d"
done
