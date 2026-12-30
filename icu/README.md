# @nativescript/linux-icu

ICU data for the NativeScript Linux runtime: `Intl`, `String.prototype.localeCompare`,
`toLocaleString` / `toLocaleDateString` / `toLocaleUpperCase` and friends.

The V8 runtimes (`@nativescript/linux`, `@nativescript/linux-v8`) only know English and time zones,
which keeps them about 9 MB smaller. Every other language is formatted as English.
Add this package for the others:

```sh
npm install @nativescript/linux-icu
```

There is nothing to import. The package is a NativeScript plugin that carries one file,
`platforms/linux/lib/<x64|arm64>/libnativescript_icu.so`. The CLI copies it into the app's
`lib/`, and the runtime loads it at startup. Debug builds print a warning when an app doesn't
have it.

The default locale follows the environment (`LC_ALL`, `LC_MESSAGES`, `LANG`), as in C.

## What's inside

`icudtl.dat`: Chromium's ICU 78.2 data (the copy rusty_v8 158 builds against), with the time
zone resources `zoneinfo64`, `timezoneTypes` and `windowsZones` replaced by Unicode's builds for
IANA tzdata 2026f. Every other item is Chromium's, byte for byte. It's wrapped in a data-only
shared library (no code), built by `scripts/build-icu.sh` in the runtime repository. The ICU
major version must match the runtime's V8, and the runtime checks it.

To regenerate it (a new tzdata release, or a V8 with a new ICU major), use the generator in
[convex/icudtl](https://github.com/convex/icudtl) (`cargo xtask generate`) with its base
replaced by `common/icudtl.dat` from the [Chromium
ICU](https://chromium.googlesource.com/chromium/deps/icu) commit that rusty_v8's
`third_party/icu` points at, and copy its `src/icudtl.dat` here. Then run
`scripts/build-small-icu.sh` for `icudtl-small.dat`, the English part that the runtimes link.
The 2026f data came from Chromium ICU `2a51536dfb3b448bdf3dae70c782ea2879c90904` (rusty_v8
v158.1.0).

## Licenses

ICU data: Unicode License v3 and the third-party licenses in `LICENSE-ICU` (Chromium ICU's
`LICENSE`).
