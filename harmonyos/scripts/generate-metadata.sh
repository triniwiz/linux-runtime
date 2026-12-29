#!/bin/bash
# HarmonyOS SDK metadata and typings -> target/metadata/<arch>/{metadata.bin,typings}
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
ARCH="${1:-aarch64}"
SDK="${OHOS_SDK_HOME:-/Applications/DevEco-Studio.app/Contents/sdk/default}"
MDG="${NS_METADATA_GENERATOR:-$ROOT/metadata-generator/build/bin/metadata-generator}"
OUT="$ROOT/target/metadata/$ARCH"

rm -rf "$OUT"
mkdir -p "$OUT"
python3 "$ROOT/metadata-generator/ohos/gen-sdk.py" --sdk "$SDK" --arch "$ARCH" --out "$OUT/sdk"
CLANG_ARGS=()
while IFS= read -r line; do CLANG_ARGS+=("$line"); done < "$OUT/sdk/clang-args.txt"

# clang finds its builtin headers relative to the executable
cd "$(dirname "$MDG")"
"$MDG" -verbose \
    -input-umbrella "$OUT/sdk/umbrella.h" \
    -output-bin "$OUT/metadata.bin" \
    -output-typescript "$OUT/typings" \
    Xclang -fmodule-map-file="$OUT/sdk/module.modulemap" "${CLANG_ARGS[@]}" \
    > "$OUT/generator.log" 2>&1 || { tail -20 "$OUT/generator.log"; exit 1; }
grep -E '^(Result|Macros):|^Done' "$OUT/generator.log"
