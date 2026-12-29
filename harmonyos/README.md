# NativeScript for HarmonyOS

Runs JavaScript with V8 inside a HarmonyOS app, with direct access to the native (C) SDK and to
ArkTS APIs.

```js
import { on, host, nodeContent } from 'ns:arkts';
import { window } from '@kit.ArkUI';             // system kits
import hilog from '@ohos.hilog';                 // system modules

console.log(getpid());                           // C, from the SDK's headers
const main = await window.getLastWindow(host.context);
```

Status: the runtime, the ArkTS bridge and the app template build, and their tests pass in an
arm64 musl container. The app also runs in the Oniro emulator (OpenHarmony 7.0), with the real
ArkTS engine and ArkUI. It has not run on a HarmonyOS device yet.

## Layout

| Folder | |
| --- | --- |
| `nativescript/` | `libnativescript.so`, the native module an app imports |
| `template/` | HarmonyOS app that starts the runtime |
| `scripts/`, `tests/`, `bench/` | building, testing and comparing engines |

The rest is shared with the Linux runtime:

| Folder | |
| --- | --- |
| [`runtime/`](../runtime) | V8 runtime; `src/platform/ohos/` has the HarmonyOS parts, `arkts/` in it the ArkTS bridge, whose ArkTS half is in `core/` |
| [`core/`](../core) | metadata, C calls and callbacks, JS parts; `src/platform/ohos/` has the main loop and the JIT check |
| [`metadata-generator/`](../metadata-generator) | reads the SDK's headers, listed by `ohos/gen-sdk.py` |
| [`cli/`](../cli) | `ns-linux`, runs a script without an app |
| [`napi/`](../napi), [`engines/`](../engines) | the runtime on Node-API, for QuickJS, Hermes, V8 and the system's JSVM ([more](../engines/README.md)) |

The HarmonyOS parts are chosen by `target_env = "ohos"`.

## Building

Needs macOS, DevEco Studio, Rust with the `aarch64-unknown-linux-ohos` target, CMake and LLVM 17
(for the metadata generator). Run the scripts from the root of the repository.
`RUSTUP_TOOLCHAIN` picks another version of Rust than the one in `scripts/env.sh`.

`NS_ARCH=x86_64` builds for DevEco Studio's emulator on Intel and AMD computers, with Rust's
`x86_64-unknown-linux-ohos` target. C functions with `long double` in their signature aren't available there.

```sh
harmonyos/scripts/generate-metadata.sh    # once per SDK
harmonyos/scripts/generate-kits.py        # once per SDK: nativescript/kits.json
harmonyos/scripts/build-hap.sh            # template/entry/build/default/outputs/default/*.hap
```

The HAP is unsigned. To install it, open `template/` in DevEco Studio and set up signing. The
app's JavaScript is in `template/entry/src/main/resources/resfile/app`. Debug builds run
`<filesDir>/app` instead when it exists.

On V8, release builds keep the bytecode of the app's scripts in `<cacheDir>/code`, written a few
seconds after the first launch, so later ones start faster.

### Engines

`NS_ENGINE` picks the JavaScript engine of the app, and `scripts/build-library.sh <engine>` builds
just its `libnativescript.so`. Apps don't change: `ns:arkts`, system modules and classes extending
ArkTS ones work on all of them.

| `NS_ENGINE` | | Library |
| --- | --- | ---: |
| `v8` (default) | V8 | 55 MB |
| `v8-napi` | V8 over Node-API, to compare with | 54 MB |
| `hermes` | Hermes, no `Intl` | 9 MB |
| `quickjs` | QuickJS, no `Intl` | 6 MB |
| `jsvm` | the system's own V8, from HarmonyOS 5; not in OpenHarmony | 5 MB |

All of them have `fetch`, `WebSocket` and workers. For DevTools use `v8`, `hermes` or `jsvm` (untested):
`v8-napi` and `quickjs` have no debugger, and only `v8` has `ns:inspector`'s domains. Hermes shows ES
modules as they run, after the runtime's transform. `terminate()` can't interrupt a worker's running
script on `jsvm`, which has no API for that.

```sh
NS_ENGINE=hermes harmonyos/scripts/build-hap.sh
```

## ArkTS from JavaScript

- `@ohos.*`, `@kit.*`, `@hms.*`, `@system.*` and `@arkts.*` import like any module.
- `load('ets/Some')` from `ns:arkts` loads an ArkTS file of the app. List it in the module's
  `arkOptions.runtimeOnly.sources`, next to the template's `WebNode.ets`, which `WebView` needs.
- ArkTS objects, classes and functions are live. Primitives, arrays, plain objects, buffers, dates
  and errors are copied. Promises and callbacks work both ways, errors keep their `code`.
- `on(event, listener)` gets the ability's events: `launch`, `newWant`, `windowStageCreate`,
  `foreground`, `background`, `back`, `configuration`, `content`. An event waits for its first
  listener.
- `host` has what the app exposed: `ability`, `context`, `windowStage`, `uiContext`, `content`.
- `class MyView extends ArkClass` works as in ArkTS, with `super`, accessors, fields and statics.
  ArkTS can call the overrides and construct the class. See below for how long instances live.
- Workers have an ArkTS environment of their own from its first use, for everything that isn't UI: the
  system only allows that on the main thread. ArkTS objects can't be sent between threads, what they
  copy to can. `host` and `on` are the main thread's. The system allows 64 environments at once.
- Native addons: `require('./some.node')` and `require('system_lib://some.node')` load `libsome.so` from
  the app's `libs/`, as the system runs no code from elsewhere; `some.node` may be empty. Link them
  with `-lace_napi.z`. Addons get the runtime's Node-API, not the system's, if they export
  `napi_register_module_v1`, as `NAPI_MODULE` of Node's headers does.

### Instances of classes extending ArkTS ones

The object lives in both engines, and neither collector sees the other's references. Until ArkTS
is given an instance (as an argument, a return value or a property) it's collected like any object.
From then on it's kept, as ArkTS may hold it.

- `dispose()` ends that, whichever engine calls it: ArkUI's nodes have it, and `disposeTree()` does
  it for the children too. Your own ArkTS classes get the same by having a `dispose()`.
- `release(instance)` from `ns:arkts` does it for anything else.

ArkTS shouldn't call the overrides of an instance after that.

If only ArkTS holds an instance it was never given, say because the base constructor stored `this`,
its JavaScript part can go, and calling its overrides throws. Keep a reference to such objects.

Fields of these instances are slower than those of ordinary objects (private `#fields` aren't).
ArkTS sees fields that its own class has too, and all methods, but not other JavaScript fields.
For views, extend `FrameNode`. A `@Component struct` compiles to a class too, but one that relies on
undocumented parts of ArkUI.

## JIT

HarmonyOS lets an app generate machine code only with the
`ohos.permission.kernel.ALLOW_WRITABLE_CODE_MEMORY` permission, which phones don't grant. The
runtime checks at startup and runs V8 `--jitless` when it is refused: JavaScript is interpreted,
and there is no WebAssembly. `NS_JITLESS=1` or `0` overrides the check.

## npm packages

`scripts/pack-npm.sh [version]` builds the packages the NativeScript CLI installs into `dist/npm/`,
one per engine and one with ICU's data, for arm64 and x86_64. `PACKAGES="v8 icu"` and `ARCHES=arm64` pick some. They have this computer's metadata
tools; `NS_HOST_TOOLS` adds folders with those of others (`linux-x64`, `darwin-x64`, `win32-x64`). `scripts/build-windows-tools.sh`
builds the Windows ones into `target/host-tools`, with Docker.

## Tests

With Docker running:

```sh
harmonyos/scripts/test.sh                                    # Rust and conformance tests
NS_ARCH=x86_64 harmonyos/scripts/test.sh                     # the same on x86_64
PRELOAD=target/arkts/libnojit.so harmonyos/scripts/test.sh   # the same without executable memory
harmonyos/tests/arkts/run.sh                                 # ArkTS bridge on each engine, with Node in place of ArkTS
```

The container is Alpine plus stand-ins for what only HarmonyOS has, see `tests/container`.

On an Apple silicon Mac, the [Oniro](https://docs.oniroproject.org/device-development/developer-boards/emulator/)
emulator has the real ArkTS engine. It takes unsigned apps:

```sh
harmonyos/scripts/emulator.sh                                    # starts it, about 9 GB on first use
hdc tconn 127.0.0.1:15555
HDC_TARGET=127.0.0.1:15555 harmonyos/tests/arkts/emulator.sh     # ArkTS bridge, NS_ENGINE too
```

Keep its window visible, or start it with `--display none`: macOS slows hidden windows down.

It is OpenHarmony: it has no Huawei kits and no JSVM, and it allows JIT.

## Performance

`scripts/bench.sh` runs `bench/` on every engine in that container, on an Apple silicon Mac. Phones are
slower, and their system may differ in other ways: compare columns, not absolute times. "Jitless" is
what V8 does on phones. JSVM isn't here, as only a stand-in runs outside a device.

| ms | V8 | V8 jitless | V8 napi | V8 napi jitless | Hermes | QuickJS |
|---|---:|---:|---:|---:|---:|---:|
| recursion (fib 23) | 0.29 | 2.9 | 0.28 | 3.0 | 2.6 | 2.4 |
| integer loop | 0.39 | 11.5 | 0.39 | 11.6 | 17.2 | 19.2 |
| float math (n-body) | 0.37 | 5.2 | 0.36 | 5.3 | 2.8 | 4.9 |
| objects and method calls | 0.24 | 5.0 | 0.22 | 4.9 | 5.8 | 12.5 |
| array map/filter/sort | 1.3 | 3.7 | 1.3 | 3.7 | 9.7 | 3.9 |
| Map and Set | 1.8 | 3.1 | 2.0 | 3.0 | 3.0 | 6.8 |
| string building | 0.78 | 1.6 | 0.78 | 1.2 | 2.5 | 25.7 |
| JSON parse + stringify | 0.27 | 0.28 | 0.29 | 0.29 | 0.51 | 3.0 |
| regular expressions | 0.05 | 0.14 | 0.05 | 0.14 | 0.58 | 1.5 |
| typed array | 0.07 | 4.5 | 0.07 | 4.5 | 5.3 | 10.0 |

| ns per call | V8 | V8 jitless | V8 napi | V8 napi jitless | Hermes | QuickJS |
|---|---:|---:|---:|---:|---:|---:|
| abs(int) | 8.9 | 48.6 | 55.2 | 79.4 | 108 | 105 |
| strlen(string) | 47.2 | 58.6 | 88.5 | 105 | 152 | 158 |
| memchr(ptr, int, size) -> Pointer | 42.6 | 65.1 | 546 | 572 | 761 | 549 |
| div(int, int) -> struct | 79.0 | 110 | 874 | 813 | 990 | 731 |
| struct field read | 8.3 | 38.1 | 119 | 140 | 173 | 161 |
| qsort(16, js comparator) | 3,886 | 3,921 | 19,803 | 19,190 | 30,277 | 21,125 |

| Process | V8 | V8 jitless | V8 napi | V8 napi jitless | Hermes | QuickJS |
|---|---:|---:|---:|---:|---:|---:|
| startup, empty script (ms) | 26.1 | 25.6 | 24.0 | 23.8 | 25.0 | 14.2 |
| peak memory, empty script (MB) | 58.7 | 58.6 | 57.5 | 57.3 | 34.6 | 20.0 |
| stripped binary (MB) | 55.3 | 55.3 | 60.7 | 60.7 | 16.3 | 12.8 |
