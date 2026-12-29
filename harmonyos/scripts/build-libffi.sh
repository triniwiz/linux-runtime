#!/bin/bash
# Builds libffi into target/libffi/<arch>: its configure doesn't know the ohos triple that
# libffi-sys passes, and the version in there returns a struct of one long double wrongly on x86_64.
# Run through env.sh, which sets the compiler.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
ARCH="${1:-aarch64}"
VERSION=3.8.3
SHA256=ec4eced49619165c5a18a66b00a0a501250e74eb1b0e7b6547c8beabf95a98e2
OUT="$ROOT/target/libffi/$ARCH"
if [ "$(cat "$OUT/version" 2>/dev/null)" = "$VERSION" ]; then exit 0; fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
curl -fsSL -o "$WORK/libffi.tar.gz" "https://github.com/libffi/libffi/releases/download/v$VERSION/libffi-$VERSION.tar.gz"
echo "$SHA256  $WORK/libffi.tar.gz" | shasum -a 256 -c - >/dev/null
tar xzf "$WORK/libffi.tar.gz" -C "$WORK"
BIN="$OHOS_NDK_HOME/llvm/bin"
echo "Building libffi for $ARCH"
(
    cd "$WORK/libffi-$VERSION"
    ./configure --host="$ARCH-unknown-linux-musl" --prefix="$OUT" --libdir="$OUT/lib" \
        --with-pic --disable-shared --disable-docs --disable-multi-os-directory \
        CC="$BIN/$ARCH-unknown-linux-ohos-clang" AR="$BIN/llvm-ar" RANLIB="$BIN/llvm-ranlib" CFLAGS="-O2 -fPIC"
    make -j8 install
) > "$ROOT/target/libffi-$ARCH.log" 2>&1 || { tail -20 "$ROOT/target/libffi-$ARCH.log"; exit 1; }
echo "$VERSION" > "$OUT/version"
