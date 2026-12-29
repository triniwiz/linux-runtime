#!/usr/bin/env bash
# Builds an unsigned HAP of a project made from template/. NS_ENGINE picks the engine, see build-library.sh.
# Usage: harmonyos/scripts/build-hap.sh [project] [debug|release]
set -euo pipefail
cd "$(dirname "$0")/../.."
project="${1:-harmonyos/template}" mode="${2:-debug}"
deveco="${DEVECO_HOME:-/Applications/DevEco-Studio.app/Contents}"
source harmonyos/scripts/env.sh
engine="${NS_ENGINE:-v8}"
harmonyos/scripts/build-library.sh "$engine"

libs="$project/entry/libs/arm64-v8a"
mkdir -p "$libs"
cp "target/library/$engine/libnativescript.so" "$libs/"
[ -f target/icu/arm64/libnativescript_icu.so ] || scripts/build-icu.sh target/icu arm64
cp target/icu/arm64/libnativescript_icu.so "$libs/"
[ -f "target/metadata/$NS_ARCH/metadata.bin" ] || harmonyos/scripts/generate-metadata.sh "$NS_ARCH"
cp "target/metadata/$NS_ARCH/metadata.bin" "$project/entry/src/main/resources/resfile/"

export DEVECO_SDK_HOME="$deveco/sdk" NODE_HOME="$deveco/tools/node" JAVA_HOME="$deveco/jbr/Contents/Home"
export PATH="$JAVA_HOME/bin:$NODE_HOME/bin:$PATH"
cd "$project"
"$deveco/tools/ohpm/bin/ohpm" install --all
"$deveco/tools/hvigor/bin/hvigorw" assembleHap --mode module -p product=default -p buildMode="$mode" --no-daemon
