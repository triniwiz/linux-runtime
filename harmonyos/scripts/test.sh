#!/usr/bin/env bash
# Runs the Rust and conformance tests in an arm64 Alpine container: HarmonyOS's libc is musl too.
# Arguments go to cargo test, default everything. PRELOAD=target/arkts/libnojit.so tests what a device without JIT does.
set -euo pipefail
cd "$(dirname "$0")/../.."
source harmonyos/scripts/env.sh
addon=runtime/tests/fixtures/napi
mkdir -p $addon/build target
"$OHOS_NDK_HOME/llvm/bin/clang" --target=aarch64-linux-ohos --sysroot="$OHOS_NDK_HOME/sysroot" -shared -fPIC -O2 \
  -DNODE_GYP_MODULE_NAME=addon -I $addon/include $addon/addon.c -o $addon/build/addon.node
[ -f target/hermes/$NS_ARCH/REVISION ] || harmonyos/scripts/build-hermes.sh
[ -f target/icu/arm64/libnativescript_icu.so ] || scripts/build-icu.sh target/icu arm64

built="$(mktemp)"
trap 'rm -f "$built"' EXIT
cargo build --release -p jsvm-standin
if [ $# = 0 ]; then
  # napi's own tests only link without `compat`, which the engines turn on
  cargo test --release --no-run --message-format=json --workspace --exclude nativescript-jsc --exclude nativescript-napi >"$built"
  cargo test --release --no-run --message-format=json -p nativescript-napi >>"$built"
else
  cargo test --release --no-run --message-format=json "$@" >"$built"
fi
tests="$(python3 - "$built" <<'P'
import json, sys
for line in open(sys.argv[1]):
    m = json.loads(line)
    if m.get("executable") and m["profile"]["test"]:
        print(m["target"]["name"], m["manifest_path"].rsplit("/", 1)[0], m["executable"])
P
)"
docker build -q --platform linux/arm64 -t nativescript-ohos-test harmonyos/tests/container >/dev/null
docker run --rm -i --platform linux/arm64 -v "$PWD:$PWD" -e NO_COLOR=1 -e LD_LIBRARY_PATH="$PWD/target/$NS_TARGET/release" -e PRELOAD="/usr/lib/libohos_libc.so${PRELOAD:+:$PWD/$PRELOAD}" \
  -e NS_ICU_LIBRARY="$PWD/target/icu/arm64/libnativescript_icu.so" -e TESTS="$tests" nativescript-ohos-test sh -s <<'S'
check() {
  log="$(mktemp)"
  cd "$2"
  if LD_PRELOAD=$PRELOAD "$3" >"$log" 2>&1 </dev/null; then
    echo "$1 (${2##*/}): $(grep '^test result' "$log")"
  else
    echo "$1 (${2##*/}) FAILED"; tail -c 6000 "$log"; touch /tmp/failed
  fi
}
while read -r name dir binary; do
  check "$name" "$dir" "$binary" &
  # four at a time
  while [ "$(jobs | grep -c Running)" -ge 4 ]; do sleep 0.1; done
done <<T
$TESTS
T
wait
[ ! -e /tmp/failed ]
S
