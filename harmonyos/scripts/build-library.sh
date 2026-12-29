#!/usr/bin/env bash
# Builds libnativescript.so into target/library/<engine>/, stripped; x86_64's into its x86_64 folder.
# Usage: harmonyos/scripts/build-library.sh [v8|v8-napi|quickjs|hermes|jsvm]
set -euo pipefail
cd "$(dirname "$0")/../.."
engine="${1:-v8}"
source harmonyos/scripts/env.sh
[ "$engine" != hermes ] || harmonyos/scripts/build-hermes.sh
cargo build --release -p nativescript --no-default-features --features "$engine"
out="target/library/$engine"
[ "$NS_ARCH" = aarch64 ] || out="$out/$NS_ARCH"
mkdir -p "$out"
"$OHOS_NDK_HOME/llvm/bin/llvm-strip" --strip-unneeded -o "$out/libnativescript.so" "target/$NS_TARGET/release/libnativescript.so"
