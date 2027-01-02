# NativeScript for Tizen

Runs NativeScript apps on Samsung TVs, as Tizen .NET apps with V8 or QuickJS. `@nativescript/core`
draws with Tizen's own NUI controls, and JavaScript can use every .NET API of Tizen and the C
libraries the metadata lists.

```js
const label = new Tizen.NUI.BaseComponents.TextLabel("Hello");
Tizen.NUI.Window.Instance.Add(label);
```

Apps are made with `ns run tizen`, which needs the npm packages built here, see
[`npm/README.md`](npm/README.md). Tested on a Tizen 9.0 TV.

## Layout

| Folder | |
| --- | --- |
| `host/` | `libnativescript.so`: the runtime, started by the app on its UI thread |
| `app/` | the .NET app: `NativeScriptApplication` starts the runtime, and `Widgets` has the calls `@nativescript/core` makes most, which skip the .NET bridge |
| `template/` | the manifest and icon an app starts with |
| `scripts/`, `npm/` | the npm packages |

A plugin with a C library puts it in `platforms/tizen/lib` and its headers in `platforms/tizen/include`.
The CLI makes the metadata for them, which the app keeps in `res/metadata`. It reads the headers without
the TV's own, so they can only include the ones for C's types (`stdint.h`, `stdbool.h`, `stddef.h`, …).

`NativeGLView` is a view that an addon draws with OpenGL ES. Addons go in the app's `lib` folder and
load with `require("system_lib://<name>.node")`.

.NET calls go through [`dotnet-interop` and `dotnet-bridge`](https://github.com/NativeScript/windows),
shared with the Windows runtime. C calls work as on Linux.

## Debug builds

TVs have no shell, and apps can't be changed or read from outside. The CLI puts a file `res/dev` in
debug builds, with a key only the computer that made the build has. With it, the app runs from a copy of its JavaScript
that the CLI can change, and sends its output to the CLI: [`host/src/dev.rs`](host/src/dev.rs) has
the protocol. With V8, DevTools can attach on port 9229. Both listen on the TV's own address only,
which `sdb forward` reaches. Release builds have neither.

## Building

TVs run 32-bit ARM code with floats passed in integer registers, glibc 2.30 on Tizen 9.0, so the
host needs Rust's `armv7-unknown-linux-gnueabi` target and a C compiler for it, called with
`-mfloat-abi=softfp -mfpu=neon` and a sysroot with glibc 2.30 or older and GLib.

```sh
cd tizen/host
export CC_armv7_unknown_linux_gnueabi=<compiler> CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABI_LINKER=<compiler>
cargo build --release --target armv7-unknown-linux-gnueabi --no-default-features --features quickjs
```

V8 is the default. `rusty_v8` has no library for this target, so build it from source with
`arm_float_abi="softfp"` and pass it in `RUSTY_V8_ARCHIVE` and `RUSTY_V8_SRC_BINDING_PATH`.

`scripts/pack-npm.sh <folder>` then makes the packages in `dist/npm`. It needs the .NET SDK, and
these files in the folder:

| File | From |
| --- | --- |
| `v8/libnativescript.so`, `quickjs/libnativescript.so` | the build above |
| `libnativescript_icu.so` | `icu/` |
| `metadata.bin` | `metadata-generator`, after `gen-sdk.py --target armv7-unknown-linux-gnueabi` |
| `tools/<platform>-<arch>/` | `metadata-generator` with its `lib/clang`, for the computers that apps are built on (`darwin-arm64`, `linux-x64`, …) |
