//! On the system's own C APIs.

use crate::{run};

/// Struct field accessors once optimized: unboxed reads and writes, same results and errors.
#[test]
fn optimized_struct_fields() {
    run(r#"
      const m = new ArkUI_AccessibleRangeInfo();
      const p = new OH_Pixelmap_HdrStaticMetadata();
      const l = new lconv();
      const t = new tm();
      const year = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(t), "tm_year").get;
      function hot(i) {
        m.min = i + 0.5;
        eq(m.min, i + 0.5, "double field");
        m.max = i;
        eq(m.max, i, "double field set from an int");
        p.maxLuminance = i + 0.25;
        eq(p.maxLuminance, i + 0.25, "float field");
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
      eq(ARKUI_COLOR_STRATEGY_AVERAGE, 1, "enum member");
      eq(ArkUI_ColorStrategy.ARKUI_COLOR_STRATEGY_AVERAGE, 1, "enum object");
      eq(ArkUI_ColorStrategy.AVERAGE, 1, "short member name");
      eq(ArkUI_ColorStrategy[1], "ARKUI_COLOR_STRATEGY_AVERAGE", "reverse mapping");
      eq(typeof printf, "function", "lazy function global");
      eq(Object.getOwnPropertyDescriptor(globalThis, "printf") !== undefined, true, "memoized");
      eq(typeof Math.max, "function", "builtins still win");
    "#);
}

#[test]
fn bitfields_match_the_c_layout() {
    run(r#"
      // struct tcphdr { ...; u_int8_t th_x2 : 4, th_off : 4; ... }
      const header = new tcphdr();
      header.th_off = 5;
      header.th_x2 = 2;
      eq([header.th_off, header.th_x2], [5, 2], "bitfield write/read");
      const bytes = new Uint8Array(interop.bufferFromData(interop.handleof(header), 13));
      eq(bytes[12], 0x52, "bitfields as C reads them");
      bytes[12] = 0xa1;
      eq([header.th_off, header.th_x2], [10, 1], "bitfields as C writes them");
    "#);
}
