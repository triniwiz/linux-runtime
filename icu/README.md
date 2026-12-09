# @nativescript/linux-icu

ICU data for the NativeScript Linux runtime: `Intl`, `String.prototype.localeCompare`,
`toLocaleString` / `toLocaleDateString` / `toLocaleUpperCase` and friends.

The V8 runtimes (`@nativescript/linux`, `@nativescript/linux-v8`) don't bundle ICU's data,
which keeps them about 10 MB smaller. Without it these APIs throw `Internal error. Icu error`.
Add this package and they work:

```sh
npm install @nativescript/linux-icu
```

There is nothing to import. The package is a NativeScript plugin that carries one file,
`platforms/linux/lib/<x64|arm64>/libnativescript_icu.so`. The CLI copies it into the app's
`lib/`, and the runtime loads it at startup. Debug builds print a warning when an app has no
ICU data.

The default locale follows the environment (`LC_ALL`, `LC_MESSAGES`, `LANG`), as in C.

## What's inside

Chromium's `icudtl.dat` for ICU 77.1, with current IANA time zone data, from the
[`icudtl`](https://crates.io/crates/icudtl) crate (a drop-in for Deno's `deno_core_icudata`).
It's wrapped in a data-only shared library (no code), built by `scripts/build-icu.sh` in the
runtime repository. The ICU major version must match the runtime's V8, and the runtime checks
it.

## Licenses

ICU data: Unicode License v3 (`LICENSE-ICU`). The `icudtl` crate's tooling: MIT
(`LICENSE-MIT`).
