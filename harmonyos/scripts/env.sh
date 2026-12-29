# Source this: the HarmonyOS toolchain for cargo. OHOS_NDK_HOME overrides the SDK's native folder,
# NS_ARCH (aarch64, x86_64) the target.
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
export OHOS_NDK_HOME="${OHOS_NDK_HOME:-/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/native}"
if [ ! -d "$OHOS_NDK_HOME/llvm" ]; then
    echo "No HarmonyOS native SDK at $OHOS_NDK_HOME, set OHOS_NDK_HOME" >&2
    return 1 2>/dev/null || exit 1
fi
NS_ARCH="${NS_ARCH:-aarch64}"
export NS_TARGET="$NS_ARCH-unknown-linux-ohos"
# the version with this target installed
export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-1.99.1}"

"$ROOT/harmonyos/scripts/fetch-v8.sh" "$NS_ARCH"
V8_DIR="$ROOT/target/v8/$NS_ARCH"
export RUSTY_V8_ARCHIVE="$V8_DIR/librusty_v8.a"
export RUSTY_V8_SRC_BINDING_PATH="$V8_DIR/src_binding.rs"

# keeps local paths out of the binaries
export NS_REMAP="--remap-path-prefix=$(rustc --print sysroot)=rust --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=cargo --remap-path-prefix=$ROOT=nativescript"
builtins="$(ls "$OHOS_NDK_HOME"/llvm/lib/clang/*/lib/"$NS_ARCH"-linux-ohos/libclang_rt.builtins.a)"
target_env="${NS_TARGET//-/_}"
clang="$OHOS_NDK_HOME/llvm/bin/$NS_TARGET-clang"
export "CC_$target_env=$clang" "CXX_$target_env=$clang++" "AR_$target_env=$OHOS_NDK_HOME/llvm/bin/llvm-ar"
export "CARGO_TARGET_$(echo "$target_env" | tr a-z A-Z)_LINKER=$clang"
export "CARGO_TARGET_$(echo "$target_env" | tr a-z A-Z)_RUSTFLAGS=-L native=$ROOT/target/libffi/$NS_ARCH/lib -C link-arg=$builtins $NS_REMAP"
"$ROOT/harmonyos/scripts/build-libffi.sh" "$NS_ARCH"
export CARGO_BUILD_TARGET="$NS_TARGET"
