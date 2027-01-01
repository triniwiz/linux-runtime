# NativeScript for Tizen

Runs JavaScript with V8 or QuickJS inside a Tizen .NET app on Samsung TVs. JavaScript uses Tizen's
.NET APIs, such as the NUI controls, and the C libraries the metadata lists.

```js
const label = new Tizen.NUI.BaseComponents.TextLabel("Hello");
Tizen.NUI.Window.Instance.Add(label);
```

Status: the template runs on a Tizen 9.0 TV. There is no `@nativescript/core` or CLI support yet.

## Layout

| Folder | |
| --- | --- |
| `host/` | `libnativescript.so`: the runtime, started by the app on its UI thread |
| `app/` | `NativeScriptApplication`, the C# class that starts it |
| `template/` | a TV app; its JavaScript is in `res/app` |

.NET calls go through [`dotnet-interop` and `dotnet-bridge`](https://github.com/NativeScript/windows),
shared with the Windows runtime. C calls work as on Linux.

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

The template needs these before `dotnet build` (with Tizen's .NET SDK), signing and `sdb install`:

| File | From |
| --- | --- |
| `template/lib/libnativescript.so` | the build above |
| `template/lib/libnativescript_icu.so` | V8 only, for languages other than English: `icu/` |
| `template/res/DotNetBridge.dll` | `dotnet-bridge`, built with `-p:BridgeFramework=net6.0` |
| `template/res/metadata.bin` | `metadata-generator`, after `gen-sdk.py --target armv7-unknown-linux-gnueabi` |
