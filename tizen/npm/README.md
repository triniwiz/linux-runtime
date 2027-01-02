# @nativescript/__NAME__

The NativeScript runtime for Samsung TVs (Tizen), on __ENGINE__. Apps run as Tizen .NET apps:
`@nativescript/core` draws with Tizen's own controls, and JavaScript can use every .NET API of Tizen.

```js
const info = Tizen.System.Information;
console.log(Tizen.NUI.Window.Instance.WindowSize.Width);
```

## Usage

A NativeScript app runs on a TV with one of the runtime packages as a dev dependency:

```sh
npm install --save-dev @nativescript/__NAME__
ns run tizen
```

| Package | Engine |
|---|---|
| `@nativescript/tizen` | V8 |
| `@nativescript/tizen-quickjs` | QuickJS, 25 MB smaller |

`Intl`, `localeCompare` and `toLocale*String` in `@nativescript/tizen` only know English: add
`@nativescript/tizen-icu` for other languages. QuickJS has no `Intl`.

## Requirements

- A TV with Tizen 9.0. Other versions are untested.
- Tizen Studio with a certificate profile for Samsung TVs, made in its Certificate Manager.
- The TV in Developer Mode (Apps, then 1 2 3 4 5 on the remote) with this computer's address.

## App resources

`App_Resources/Tizen` is laid over the app's package:

| | |
|---|---|
| `tizen-manifest.xml` | privileges and features; the CLI sets the package, app id, version and label |
| `shared/res/icon.png` | icon |
| `lib/*.so`, `bin/*.dll` | native libraries and .NET assemblies of the app |

Plugins have the same folders in `platforms/tizen`. With a C library's headers in `include`, JavaScript
can call its functions.

## Contents

- `framework/project/`: an app's package without its JavaScript: `libnativescript.so`, the .NET
  assemblies, and the metadata of the C libraries
- `framework/tools/<darwin-arm64|...>/`: the metadata generator, used by the CLI

Documentation and source: [github.com/triniwiz/linux-runtime](https://github.com/triniwiz/linux-runtime/tree/main/tizen).

## License

Apache-2.0
