#!/usr/bin/env bash
# Tests the ArkTS bridge in an arm64 Alpine container, with Node in place of ArkTS.
# Usage: harmonyos/tests/arkts/run.sh [engine...], see build-library.sh, default all.
set -euo pipefail
cd "$(dirname "$0")/../../.."
source harmonyos/scripts/env.sh
[ $# -gt 0 ] || set -- v8 v8-napi quickjs hermes jsvm
for engine; do harmonyos/scripts/build-library.sh "$engine"; done
mkdir -p target/arkts
python3 harmonyos/tests/arkts/shim.py core/src/platform/ohos/arkts/api.rs > target/arkts/shim.c
ndk_clang() { "$OHOS_NDK_HOME/llvm/bin/clang" --target=aarch64-linux-ohos --sysroot="$OHOS_NDK_HOME/sysroot" -shared -fPIC "$@"; }
ndk_clang -Wl,-soname,libace_napi.z.so target/arkts/shim.c -o target/arkts/libace_napi.z.so
ndk_clang harmonyos/tests/arkts/nojit.c -o target/arkts/libnojit.so
ndk_clang -Wl,-soname,libace_ndk.z.so harmonyos/tests/arkts/ndk.c -o target/arkts/libace_ndk.z.so

addon=runtime/tests/fixtures/napi
ndk_clang -DNODE_GYP_MODULE_NAME=addon -I $addon/include $addon/addon.c -o target/arkts/addon.node
[ -f target/icu/arm64/libnativescript_icu.so ] || scripts/build-icu.sh target/icu arm64
cp target/icu/arm64/libnativescript_icu.so target/arkts/
case " $* " in *" jsvm "*)
  cargo build --release -p jsvm-standin
  cp "target/$NS_TARGET/release/libjsvm.so" target/arkts/ ;;
esac
docker build -q --platform linux/arm64 -t nativescript-ohos-test harmonyos/tests/container >/dev/null

run() {
  docker run --rm --platform linux/arm64 -v "$PWD:/w:ro" -e LD_LIBRARY_PATH=/w/target/arkts -e NS_V8_FLAGS=--expose-gc -e ENGINE="$engine" "$@" nativescript-ohos-test \
    sh -c 'exec env LD_PRELOAD=/usr/lib/libohos_libc.so${PRELOAD:+:$PRELOAD} node $NODE_FLAGS --expose-gc /w/harmonyos/tests/arkts/${SCRIPT:-host.js} \
      /w/target/library/$ENGINE/libnativescript.so /w/target/metadata/aarch64/metadata.bin /w/target/arkts/addon.node'
}
check() {
  local status=0 log="target/arkts/template-$engine.log"
  echo "== $engine"; run -e NODE_FLAGS= || status=1
  case "$engine" in v8*)
    # Node itself needs --jitless there
    echo "== $engine, executable memory denied"; run -e NODE_FLAGS=--jitless -e PRELOAD=/w/target/arkts/libnojit.so || status=1 ;;
  esac
  echo "== $engine, template app"; run -e NODE_FLAGS= -e SCRIPT=template.js | tee "$log" || status=1
  grep -q "toast Hello from NativeScript" "$log" || status=1
  return $status
}
pids=()
for engine; do check >"target/arkts/$engine.log" 2>&1 & pids+=($!); done
status=0
for engine; do
  wait "${pids[0]}" || { status=1; echo "$engine FAILED"; }
  pids=("${pids[@]:1}")
  cat "target/arkts/$engine.log"
done
exit $status
