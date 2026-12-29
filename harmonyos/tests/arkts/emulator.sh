#!/usr/bin/env bash
# Tests the ArkTS bridge in a running emulator or device. HDC_TARGET picks one, as hdc -t does,
# and NS_ENGINE the engine, see build-library.sh.
set -euo pipefail
cd "$(dirname "$0")/../../.."
hdc="${HDC:-/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/toolchains/hdc}"
hdc() { "$hdc" ${HDC_TARGET:+-t "$HDC_TARGET"} "$@"; }
engine="${NS_ENGINE:-v8}"
project="target/arkts/emulator-$engine" bundle=org.nativescript.bridgetest
mkdir -p "$project"
rsync -a --delete --exclude build --exclude .hvigor --exclude oh_modules --exclude libs --exclude metadata.bin harmonyos/template/ "$project/"
main="$project/entry/src/main"
sed -i.bak "s/org.nativescript.harmony/$bundle/" "$project/AppScope/app.json5"
rm "$project/AppScope/app.json5.bak"
cp harmonyos/tests/arkts/app/* "$main/resources/resfile/app/"
source harmonyos/scripts/env.sh
addon=runtime/tests/fixtures/napi
mkdir -p "$project/entry/libs/arm64-v8a"
: >"$main/resources/resfile/app/addon.node"
"$OHOS_NDK_HOME/llvm/bin/clang" --target=aarch64-linux-ohos --sysroot="$OHOS_NDK_HOME/sysroot" -shared -fPIC \
  -DNODE_GYP_MODULE_NAME=addon -I $addon/include $addon/addon.c -lace_napi.z -o "$project/entry/libs/arm64-v8a/libaddon.so"
cp harmonyos/tests/arkts/sample.mjs "$main/ets/entryability/sample.js"
cp harmonyos/tests/arkts/emulator/Tests.ts "$main/ets/entryability/"
cp harmonyos/tests/arkts/emulator/Helper.ets "$main/ets/"
sed -i.bak 's|"sources": \[|&"./src/main/ets/Helper.ets", |' "$project/entry/build-profile.json5"
rm "$project/entry/build-profile.json5.bak"
python3 - "$main/ets/entryability/EntryAbility.ets" <<'P'
import sys
s = open(sys.argv[1]).read()
s = s.replace("import nativescript from 'libnativescript.so';", "import nativescript from 'libnativescript.so';\nimport { start } from './Tests';")
s = s.replace("nativescript.start({", "start({")
open(sys.argv[1], "w").write(s)
P
harmonyos/scripts/build-hap.sh "$project" >"$project.log" 2>&1 || { tail -40 "$project.log"; exit 1; }

hdc install -r "$project/entry/build/default/outputs/default/entry-default-unsigned.hap" | grep -v 'AppMod finish'
hdc shell "aa force-stop $bundle; hilog -r; power-shell wakeup" >/dev/null
hdc shell "aa start -a EntryAbility -b $bundle" >/dev/null
for second in $(seq 40); do
  sleep 1
  log="$(hdc shell "hilog -x -T NativeScript" | sed -n 's/.*NativeScript: //p' | tr -d '\r')"
  case "$log" in *"tests done"*) break ;; esac
  [ "$second" -lt 5 ] || [ -n "$(hdc shell "pidof $bundle" | tr -d '\r\n ')" ] || { log="$log"$'\n'"FAILED: the app died"; break; }
done
echo "$log" | grep -E '^(ok|FAILED|Uncaught|tests done|FrameNodes|    at )' || true
hdc shell "aa force-stop $bundle" >/dev/null
echo "$log" | grep -q '^tests done, 0 failed'
