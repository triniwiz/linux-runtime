# Shared by the Linux (build-hermes.sh) and HarmonyOS (harmonyos/scripts/build-hermes.sh) builds.
HERMES_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
HERMES_REV="${HERMES_REV:-5465d9c79f5ada4d9340db01814d191f7b40c417}"

# Downloads hermes-windows into $WORK, unless $HERMES_SRC has it, and patches it. Sets SRC.
hermes_source() {
    SRC="${HERMES_SRC:-$WORK/hermes-windows-$HERMES_REV}"
    if [ ! -d "$SRC" ]; then
        curl -fL "https://codeload.github.com/microsoft/hermes-windows/tar.gz/$HERMES_REV" -o "$WORK/hermes.tar.gz"
        mkdir -p "$SRC"
        tar xzf "$WORK/hermes.tar.gz" -C "$SRC" --strip-components=1
        rm "$WORK/hermes.tar.gz"
    fi

    # CMake modules are case sensitive off Windows
    perl -pi -e 's/^include \(ctest\)/include(CTest)/' "$SRC/cmake/modules/Lit.cmake"
    # metadata globals resolve through a Proxy in the global's prototype chain
    JSOBJECT="$SRC/lib/VM/JSObject.cpp"
    # an interrupted earlier run can leave it empty, which still compiles
    [ -s "$JSOBJECT" ] || { echo "$JSOBJECT is empty: delete $SRC and run again" >&2; exit 1; }
    # rewriting it unchanged on reruns would recompile it
    grep -q 'getGlobal().get())) {' "$JSOBJECT" &&
        perl -0pi -e 's/LLVM_UNLIKELY\(self == runtime\.objectPrototypeRawPtr\) \|\|\s*LLVM_UNLIKELY\(self == runtime\.getGlobal\(\)\.get\(\)\)/LLVM_UNLIKELY(self == runtime.objectPrototypeRawPtr)/' "$JSOBJECT"
    grep -q 'getGlobal().get())) {' "$JSOBJECT" && { echo "global prototype patch failed" >&2; exit 1; }
    NODE_API="$SRC/API/hermes_node_api/hermes_node_api.cpp"
    # a holder runs finalizers until it is empty, but external ArrayBuffers' finalizers have no
    # link back to their holder to leave it: take each one out before running it
    grep -q 'const auto &ref = finalizers_.begin();' "$NODE_API" &&
        perl -0pi -e 's/const auto &ref = finalizers_\.begin\(\);\n(\s*)\(\*ref\)->invokeFinalizerFromGC\(\);/NodeApiReference *ref = *finalizers_.begin();\n$1finalizers_.erase(finalizers_.begin());\n$1ref->invokeFinalizerFromGC();/' "$NODE_API"
    grep -q 'const auto &ref = finalizers_.begin();' "$NODE_API" && { echo "finalizer holder patch failed" >&2; exit 1; }
    # creating a view can move its buffer, so hold it by handle instead of by pointer
    grep -q 'vm::JSArrayBuffer \*buffer,' "$NODE_API" &&
        perl -0pi -e 's/vm::JSArrayBuffer \*buffer,/vm::Handle<vm::JSArrayBuffer> buffer,/g;
            s/vm::JSArrayBuffer \*buffer =\s*vm::dyn_vmcast_or_null<vm::JSArrayBuffer>\(\*phv\(arrayBuffer\)\);\s*RETURN_STATUS_IF_FALSE\(buffer != nullptr, napi_invalid_arg\);/RETURN_STATUS_IF_FALSE(\n      vm::vmisa<vm::JSArrayBuffer>(*phv(arrayBuffer)), napi_invalid_arg);\n  vm::Handle<vm::JSArrayBuffer> buffer =\n      asHandle<vm::JSArrayBuffer>(arrayBuffer);/g;
            s/(setBuffer\(\s*runtime_,\s*result->get\(\),\s*|setBuffer\(env->runtime_, )buffer,/$1*buffer,/g' "$NODE_API"
    grep -qE 'vm::JSArrayBuffer \*buffer,|setBuffer\(env->runtime_, buffer,' "$NODE_API" && { echo "view buffer patch failed" >&2; exit 1; }
    # finalizers of collected napi_wrap objects only run when GC happens inside a Node-API scope,
    # else they wait for the environment's shutdown: let the host run them from its event loop
    grep -q runPendingFinalizers "$NODE_API" || cat >> "$NODE_API" <<'CPP'

namespace hermes::node_api {
napi_status runPendingFinalizers(napi_env env) noexcept {
  return CHECKED_ENV(env)->processFinalizerQueueFromCode();
}
} // namespace hermes::node_api
CPP
    mkdir -p "$SRC/API/hermes_ns"
    cp "$HERMES_DIR"/csrc/* "$SRC/API/hermes_ns/"
    grep -q hermes_ns "$SRC/API/CMakeLists.txt" || echo 'add_subdirectory(hermes_ns)' >> "$SRC/API/CMakeLists.txt"
}

# Packs $BUILD into $OUT/libhermes.a. $1: prefix of the binutils
hermes_archive() {
    WEAK=""
    # one archive for build.rs
    LIB="$OUT/libhermes.a"
    rm -f "$LIB"
    {
        echo "CREATE $LIB"
        for a in API/hermes_ns/libhermes_ns.a lib/libhermesvm_a.a API/hermes_node_api/libhermesNodeApi.a \
            jsi/libjsi.a external/boost/boost_1_86_0/libs/context/libboost_context.a; do
            [ -f "$BUILD/$a" ] && echo "ADDLIB $BUILD/$a"
        done
        echo "SAVE"
        echo "END"
    } | "${1}ar" -M
    # node_api.h functions nativescript-napi's compat also defines: its own win
    for sym in $(grep -ohE 'extern "C" fn (napi|node_api)_[a-z0-9_]+' "$HERMES_DIR/../../napi/src/compat.rs" | awk '{print $4}'); do
        WEAK+=" -W $sym"
    done
    "${1}objcopy" $WEAK "$LIB"
    "${1}strip" --strip-debug "$LIB"
}
