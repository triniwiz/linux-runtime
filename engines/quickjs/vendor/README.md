Vendored from NativeScript/windows packages/windows-quickjs/vendor:
- quickjs: quickjs-ng (MIT) as forked by napi-android (extra APIs used by the shim)
- napi: napi-android Node-API shim for QuickJS (quickjs-api.c, jsr.cpp) and Node-API headers

Changed here: `map_hash_key` mixes the bits of numbers, whose low bits were the same for all small
integers, so `Map`s and `Set`s of integers were lists. `napi_get_value_bigint_words` takes NULL for the
sign and words to only get the count, and `napi_create_bigint_words` takes zero words for `0n`. `napi_create_type_error` and
`napi_create_range_error` create those errors, not an `Error` with their name. For runtimes on several threads, the
shim's map of environments is locked and new environments are zeroed.
