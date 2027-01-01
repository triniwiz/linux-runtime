# Node-API engines

The `napi/` runtime (engine independent, the same metadata interop, event loop and modules as the
V8 runtime) on other JavaScript engines.
Each engine crate provides `napi_*` (an engine shim) plus napi-android's `js_*` host functions
(`js_create_runtime`, `js_execute_script`, `js_execute_pending_jobs`, ...) and a `ns-linux-<engine>`
binary with the same command line as `ns-linux`.

| Crate | Binary | npm | Engine | Node-API |
|---|---|---|---|---|
| `quickjs` | `ns-linux-quickjs` | `@nativescript/linux-quickjs` | quickjs-ng, vendored | napi-android shim |
| `v8` | `ns-linux-v8` | `@nativescript/linux-v8` | rusty_v8 (V8 15.8), as the V8 runtime | napi-android shim (g++ / libstdc++) |
| `jsc` | `ns-linux-jsc` | `@nativescript/linux-jsc` | system WebKitGTK `libjavascriptcoregtk` | napi-android shim over the JSC C API |
| `hermes` | `ns-linux-hermes` | `@nativescript/linux-hermes` | microsoft/hermes-windows, built by `hermes/build-hermes.sh` | hermes-windows' own |
| `jsvm` | `ns-ohos-jsvm` | | the system's V8 on HarmonyOS (`libjsvm.so`) | `csrc/jsvm-api.cpp` over JSVM-API |

`buffer` adds node_api.h's Buffer functions for the shims without them. `jsc` and `hermes` aren't
default workspace members since they need an engine library, nor is `jsvm`, which only builds for HarmonyOS:

```sh
cargo build --release -p nativescript-v8 -p nativescript-quickjs
cargo build --release -p nativescript-jsc        # libjavascriptcoregtk-6.0 / -4.1 / -4.0, or NS_JSC_LIB
engines/hermes/build-hermes.sh && cargo build --release -p nativescript-hermes
cargo test --release -p nativescript-<engine> --test conformance
scripts/pack-npm.sh                              # dist/npm/nativescript-linux-<engine>-<version>.tgz
```

ES modules run through `napi/src/esm.rs` (oxc's module runner transform): none of the shims
expose a module loader. HTTP modules, `ns:module` and `import()` from CommonJS go through the
same runner.

`--inspect[-brk][=port]` works on `v8`, `hermes`, and `jsvm`, which serves DevTools itself; the others
have no debugger behind Node-API. Hermes shows ES modules as they run, after that transform.

`FinalizationRegistry` callbacks don't run on `jsc`. Workers need nothing from the engine but
`js_watch_termination` and `js_terminate`, which stop a running script everywhere but on `jsvm`.

## HarmonyOS

```sh
source harmonyos/scripts/env.sh
cargo build --release -p nativescript-quickjs -p nativescript-v8 -p nativescript-jsvm
harmonyos/scripts/build-hermes.sh && cargo build --release -p nativescript-hermes
harmonyos/scripts/test.sh -p nativescript-<engine>
harmonyos/scripts/bench.sh                       # compares them, in the test container
```

These are command line programs. For apps, `harmonyos/scripts/build-library.sh <engine>` builds
`libnativescript.so` with the ArkTS bridge, see [harmonyos/README.md](../harmonyos/README.md#engines).

- `jsc` isn't available.
- `v8` runs jitless where the system refuses executable memory, like the V8 runtime. For `jsvm` that is
  the system's decision.
- `hermes` uses the system's `libicu.so`, and has no `Intl`.
- `jsvm` is only tested against `harmonyos/tests/jsvm`, which implements JSVM-API with `engines/v8`: the
  SDK's `libjsvm.so` is a stub. Its
  inspector is untested, as the stand-in has none. Unhandled rejections are only reported from API 18,
  when JSVM-API got a hook.
