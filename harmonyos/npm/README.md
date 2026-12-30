# @nativescript/__NAME__

The NativeScript runtime for HarmonyOS, on __ENGINE__. JavaScript calls the native (C) SDK
directly, and ArkTS APIs like any module:

```js
import { on, host } from 'ns:arkts';
import { deviceInfo } from '@kit.BasicServicesKit';
import { promptAction } from '@kit.ArkUI';

console.log(getpid());                       // C, from the SDK's headers
on('content', () => {                        // the app's page is there
  promptAction.showToast({ message: `Hello from ${deviceInfo.marketName}` });
});
```

## Usage

A NativeScript app runs on HarmonyOS with one of the runtime packages as a dev dependency:

```sh
npm install --save-dev @nativescript/__NAME__
ns run harmonyos
```

| Package | Engine |
|---|---|
| `@nativescript/harmonyos` | V8 |
| `@nativescript/harmonyos-hermes` | Hermes over Node-API |
| `@nativescript/harmonyos-quickjs` | QuickJS over Node-API |
| `@nativescript/harmonyos-jsvm` | the system's own V8, from HarmonyOS 5; not in OpenHarmony |

All of them have `fetch`, `WebSocket`, workers and ArkTS. DevTools (`ns debug harmonyos`) work with
V8 and Hermes, and should with JSVM, which nobody has tried on a device yet.

`Intl`, `localeCompare` and `toLocale*String` in `@nativescript/harmonyos` only know English: add
`@nativescript/harmonyos-icu` for other languages. Hermes and QuickJS have no `Intl`.

## Requirements

DevEco Studio with its SDK, and a device or emulator with HarmonyOS 5.0 or later. Devices
only install signed apps: open `platforms/harmonyos` in DevEco Studio once and let it sign the app.

## App resources

`App_Resources/HarmonyOS` is laid over the app's project, so it can have any file of it:

| | |
|---|---|
| `AppScope/app.json5` | version and vendor; the bundle name is the app's id |
| `AppScope/resources/base/media/icon.png` | icon |
| `entry/src/main/module.json5` | permissions, device types, abilities |
| `entry/src/main/ets/` | ArkTS files, for `load('ets/...')` of `ns:arkts` |
| `src/`, `include/`, `lib/<arm64\|x64>/`, `native.json`, `CMakeLists.txt` | the app's own C and C++ code |

Plugins have the native parts in `platforms/harmonyos` too, and can add `*.har` packages and an
`oh-package.json5` with `dependencies` from ohpm.

## Contents

- `framework/project/`: the DevEco Studio project of an app
- `framework/runtime/<arm64|x64>/`: `libnativescript.so` and the metadata of the native SDK
- `framework/typings/`: TypeScript typings
- `framework/tools/<darwin-arm64|...>/`: the metadata generator and `ns-metadata-filter`, used by the CLI

Documentation and source: [github.com/triniwiz/linux-runtime](https://github.com/triniwiz/linux-runtime/tree/main/harmonyos).

## License

Apache-2.0
