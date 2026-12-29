#!/usr/bin/env bash
# Compares the engines in the test container: plain JS, C interop, startup, memory and size.
# Relative numbers only, the container isn't a phone. ROUNDS (default 3), OUT=file.json for raw data.
set -euo pipefail
cd "$(dirname "$0")/../.."
source harmonyos/scripts/env.sh
[ -f "target/hermes/$NS_ARCH/REVISION" ] || harmonyos/scripts/build-hermes.sh
cargo build --release -p nativescript-cli -p nativescript-v8 -p nativescript-quickjs -p nativescript-hermes
bin="target/$NS_TARGET/release"
mkdir -p target/bench
for engine in ns-linux ns-linux-v8 ns-linux-quickjs ns-linux-hermes; do
  "$OHOS_NDK_HOME/llvm/bin/llvm-strip" -o "target/bench/$engine" "$bin/$engine"
done
docker build -q --platform linux/arm64 -t nativescript-ohos-test harmonyos/tests/container >/dev/null
docker run --rm --platform linux/arm64 -v "$PWD:$PWD:ro" -w "$PWD" \
  `# jemalloc is what HarmonyOS uses too, musl's own allocator is far slower` \
  -e LD_PRELOAD=/usr/lib/libjemalloc.so.2:/usr/lib/libohos_libc.so \
  -e ROUNDS="${ROUNDS:-3}" -e JSON="${OUT:+1}" nativescript-ohos-test node harmonyos/scripts/bench.mjs | tee ${OUT:+"$OUT"}
