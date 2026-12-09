#!/bin/bash
# Builds libnativescript_icu.so, the content of @nativescript/linux-icu: ICU's common data
# (icudtl.dat from the icudtl crate, the ICU 77 drop-in for deno_core_icudata, with current
# IANA time zones) in a data-only shared library (icu/icu.S). The V8 runtimes load it from the
# app's lib/ at startup; see core/src/icu.rs.
#
# Usage: scripts/build-icu.sh [out dir, default target/icu] [x64|arm64 ...]   default: the host's
#   -> <out>/<arch>/libnativescript_icu.so
# On Linux the host's architecture builds with cc. Anything else (another architecture, or a
# macOS host) needs clang, which assembles ELF for any target, and ld.lld or rustup's rust-lld.
# No libc is linked, so no sysroot is needed.
set -euo pipefail
cd "$(dirname "$0")/.."
OUT="${1:-target/icu}"
[ $# -gt 0 ] && shift
case "$(uname -m)" in
    x86_64) HOST=x64 ;;
    aarch64 | arm64) HOST=arm64 ;;
    *) echo "unsupported architecture $(uname -m)" >&2; exit 1 ;;
esac
ARCHES=("$@")
[ ${#ARCHES[@]} -gt 0 ] || ARCHES=("$HOST")

# The data ships in the icudtl crate (a workspace dependency, so its version is locked; it is
# only reachable through the embed-icu feature, so metadata needs that on).
CRATE="$(cargo metadata --format-version 1 --features nativescript-runtime/embed-icu | python3 -c '
import json, os, sys
pkg = next(p for p in json.load(sys.stdin)["packages"] if p["name"] == "icudtl")
print(os.path.dirname(pkg["manifest_path"]))')"
DAT="$CRATE/src/icudtl.dat"
[ -f "$DAT" ] || { echo "no icudtl.dat in $CRATE" >&2; exit 1; }
# ICU names its common data icudt<major>l (l: little endian, like x64 and arm64)
MAJOR="$(LC_ALL=C grep -a -o -m1 'icudt[0-9]*l' "$DAT" | awk 'NR == 1 { gsub(/[^0-9]/, ""); print }')"
[ -n "$MAJOR" ] || { echo "can't read the ICU version of $DAT" >&2; exit 1; }

# a linker for cross builds: ld.lld, else the rust-lld that ships with rustup
lld() {
    if command -v ld.lld >/dev/null; then
        ld.lld "$@"
    else
        "$(rustc --print sysroot)/lib/rustlib/$(rustc -vV | sed -n 's/^host: //p')/bin/rust-lld" -flavor gnu "$@"
    fi
}
LDFLAGS=(-soname libnativescript_icu.so -z noexecstack --build-id)
DEFINES=("-DICUDTL=\"$DAT\"" "-DICU_MAJOR=$MAJOR")
READELF="$(command -v readelf || command -v llvm-readelf || true)"

for arch in "${ARCHES[@]}"; do
    case $arch in
        x64) triple=x86_64-linux-gnu ;;
        arm64) triple=aarch64-linux-gnu ;;
        *) echo "unknown architecture $arch, expected x64 or arm64" >&2; exit 1 ;;
    esac
    mkdir -p "$OUT/$arch"
    lib="$OUT/$arch/libnativescript_icu.so"
    if [ "$(uname -s)" = Linux ] && [ "$arch" = "$HOST" ]; then
        cc -shared -nostdlib "${DEFINES[@]}" -Wl,-soname,libnativescript_icu.so -Wl,-z,noexecstack \
            -Wl,--build-id -o "$lib" icu/icu.S
    else
        clang "--target=$triple" "${DEFINES[@]}" -c -o "$OUT/$arch/icu.o" icu/icu.S
        lld -shared "${LDFLAGS[@]}" -o "$lib" "$OUT/$arch/icu.o"
        rm "$OUT/$arch/icu.o"
    fi
    if [ -n "$READELF" ]; then
        syms="$("$READELF" -W --dyn-syms "$lib")"
        for sym in nativescript_icu_data nativescript_icu_size nativescript_icu_version; do
            grep -q " $sym\$" <<<"$syms" || { echo "$lib doesn't export $sym" >&2; exit 1; }
        done
    fi
    echo "built $lib (ICU $MAJOR, $(du -h "$lib" | cut -f1))"
done
