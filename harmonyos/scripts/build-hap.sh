#!/usr/bin/env bash
# Builds an unsigned HAP of a project made from template/. NS_ENGINE picks the engine, see build-library.sh, and NS_ARCH=x86_64 the architecture.
# Usage: harmonyos/scripts/build-hap.sh [project] [debug|release]
set -euo pipefail
cd "$(dirname "$0")/../.."
project="${1:-harmonyos/template}" mode="${2:-debug}"
deveco="${DEVECO_HOME:-/Applications/DevEco-Studio.app/Contents}"
source harmonyos/scripts/env.sh
engine="${NS_ENGINE:-v8}"
harmonyos/scripts/build-library.sh "$engine"

arch=arm64 abi=arm64-v8a library="target/library/$engine"
[ "$NS_ARCH" = aarch64 ] || { arch=x64 abi="$NS_ARCH" library="$library/$NS_ARCH"; }
libs="$project/entry/libs/$abi"
rm -rf "$project"/entry/libs/{arm64-v8a,x86_64}/libnativescript{,_icu}.so
mkdir -p "$libs"
cp "$library/libnativescript.so" "$libs/"
[ -f "target/icu/$arch/libnativescript_icu.so" ] || scripts/build-icu.sh target/icu "$arch"
cp "target/icu/$arch/libnativescript_icu.so" "$libs/"
[ -f "target/metadata/$NS_ARCH/metadata.bin" ] || harmonyos/scripts/generate-metadata.sh "$NS_ARCH"
cp "target/metadata/$NS_ARCH/metadata.bin" "$project/entry/src/main/resources/resfile/"

export DEVECO_SDK_HOME="$deveco/sdk" NODE_HOME="$deveco/tools/node" JAVA_HOME="$deveco/jbr/Contents/Home"
export PATH="$JAVA_HOME/bin:$NODE_HOME/bin:$PATH"
cd "$project"
"$deveco/tools/ohpm/bin/ohpm" install --all
"$deveco/tools/hvigor/bin/hvigorw" assembleHap --mode module -p product=default -p buildMode="$mode" --no-daemon
