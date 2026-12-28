#!/bin/bash
# Downloads V8 for musl, HarmonyOS's libc, into target/v8/<arch>.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
ARCH="${1:-aarch64}"
VERSION="$(grep -A1 '^name = "v8"$' "$ROOT/Cargo.lock" | sed -n 's/^version = "\(.*\)"/\1/p')"
OUT="$ROOT/target/v8/$ARCH"
if [ "$(cat "$OUT/version" 2>/dev/null)" = "$VERSION" ]; then exit 0; fi

mkdir -p "$OUT"
URL="https://github.com/denoland/rusty_v8/releases/download/v$VERSION"
echo "Fetching V8 $VERSION for $ARCH"
curl -fsSL "$URL/librusty_v8_release_$ARCH-unknown-linux-musl.a.gz" | gunzip > "$OUT/librusty_v8.a"
curl -fsSL "$URL/src_binding_release_$ARCH-unknown-linux-musl.rs" -o "$OUT/src_binding.rs"
echo "$VERSION" > "$OUT/version"
