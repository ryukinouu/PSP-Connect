#!/bin/bash
# Builds the bundled aemu_postoffice server (relay + lobby) for the system this runs on:
#   Linux: with g++, the C++ library linked in, so the program asks the system for glibc only
#   macOS: with clang++, one program for Apple silicon and Intel (macOS 10.15 or newer)
# Output: $1 (a directory): out/server-linux or out/server-macos at the repository root, which
# pc/app/build.rs builds into the PC programs. Windows has build-windows.sh.
set -e
OUT=${1:?output directory}
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"
cd "$(dirname "$0")/aemu_postoffice/server_cpp"
SRC="log native_socket_linux session server semaphore main enet enet_impl ../adhocctl/server_cpp/log common ../adhocctl/server_cpp/client ../adhocctl/server_cpp/server ../adhocctl/server_cpp/snapshot file_util ../adhocctl/server_cpp/game_db ../adhocctl/server_cpp/banlist ../adhocctl/server_cpp/social_filter config snapshot http_status_server"
OBJ="$(mktemp -d)"
trap 'rm -rf "$OBJ"' EXIT
if [ "$(uname -s)" = Darwin ]; then
  CXX=${CXX:-clang++}
  # The compiler does not say __unix__ on a Mac; the server's code for Linux (signals, the limit
  # on open files) is right there too (native_socket_linux.cpp has what differs).
  FLAGS="-arch arm64 -arch x86_64 -mmacosx-version-min=10.15 -D__unix__=1"
  LINK=""
else
  CXX=${CXX:-g++}
  FLAGS="-Wno-deprecated-enum-enum-conversion"
  LINK="-static-libstdc++ -static-libgcc -pthread -s"
fi
built=""
for f in $SRC; do
  o="$OBJ/$(echo "$f" | tr '/.' '__').o"
  # shellcheck disable=SC2086 # the flags are several words
  $CXX -O2 --std=c++20 -Wall -Wno-unused $FLAGS -c "$f.cpp" -o "$o"
  built="$built $o"
done
# shellcheck disable=SC2086
$CXX $FLAGS $built $LINK -o "$OUT/aemu_postoffice"
if [ "$(uname -s)" = Darwin ]; then
  strip "$OUT/aemu_postoffice"
  # An Apple silicon Mac runs no program without a signature. The linker gave it an ad hoc one,
  # which strip's change to the file may have broken: sign it that way again.
  codesign --force --sign - "$OUT/aemu_postoffice"
fi
cp config.json game_db.json banlist.json social_filter.json "$OUT/"
rm -rf "$OUT/http_assets" && cp -r http_assets "$OUT/"
