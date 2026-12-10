# @nativescript/__NAME__

The NativeScript runtime for the Linux desktop, on __ENGINE__. JavaScript calls C libraries (libc,
GLib, GTK 4, X11, ...) directly: their functions, structs, enums and constants are globals,
resolved from metadata generated from the C headers, and GObjects are objects of their class.

```js
gtk_init();
const win = gtk_window_new();
const label = new GtkLabel({ label: 'Hello from JavaScript' }); // g_object_new
label.maxWidthChars = 20;                                        // the max-width-chars property
gtk_window_set_child(win, label);
win.connect('close-request', () => { console.log('bye'); return false; });
gtk_window_present(win);

const nums = new Int32Array([3, 1, 2]);
const int = (p) => new interop.Reference(interop.types.int32, p).value;
qsort(nums, nums.length, 4, (a, b) => int(a) - int(b)); // a JS function as a C callback
```

## Usage

A NativeScript app runs on Linux with one of the runtime packages as a dev dependency:

```sh
npm install --save-dev @nativescript/__NAME__
ns run linux
```

| Package | Engine |
|---|---|
| `@nativescript/linux` | V8, with the DevTools inspector |
| `@nativescript/linux-v8` | V8 over Node-API |
| `@nativescript/linux-quickjs` | QuickJS over Node-API |
| `@nativescript/linux-jsc` | JavaScriptCore over Node-API, using the system's WebKitGTK `libjavascriptcoregtk-6.0` |
| `@nativescript/linux-hermes` | Hermes over Node-API |

They share the C interop, the GLib event loop and the module system. The CLI builds an app's or
plugin's own C code (`App_Resources/Linux`, a plugin's `platforms/linux`) and generates metadata for
it with the generator in this package. `ns typings linux` writes TypeScript typings.

The V8 runtimes (`@nativescript/linux`, `@nativescript/linux-v8`) don't bundle ICU's data: add
`@nativescript/linux-icu` for `Intl`, `localeCompare` and `toLocale*String`.

## Requirements

Linux on x64 or arm64 with glibc 2.28 or later. The C libraries an app calls (GTK 4, GLib, ...) are
loaded from the system when first used.

## Contents

- `framework/runtime/<x64|arm64>/`: the `ns-linux` executable and the metadata for the GTK 4 SDK
- `framework/typings/`: TypeScript typings for the SDK
- `framework/tools/<x64|arm64>/`: the metadata generator, `ns-bundle` and `ns-metadata-filter`, used by the CLI
- `framework/`: the project template the CLI builds an app with

Documentation, GObject classes and subclasses, and the source:
[github.com/triniwiz/linux-runtime](https://github.com/triniwiz/linux-runtime).

## License

Apache-2.0
