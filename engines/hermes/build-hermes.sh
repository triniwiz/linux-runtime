#!/bin/bash
# Builds libhermes.a (Hermes + Node-API + js_* host API, one archive) and
# hermesc from microsoft/hermes-windows into vendor/<arch>/ for build.rs.
#
#   HERMES_REV   hermes-windows commit (default: pinned in common.sh)
#   HERMES_SRC   existing checkout to build instead of downloading
#   JOBS         parallel jobs (default: nproc)
#   ICU_ROOT     a static ICU install to link instead of the system one; its archives go beside
#                libhermes.a so the runtime doesn't depend on the build distro's ICU soname
set -euo pipefail
cd "$(dirname "$0")"
HERE="$PWD"
source ./common.sh
# the revision and this build's patches: vendor/<arch>/REVISION, rebuilt when it changes
STAMP="$HERMES_REV $(cat "$HERE/$(basename "$0")" common.sh csrc/* | sha256sum | cut -c1-16)"
if [ "${1:-}" = --stamp ]; then
    echo "$STAMP"
    exit 0
fi
ARCH="$(uname -m)"
WORK="${WORK:-$HERE/target-hermes}"
OUT="$HERE/vendor/$ARCH"
JOBS="${JOBS:-$(nproc)}"
ICU_ARGS=()
[ -n "${ICU_ROOT:-}" ] && ICU_ARGS=(-DHERMES_USE_STATIC_ICU=ON)
mkdir -p "$WORK" "$OUT"

hermes_source

BUILD="$WORK/build-$ARCH"
# PIC: ns-linux is PIE, and not every toolchain (manylinux's gcc-toolset) defaults to it
cmake -S "$SRC" -B "$BUILD" -DCMAKE_BUILD_TYPE=Release -DCMAKE_POSITION_INDEPENDENT_CODE=ON \
    -DHERMES_ENABLE_DEBUGGER=ON -DHERMES_MEMORY_INSTRUMENTATION=OFF -DHERMES_ENABLE_INTL=OFF \
    -DHERMES_ENABLE_TEST_SUITE=OFF -DHERMES_BUILD_APPLE_FRAMEWORK=OFF "${ICU_ARGS[@]}"
cmake --build "$BUILD" --target hermes_ns hermesc -j "$JOBS"

hermes_archive ""
install -m 755 "$BUILD/bin/hermesc" "$OUT/hermesc"
rm -f "$OUT"/libicu*.a
[ -n "${ICU_ROOT:-}" ] && cp "$ICU_ROOT"/lib/libicu{i18n,uc,data}.a "$OUT/"
strip "$OUT/hermesc"
echo "$STAMP" > "$OUT/REVISION"
ls -la "$OUT"
