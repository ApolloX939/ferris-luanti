#!/bin/sh
# Prints known-answer vectors from Luanti's own SRP implementation.
#
# Downloads src/util/srp.cpp and srp.h from the Luanti release tag (they are
# not stored in this repository), compiles them unmodified with the stand-in
# headers in shim/ and harness.cpp inside a throwaway Debian container, and
# runs the result. Needs Docker and curl.
#
#   LUANTI_TAG=5.18.0 ./run.sh > vectors.txt
#   python3 to_rust.py work/srp.cpp vectors.txt <ferris-luanti-session>/src/srp
set -eu
TAG="${LUANTI_TAG:-5.18.0}"
here="$(cd "$(dirname "$0")" && pwd)"
work="$here/work"
mkdir -p "$work"
cp -r "$here/shim" "$here/harness.cpp" "$work/"
for f in srp.cpp srp.h; do
    curl -sSfL "https://raw.githubusercontent.com/luanti-org/luanti/$TAG/src/util/$f" -o "$work/$f"
done
MSYS_NO_PATHCONV=1 docker run --rm -v "$work:/work" -w /work debian:trixie-slim sh -c '
    apt-get update -qq >/dev/null 2>&1 &&
    apt-get install -y -qq g++ libgmp-dev libssl-dev >/dev/null 2>&1 &&
    g++ -O2 -std=c++17 -Ishim -I. -Wno-deprecated-declarations \
        srp.cpp harness.cpp -lgmp -lcrypto -o harness &&
    ./harness'
