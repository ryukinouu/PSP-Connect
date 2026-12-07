#!/bin/bash
# Builds the bundled aemu_postoffice server (relay + lobby) for Windows with MinGW.
# Runs inside the pspconnect-rust container with the repo at /work; output: $1 (a directory).
set -e
OUT=${1:?output directory}
cd /work/pc/server/aemu_postoffice/server_cpp
SRC="log native_socket_windows session server semaphore main enet enet_impl ../adhocctl/server_cpp/log common ../adhocctl/server_cpp/client ../adhocctl/server_cpp/server ../adhocctl/server_cpp/snapshot file_util ../adhocctl/server_cpp/game_db ../adhocctl/server_cpp/banlist ../adhocctl/server_cpp/social_filter config snapshot http_status_server"
OBJ=/tmp/aemu_postoffice_obj
mkdir -p "$OBJ" "$OUT"
built=""
for f in $SRC; do
  o="$OBJ/$(echo "$f" | tr '/.' '__').o"
  x86_64-w64-mingw32-g++-posix -O2 --std=c++20 -Wall -Wno-unused -Wno-deprecated-enum-enum-conversion -c "$f.cpp" -o "$o"
  built="$built $o"
done
x86_64-w64-mingw32-g++-posix -static -s $built -lws2_32 -lwinmm -o "$OUT/aemu_postoffice.exe"
cp config.json game_db.json banlist.json social_filter.json "$OUT/"
rm -rf "$OUT/http_assets" && cp -r http_assets "$OUT/"
