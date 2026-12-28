//! On GLib and GTK.

use crate::{run, run_loop};

/// Tests using GLib's global default main context (g_idle_add,
/// g_main_loop_new(null)) can't run in parallel.
static DEFAULT_CONTEXT: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn default_context() -> std::sync::MutexGuard<'static, ()> {
    DEFAULT_CONTEXT.lock().unwrap_or_else(|e| e.into_inner())
}

/// Struct field accessors once optimized: unboxed reads and writes, same results and errors.
#[test]
fn optimized_struct_fields() {
    run(r#"
      const m = new cairo_matrix_t();
      const p = new _graphene_point_t();
      const l = new lconv();
      const t = new tm();
      const year = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(t), "tm_year").get;
      function hot(i) {
        m.xx = i + 0.5;
        eq(m.xx, i + 0.5, "double field");
        m.x0 = i;
        eq(m.x0, i, "double field set from an int");
        p.x = i + 0.25;
        eq(p.x, i + 0.25, "float field");
        l.int_frac_digits = (i % 200) - 100;
        eq(l.int_frac_digits, (i % 200) - 100, "char field");
        l.int_frac_digits = 300;
        eq(l.int_frac_digits, 44, "char fields wrap");
        t.tm_gmtoff = 2 ** 40 + i;
        eq(t.tm_gmtoff, 2 ** 40 + i, "long field");
        t.tm_year = true;
        eq(t.tm_year, 1, "bool into an int field");
        t.tm_year = 7n;
        eq(t.tm_year, 7, "bigint into an int field");
        let threw = false;
        try { year.call(m); } catch (e) { threw = /not a view of this struct/.test(e.message); }
        eq(threw, true, "getter of another struct throws");
        threw = false;
        try { year.call({}); } catch (e) { threw = /not a struct/.test(e.message); }
        eq(threw, true, "getter on a plain object throws");
        threw = false;
        try { t.tm_year = "x"; } catch (e) { threw = /number or bigint/.test(e.message); }
        eq(threw, true, "bad values throw");
      }
      for (let i = 0; i < 30000; i++) hot(i % 1000);
    "#);
}

#[test]
fn constants_and_enums() {
    run(r#"
      eq(G_LOG_LEVEL_WARNING, 16, "enum member");
      eq(GLogLevelFlags.G_LOG_LEVEL_WARNING, 16, "enum object");
      eq(GLogLevelFlags[16], "G_LOG_LEVEL_WARNING", "reverse mapping");
      eq(typeof printf, "function", "lazy function global");
      eq(Object.getOwnPropertyDescriptor(globalThis, "printf") !== undefined, true, "memoized");
      eq(typeof Math.max, "function", "builtins still win");
    "#);
}

#[test]
fn glib_main_loop() {
    let _guard = default_context();
    run(r#"
      const loop = g_main_loop_new(null, 0);
      let n = 0;
      g_idle_add(() => { n++; if (n === 5) { g_main_loop_quit(loop); return 0; } return 1; }, null);
      g_main_loop_run(loop);
      g_main_loop_unref(loop);
      eq(n, 5, "idle callbacks");
    "#);
}

#[test]
fn bitfields_match_the_c_layout() {
    run(r#"
      // struct _GHookList { gulong seq_id; guint hook_size : 16; guint is_setup : 1; ... }
      const hooks = new _GHookList();
      hooks.hook_size = 300;
      eq([hooks.hook_size, hooks.is_setup], [300, 0], "bitfield write/read");
      g_hook_list_init(hooks, 64);
      eq([hooks.hook_size, hooks.is_setup], [64, 1], "bitfields written by C");
      g_hook_list_clear(hooks);
    "#);
}

#[test]
fn strings_ownership() {
    run(r#"
      eq(typeof g_get_user_name(), "string", "const char* returns are strings");
      const dup = g_strdup("owned");
      eq(dup instanceof interop.Pointer, true, "char* returns stay Pointers");
      eq(interop.stringFromCString(dup), "owned", "read owned string");
      g_free(dup);

      // interop.cstring outlives the call, unlike temporary strings
      const src = interop.cstring("77tail");
      const end = new interop.Reference(interop.types.pointer, null);
      eq(strtol(src, end, 10), 77, "strtol");
      eq(interop.stringFromCString(end.value), "tail", "endptr into a cstring");
    "#);
}

#[test]
fn string_from_cstring_encodings() {
    run(r#"
      const ascii = g_strdup("plain ascii");
      eq(interop.stringFromCString(ascii), "plain ascii", "ascii");
      eq(interop.stringFromCString(ascii, 5), "plain", "explicit length");
      g_free(ascii);
      const utf8 = g_strdup("caf\u00e9 \u65e5\u672c \ud83d\ude00");
      eq(interop.stringFromCString(utf8), "caf\u00e9 \u65e5\u672c \ud83d\ude00", "utf-8");
      g_free(utf8);
      const bad = interop.alloc(4);
      memcpy(bad, new Uint8Array([0x61, 0xff, 0x62, 0]), 4);
      eq(interop.stringFromCString(bad), "a\ufffdb", "invalid utf-8 is replaced");
      const big = "x".repeat(70000);
      const dup = g_strdup(big);
      eq(interop.stringFromCString(dup) === big, true, "large ascii");
      g_free(dup);
    "#);
}

#[test]
fn libcrypto_sha256() {
    run(r#"
      const md = new Uint8Array(SHA256_DIGEST_LENGTH);
      SHA256(new TextEncoder().encode("abc"), 3, md);
      eq(Array.from(md, (b) => b.toString(16).padStart(2, "0")).join(""),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad", "SHA256(abc)");
    "#);
}

#[test]
fn promises_resolve_inside_native_main_loops() {
    let _guard = default_context();
    run_loop(
        r#"
      const loop = g_main_loop_new(null, 0);
      let resolved = false;
      g_idle_add(() => {
        // microtasks queued from a C -> JS callback run from the main loop
        Promise.resolve().then(() => { resolved = true; g_main_loop_quit(loop); });
        return 0;
      }, null);
      g_main_loop_run(loop);
      g_main_loop_unref(loop);
      eq(resolved, true, "promise resolved while g_main_loop_run was blocking");
    "#,
    )
    .unwrap();
}

#[test]
fn callbacks_from_other_threads_run_on_the_js_thread() {
    run_loop(
        r#"
      nativescript.ref();
      const js = g_thread_self().toString();
      let calls = 0;
      const t = g_thread_new("worker", () => {
        calls++;
        eq(g_thread_self().toString(), js, "same thread");
        nativescript.unref();
        return null;
      }, null);
      setTimeout(() => eq(calls, 1, "called"), 50);
    "#,
    )
    .unwrap();
}

#[test]
fn zero_copy_buffers() {
    run(r#"
      // C memory seen from JS without copies, and JS memory seen from C
      const mem = g_malloc0(8);
      const bytes = new Uint8Array(interop.bufferFromData(mem, 8, g_free)); // owned: g_free on GC
      memset(mem, 7, 4);
      eq(Array.from(bytes), [7, 7, 7, 7, 0, 0, 0, 0], 'C writes visible in JS');
      bytes[5] = 42;
      eq(new interop.Reference(interop.types.uint8, mem.add(5)).value, 42, 'JS writes visible in C');

      const js = new Float64Array([1.5, 2.5]);
      const view = new Float64Array(interop.bufferFromData(interop.handleof(js), 16));
      view[0] = 9;
      eq(js[0], 9, 'same memory both ways');
      eq(interop.handleof(js).toBigInt(), interop.handleof(view).toBigInt(), 'same address');
    "#);
}

#[test]
fn gvariant_dict_keys_stay_data() {
    run(r#"
      const v = g_variant_parse(null, '{"__proto__": <{"polluted": <1>}>, "a": <2>}', null, null, null);
      const o = g_variant_unpack(v);
      g_variant_unref(v);
      eq(Object.getPrototypeOf(o) === Object.prototype, true, "prototype kept");
      eq(Object.keys(o), ["__proto__", "a"], "keys");
      eq(o.polluted, undefined, "no inherited keys");
    "#);
}

/// Hot call sites get V8 fast API calls once optimized; results and errors must match.
#[test]
fn optimized_fast_calls() {
    run(r#"
      const buf = new Uint8Array([3, 1, 2, 0]);
      const hello = interop.alloc(6);
      new Uint8Array(interop.bufferFromData(hello, 6)).set([104, 101, 108, 108, 111, 0]);
      function hot(i) {
        eq(abs(-i), i, "abs(number)");
        eq(abs(-7n), 7, "abs(bigint)");
        eq(fabs(-i - 0.5), i + 0.5, "fabs");
        eq(toupper(97), 65, "toupper");
        eq(g_str_hash("héllo") === g_str_hash("héllo"), true, "char* from a JS string");
        eq(g_str_equal("hello", hello), 1, "string vs Pointer");
        eq(g_str_equal(buf.subarray(3), ""), 1, "typed array as pointer");
        eq(memcmp(buf, buf, 4), 0, "buffers");
        let threw = false;
        try { abs("x"); } catch (e) { threw = /number or bigint/.test(e.message); }
        eq(threw, true, "bad args throw");
        threw = false;
        try { abs(); } catch (e) { threw = /expects 1 argument/.test(e.message); }
        eq(threw, true, "arity is checked");
        const ref = new interop.Reference(interop.types.int32, i);
        eq(memcmp(ref, ref, 4), 0, "Reference takes the full marshalling");
        eq(g_str_equal(long, long + ""), 1, "strings past the stack buffer");
        // C calling back into JS (with allocations) from inside a fast call
        // (the microtask checkpoint source may be dispatched first)
        const before = dispatched;
        for (let n = 0; dispatched === before && n < 4; n++) g_main_context_iteration(ctx, 0);
        eq(dispatched, before + 1, "source dispatched");
        // Pointer methods with fast overloads
        const p = new interop.Pointer(4096 + i);
        eq(p.toNumber(), 4096 + i, "toNumber");
        eq(p.toBigInt(), BigInt(4096 + i), "toBigInt");
        eq(p.equals(4096 + i) && p.equals(p.add(0)) && !p.equals(null) && !p.equals("x"), true, "equals");
        eq(p.add(8).subtract(8).toNumber(), 4096 + i, "add / subtract");
        threw = false;
        try { p.toNumber.call({}); } catch (e) { threw = /not an interop.Pointer/.test(e.message); }
        eq(threw, true, "toNumber on a non-Pointer throws");
      }
      const long = "x".repeat(2000);
      const ctx = g_main_context_new();
      const source = g_idle_source_new();
      let dispatched = 0;
      g_source_set_callback(source, () => {
        new Array(100).fill({});
        dispatched++;
        return 1;
      }, null, null);
      g_source_attach(source, ctx);
      for (let i = 0; i < 30000; i++) hot(i % 1000);
      g_source_destroy(source);
      g_main_context_unref(ctx);
      interop.free(hello);
    "#);
}
