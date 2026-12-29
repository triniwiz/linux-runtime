#!/usr/bin/env bash
# Cross-compiles Hermes (VM, Node-API and the js_* host API, one archive) from microsoft/hermes-windows
# into target/hermes/<arch>/ for engines/hermes/build.rs, with a hermesc for this machine.
#
#   HERMES_REV   hermes-windows commit (default: pinned in engines/hermes/common.sh)
#   HERMES_SRC   existing checkout to build instead of downloading
#   JOBS         parallel jobs (default: 6)
set -euo pipefail
cd "$(dirname "$0")/../.."
source harmonyos/scripts/env.sh
source engines/hermes/common.sh
# the revision and this build's patches: rebuilt when they change
STAMP="$HERMES_REV $(cat harmonyos/scripts/build-hermes.sh engines/hermes/common.sh engines/hermes/csrc/* | shasum -a 256 | cut -c1-16)"
WORK="$ROOT/target/hermes"
OUT="$WORK/$NS_ARCH"
JOBS="${JOBS:-6}"
LLVM="$OHOS_NDK_HOME/llvm/bin"
[ "$(cat "$OUT/REVISION" 2>/dev/null)" = "$STAMP" ] && exit 0
mkdir -p "$OUT"

hermes_source
# C++ header the SDK doesn't have, only used by Intl
perl -ni -e 'print unless /^#include <unicode\/uniset\.h>/' "$SRC/include/hermes/Platform/Unicode/icu.h"

FLAGS=(-G Ninja -DCMAKE_BUILD_TYPE=Release -DHERMES_ENABLE_DEBUGGER=ON -DHERMES_MEMORY_INSTRUMENTATION=OFF -DHERMES_ENABLE_INTL=OFF
    -DHERMES_ENABLE_TEST_SUITE=OFF -DHERMES_BUILD_APPLE_FRAMEWORK=OFF)
cmake -S "$SRC" -B "$WORK/host" "${FLAGS[@]}"
cmake --build "$WORK/host" --target hermesc -j "$JOBS"

BUILD="$WORK/build-$NS_ARCH"
case "$NS_ARCH" in aarch64) abi=arm64-v8a ;; *) abi="$NS_ARCH" ;; esac
# the system's libicu.so has ICU's C API
cmake -S "$SRC" -B "$BUILD" "${FLAGS[@]}" -DCMAKE_POSITION_INDEPENDENT_CODE=ON \
    -DCMAKE_TOOLCHAIN_FILE="$OHOS_NDK_HOME/build/cmake/ohos.toolchain.cmake" -DOHOS_ARCH="$abi" -DOHOS_STL=c++_static \
    -DIMPORT_HOST_COMPILERS="$WORK/host/ImportHostCompilers.cmake" -DICU_FOUND=1 -DICU_LIBRARIES=icu \
    -DBOOST_CONTEXT_ASSEMBLER=gas -DCMAKE_C_FLAGS="-ffile-prefix-map=$SRC=hermes" -DCMAKE_CXX_FLAGS="-ffile-prefix-map=$SRC=hermes"
cmake --build "$BUILD" --target hermes_ns -j "$JOBS"

hermes_archive "$LLVM/llvm-"
install -m 755 "$WORK/host/bin/hermesc" "$OUT/hermesc"
echo "$STAMP" > "$OUT/REVISION"
ls -la "$OUT"
