#!/bin/bash
# Builds libffi into target/libffi/<arch>: its configure doesn't know the ohos triple that
# libffi-sys passes. Run through env.sh, which sets the compiler.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
ARCH="${1:-aarch64}"
VERSION="$(grep -A1 '^name = "libffi-sys"$' "$ROOT/Cargo.lock" | sed -n 's/^version = "\(.*\)"/\1/p')"
OUT="$ROOT/target/libffi/$ARCH"
if [ "$(cat "$OUT/version" 2>/dev/null)" = "$VERSION" ]; then exit 0; fi

env -u CARGO_BUILD_TARGET cargo fetch --quiet --manifest-path "$ROOT/Cargo.toml"
SRC="$(ls -d "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/libffi-sys-"$VERSION"/libffi | head -1)"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
cp -R "$SRC/." "$WORK"
chmod -R u+w "$WORK"
BIN="$OHOS_NDK_HOME/llvm/bin"
echo "Building libffi for $ARCH"
(
    cd "$WORK"
    ./configure --host="$ARCH-unknown-linux-musl" --prefix="$OUT" --libdir="$OUT/lib" \
        --with-pic --disable-shared --disable-docs --disable-multi-os-directory \
        CC="$BIN/$ARCH-unknown-linux-ohos-clang" AR="$BIN/llvm-ar" RANLIB="$BIN/llvm-ranlib" CFLAGS="-O2 -fPIC"
    make -j8 install
) > "$ROOT/target/libffi-$ARCH.log" 2>&1 || { tail -20 "$ROOT/target/libffi-$ARCH.log"; exit 1; }
echo "$VERSION" > "$OUT/version"
