#!/usr/bin/env bash
# Builds libnativescript.so into target/library/<engine>/, stripped.
# Usage: harmonyos/scripts/build-library.sh [v8|v8-napi|quickjs|hermes|jsvm]
set -euo pipefail
cd "$(dirname "$0")/../.."
engine="${1:-v8}"
source harmonyos/scripts/env.sh
[ "$engine" != hermes ] || harmonyos/scripts/build-hermes.sh
cargo build --release -p nativescript --no-default-features --features "$engine"
mkdir -p "target/library/$engine"
"$OHOS_NDK_HOME/llvm/bin/llvm-strip" --strip-unneeded -o "target/library/$engine/libnativescript.so" "target/$NS_TARGET/release/libnativescript.so"
