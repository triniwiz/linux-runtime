//! End to end tests against the metadata produced by `metadata-generator/tests/test-mdg-executable.sh`
//! or `harmonyos/scripts/generate-metadata.sh` (skipped when missing).

use nativescript_runtime::{MetaFile, Runtime};
use std::path::PathBuf;

#[path = "../common/mod.rs"]
mod common;
#[cfg(not(target_env = "ohos"))]
mod linux;
#[cfg(target_env = "ohos")]
mod ohos;

fn runtime() -> Option<Runtime> {
    let path = std::env::var_os("NS_TEST_METADATA")
        .map(PathBuf::from)
        .unwrap_or_else(common::metadata);
    if !path.exists() {
        eprintln!("skipping: {} not found", path.display());
        return None;
    }
    Some(Runtime::new(MetaFile::open(path).unwrap()).unwrap())
}

const PRELUDE: &str = r#"
function eq(actual, expected, what) {
  const str = (v) => JSON.stringify(v, (_, x) => (typeof x === 'bigint' ? `${x}n` : x));
  const a = str(actual), e = str(expected);
  if (a !== e) throw new Error(`${what}: expected ${e}, got ${a}`);
}
"#;

fn run(source: &str) {
    let Some(mut rt) = runtime() else { return };
    rt.run_script(&format!("{PRELUDE}\n{source}"), "test.js")
        .unwrap();
}

#[test]
fn fast_paths_match_the_v8_layout() {
    let Some(rt) = runtime() else { return };
    // a V8 update that moves the fields read in place turns them all off
    assert!(rt.fast_paths(), "the V8 value layout probe failed: update runtime/src/tagged.rs");
}

// HarmonyOS's x86_64 libc computes this for another format
#[cfg(not(all(target_arch = "x86_64", target_env = "ohos")))]
#[test]
fn long_double() {
    run(r#"eq(sqrtl(2.25), 1.5, "long double");"#);
}

#[test]
fn primitives_and_strings() {
    run(r#"
      eq(strlen("hello"), 5, "strlen");
      eq(abs(-3), 3, "abs");
      eq(atoll("9007199254740993"), 9007199254740993n, "64-bit results beyond 2^53 are BigInts");
      eq(fabs(-1.5), 1.5, "fabs");
      eq(toupper("a".charCodeAt(0)), "A".charCodeAt(0), "toupper");
      const p = getenv("PATH");
      eq(p instanceof interop.Pointer, true, "char* returns a Pointer");
      eq(interop.stringFromCString(p).length > 0, true, "stringFromCString");
      eq(getenv("NS_DEFINITELY_NOT_SET"), null, "NULL is null");
    "#);
}

#[test]
fn variadic_functions() {
    run(r#"
      const buf = interop.alloc(64);
      const n = snprintf(buf, 64, "%s|%d|%.2f|%lld|%c", "x", -7, 0.5, 1234567890123, 65);
      eq(interop.stringFromCString(buf), "x|-7|0.50|1234567890123|A", "snprintf");
      eq(n, 25, "snprintf result");
      snprintf(buf, 64, "%p", null);
      const nil = interop.stringFromCString(buf);
      // more integer arguments than registers: libffi
      snprintf(buf, 64, "%d %d %d %d %d %d %d", 1, 2, 3, 4, 5, 6, 7);
      eq(interop.stringFromCString(buf), "1 2 3 4 5 6 7", "stack arguments");
      for (let i = 0; i < 20000; i++) {
        snprintf(buf, 64, "%s %u %.1f %p %d", "caf\u00e9", 4000000000, i + 0.5, null, true);
        if (i % 5000 === 0) {
          eq(interop.stringFromCString(buf), `caf\u00e9 4000000000 ${i}.5 ${nil} 1`, "mixed variadic arguments");
        }
      }
    "#);
}

#[test]
fn references_and_structs() {
    run(r#"
      const src = strdup("42rest");
      const end = new interop.Reference(interop.types.pointer, null);
      eq(strtol(src, end, 10), 42, "strtol");
      eq(interop.stringFromCString(end.value), "rest", "out param");
      free(src);

      const r = new interop.Reference(interop.types.int32, 5);
      eq(r.value, 5, "reference value");
      r.value = 7;
      eq(r.value, 7, "reference write");

      eq(div(17, 5), { quot: 3, rem: 2 }, "struct return");
      eq(div(-17, 5), { quot: -3, rem: -2 }, "struct return, negative fields");
      eq(ldiv(1e15 + 7, 10), { quot: 1e14, rem: 7 }, "16-byte struct return");
      eq(lldiv(-9, 4), { quot: -2, rem: -1 }, "16-byte struct return, negative");
      const t = new tm({ tm_year: 100, tm_mday: 1 });
      eq([t.tm_year, t.tm_mday, t.tm_sec], [100, 1, 0], "struct constructor");
      const secs = new interop.Reference(interop.types.long, 0);
      const out = new tm();
      gmtime_r(secs, out);
      eq([out.tm_year, out.tm_mon, out.tm_mday], [70, 0, 1], "struct pointer copy back");
      eq(interop.sizeof(tm), 56, "sizeof struct");
      eq(interop.sizeof(interop.types.int64), 8, "sizeof type");
    "#);
}

#[test]
fn callbacks() {
    run(r#"
      const nums = new Int32Array([4, 2, 8, 6]);
      let calls = 0;
      qsort(nums, 4, 4, (a, b) => {
        calls++;
        return new interop.Reference(interop.types.int32, a).value - new interop.Reference(interop.types.int32, b).value;
      });
      eq(Array.from(nums), [2, 4, 6, 8], "qsort");
      eq(calls > 0, true, "comparator called");

      // C functions can be passed where function pointers are expected
      const words = [strdup("pear"), strdup("apple"), strdup("fig")];
      const arr = interop.alloc(8 * words.length);
      const view = new BigUint64Array(interop.bufferFromData(arr, 8 * words.length));
      words.forEach((w, i) => (view[i] = w.toBigInt()));
      qsort(arr, words.length, 8, (a, b) =>
        strcmp(new interop.Reference(interop.types.pointer, a).value, new interop.Reference(interop.types.pointer, b).value));
      eq(Array.from(view, (v) => interop.stringFromCString(new interop.Pointer(v))), ["apple", "fig", "pear"], "string sort");
      words.forEach((w) => free(w));
    "#);
}

#[test]
fn uncaught_errors_are_reported() {
    let Some(mut rt) = runtime() else { return };
    let err = rt.run_script("strlen(1, 2)", "err.js").unwrap_err();
    assert!(err.contains("expects 1 argument"), "{err}");
}

#[test]
fn live_struct_views() {
    run(r#"
      // nested fields alias the parent's memory
      const it = new itimerval();
      it.it_value.tv_sec = 5;
      it.it_interval = { tv_sec: 2, tv_usec: 7 };
      eq(it.toJSON(), { it_interval: { tv_sec: 2, tv_usec: 7 }, it_value: { tv_sec: 5, tv_usec: 0 } }, "nested writes");

      // a Reference over existing memory gives a live view
      const mem = interop.alloc(interop.sizeof(tm));
      const view = new interop.Reference(tm, mem).value;
      view.tm_mday = 21;
      eq(new interop.Reference(interop.types.int32, mem.add(12)).value, 21, "view writes memory");

      // views passed to T* are passed by address (C writes are visible)
      const t = new tm();
      gmtime_r(new interop.Reference(interop.types.long, 86400), t);
      eq(t.tm_mday, 2, "pointer aliasing");
      eq(JSON.stringify(div(7, 2)), '{"quot":3,"rem":1}', "toJSON");
    "#);
}

#[test]
fn strings_ownership() {
    run(r#"
      eq(typeof gai_strerror(-2), "string", "const char* returns are strings");
      const dup = strdup("owned");
      eq(dup instanceof interop.Pointer, true, "char* returns stay Pointers");
      eq(interop.stringFromCString(dup), "owned", "read owned string");
      free(dup);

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
      const ascii = strdup("plain ascii");
      eq(interop.stringFromCString(ascii), "plain ascii", "ascii");
      eq(interop.stringFromCString(ascii, 5), "plain", "explicit length");
      free(ascii);
      const utf8 = strdup("caf\u00e9 \u65e5\u672c \ud83d\ude00");
      eq(interop.stringFromCString(utf8), "caf\u00e9 \u65e5\u672c \ud83d\ude00", "utf-8");
      free(utf8);
      const bad = interop.alloc(4);
      memcpy(bad, new Uint8Array([0x61, 0xff, 0x62, 0]), 4);
      eq(interop.stringFromCString(bad), "a\ufffdb", "invalid utf-8 is replaced");
      const big = "x".repeat(70000);
      const dup = strdup(big);
      eq(interop.stringFromCString(dup) === big, true, "large ascii");
      free(dup);
    "#);
}

#[test]
fn explicit_callbacks_and_release() {
    run(r#"
      const cmp = (a, b) => new interop.Reference(interop.types.int32, a).value - new interop.Reference(interop.types.int32, b).value;
      const fp = interop.callback(cmp, { returns: interop.types.int32, args: [interop.types.pointer, interop.types.pointer] });
      eq(fp instanceof interop.Pointer, true, "callback pointer");
      const nums = new Int32Array([3, 1, 2]);
      qsort(nums, 3, 4, fp);
      eq(Array.from(nums), [1, 2, 3], "explicit callback");
      eq(interop.release(cmp), 1, "release frees the closure");
      eq(interop.release(cmp), 0, "nothing left");
    "#);
}

fn run_loop(source: &str) -> Result<(), String> {
    let Some(mut rt) = runtime() else {
        return Ok(());
    };
    rt.run_script(&format!("{PRELUDE}\n{source}"), "loop.js")?;
    rt.run_event_loop()
}

#[test]
fn timers_and_microtasks() {
    run_loop(
        r#"
      const order = [];
      setTimeout(() => order.push("t10"), 10);
      setTimeout(() => order.push("t0"), 0);
      Promise.resolve().then(() => order.push("micro"));
      let n = 0;
      const iv = setInterval(() => { if (++n === 3) clearInterval(iv); }, 1);
      clearTimeout(setTimeout(() => order.push("cancelled"), 1));
      setTimeout(() => {
        eq(order, ["micro", "t0", "t10"], "order");
        eq(n, 3, "interval");
      }, 30);
    "#,
    )
    .unwrap();
}

#[test]
fn callbacks_from_other_threads_run_on_the_js_thread() {
    run_loop(
        r#"
      nativescript.ref();
      const js = pthread_self().toString();
      let calls = 0;
      const thread = interop.alloc(8);
      pthread_create(thread, null, () => {
        calls++;
        eq(pthread_self().toString(), js, "same thread");
        nativescript.unref();
        return null;
      }, null);
      setTimeout(() => eq(calls, 1, "called"), 50);
    "#,
    )
    .unwrap();
}

#[test]
fn unhandled_rejections_fail() {
    assert!(run_loop("Promise.reject(new Error('x'))").is_err());
    assert!(run_loop("setTimeout(() => Promise.reject(new Error('y')), 1)").is_err());
    assert!(run_loop("Promise.reject(new Error('z')).catch(() => {})").is_ok());
}

#[test]
fn zero_copy_buffers() {
    run(r#"
      // C memory seen from JS without copies, and JS memory seen from C
      const mem = calloc(1, 8);
      const bytes = new Uint8Array(interop.bufferFromData(mem, 8, free)); // owned: free on GC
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
        eq(strlen("héllo"), 6, "char* from a JS string");
        eq(strcmp("hello", hello), 0, "string vs Pointer");
        eq(strcmp(buf.subarray(3), ""), 0, "typed array as pointer");
        eq(memcmp(buf, buf, 4), 0, "buffers");
        let threw = false;
        try { abs("x"); } catch (e) { threw = /number or bigint/.test(e.message); }
        eq(threw, true, "bad args throw");
        threw = false;
        try { abs(); } catch (e) { threw = /expects 1 argument/.test(e.message); }
        eq(threw, true, "arity is checked");
        const ref = new interop.Reference(interop.types.int32, i);
        eq(memcmp(ref, ref, 4), 0, "Reference takes the full marshalling");
        eq(strcmp(long, long + ""), 0, "strings past the stack buffer");
        // C calling back into JS (with allocations) from inside a fast call
        const before = dispatched;
        qsort(two, 2, 4, compare);
        eq(dispatched > before, true, "called back");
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
      const two = new Int32Array(2);
      let dispatched = 0;
      const compare = interop.callback(() => {
        new Array(100).fill({});
        dispatched++;
        return 0;
      }, { returns: interop.types.int32, args: [interop.types.pointer, interop.types.pointer] });
      for (let i = 0; i < 30000; i++) hot(i % 1000);
      interop.free(hello);
    "#);
}

#[test]
fn strings_of_every_length() {
    run(r##"
      // char* arguments: every length and non-ASCII position around a machine word, and around the size of the stack copy
      const encoder = new TextEncoder();
      const received = (text) => {
        const copy = strdup(text);
        const bytes = encoder.encode(text);
        // up to the first NUL, as C reads it
        const end = bytes.indexOf(0) < 0 ? bytes.length : bytes.indexOf(0);
        const seen = new Uint8Array(interop.bufferFromData(copy, end + 1));
        const same = seen[end] === 0 && strlen(text) === end && bytes.subarray(0, end).every((b, i) => seen[i] === b);
        free(copy);
        return same;
      };
      const alphabet = 'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMN';
      const texts = [];
      for (let n = 0; n <= alphabet.length; n++) {
        const text = alphabet.slice(0, n);
        texts.push(text);
        for (let i = 0; i < n; i++) for (const c of ['\x7f', '\x80', '\xff', '\0', '\u4e16']) texts.push(text.slice(0, i) + c + text.slice(i + 1));
      }
      for (const n of [499, 500, 507, 508, 509, 510, 511, 512, 513, 1000, 1015, 1023, 1024, 1025, 5000]) texts.push('x'.repeat(n), 'x'.repeat(n - 1) + 'é', 'é'.repeat(n));
      for (let round = 0; round < 3; round++) {
        const wrong = texts.filter((text) => !received(text));
        eq(wrong.slice(0, 3), [], 'strings reach C unchanged');
      }
      // two in one call
      for (let n = 0; n <= 520; n += n < 40 ? 1 : 32) {
        const [a, b] = ['x'.repeat(n), 'é'.repeat(n >> 1)];
        eq([strcmp(a + 'a', a + 'b') < 0, strcmp(a, `${a}`), strcmp(b, 'é'.repeat(n >> 1)), strcmp(b + a, b + a + 'c') < 0], [true, 0, 0, true], `two strings of ${n}`);
      }
    "##);
}
