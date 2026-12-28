Vendored from NativeScript/windows packages/windows-quickjs/vendor:
- quickjs: quickjs-ng (MIT) as forked by napi-android (extra APIs used by the shim)
- napi: napi-android Node-API shim for QuickJS (quickjs-api.c, jsr.cpp) and Node-API headers

Changed here: `map_hash_key` mixes the bits of numbers, whose low bits were the same for all small
integers, so `Map`s and `Set`s of integers were lists.
