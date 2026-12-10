//! In-place reads of V8 values for the hottest checks (Smis, numbers, oddballs,
//! interop Pointers, Externals, callback arguments), using the 64-bit layout without
//! pointer compression. [`Layout::probe`] checks it against the V8 API when an isolate
//! starts; when it doesn't match, callers use the API instead.

use std::cell::Cell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

const MAP_INSTANCE_TYPE: usize = 12;
const MAP_INOBJECT_START: usize = 9;
const HEAP_NUMBER_VALUE: usize = 8;
const EXTERNAL_VALUE: usize = 24;
/// Internal field `i`'s tagged payload is at `EMBEDDER_FIELDS + i * EMBEDDER_FIELD_SIZE`,
/// as V8's inline `Object::GetInternalField` reads it (v8-internal.h)
const EMBEDDER_FIELDS: usize = 32;
/// Words the owner field adds to an interop object, before its in-object properties.
const OWNER_WORDS: usize = EMBEDDER_FIELD_SIZE / 8;
const EMBEDDER_FIELD_SIZE: usize = 16;
const ODDBALL_TYPE: u16 = 0x83;
const FIRST_NONSTRING_TYPE: u16 = 0x80;
const STRING_REPRESENTATION: u16 = 0x7;
/// representation and encoding of a sequential one-byte string
const SEQ_ONE_BYTE: u16 = 0x8;
const STRING_LENGTH: usize = 12;
const SEQ_STRING_CHARS: usize = 16;
const CONS_STRING: u16 = 0x1;
const THIN_STRING: u16 = 0x5;

/// `FunctionCallbackInfo` slots (v8-function-callback.h).
const INFO_ARGC: usize = 0;
const INFO_ISOLATE: usize = 5;
const INFO_RETURN_VALUE: usize = 6;
const INFO_RECEIVER: usize = 9;
const INFO_FIRST_ARG: usize = 10;

pub struct Layout {
    undefined: usize,
    null: usize,
    true_value: usize,
    false_value: usize,
    heap_number_map: usize,
    /// handle slot of the interop.Pointer prototype instance: maps can move
    pointer_proto: *const usize,
    /// `FunctionCallbackInfo` matches the slots above
    callback_info: bool,
    /// interop objects with another prototype (GObjects) are recognized by their layout
    other_maps: bool,
    /// sequential one-byte strings are read in place
    seq_strings: bool,
}

/// Tagged value in a handle slot.
#[inline(always)]
pub fn word(v: v8::Local<v8::Value>) -> usize {
    unsafe { *(&*v as *const v8::Value as *const usize) }
}

#[inline(always)]
fn is_smi(w: usize) -> bool {
    w & 1 == 0
}

#[inline(always)]
fn smi(w: usize) -> i32 {
    ((w as i64) >> 32) as i32
}

#[inline(always)]
fn smi_word(v: i32) -> usize {
    ((v as i64) << 32) as usize
}

#[inline(always)]
pub fn smi_value_word(v: u32) -> usize {
    smi_word(v as i32)
}

/// Value of a field written by [`smi_value_word`]; 0 for one never written (undefined).
#[inline(always)]
pub fn smi_value(w: usize) -> u32 {
    if is_smi(w) {
        smi(w) as u32
    } else {
        0
    }
}

#[inline(always)]
unsafe fn field<T: Copy>(w: usize, offset: usize) -> T {
    unsafe { ((w - 1 + offset) as *const T).read() }
}

#[inline(always)]
unsafe fn map(w: usize) -> usize {
    unsafe { field(w, 0) }
}

#[inline(always)]
unsafe fn instance_type(w: usize) -> u16 {
    unsafe { field(map(w), MAP_INSTANCE_TYPE) }
}

/// What a JS value is, as far as argument conversion cares.
#[derive(Clone, Copy)]
pub enum Value {
    /// Smi
    Int(i32),
    Number(f64),
    Bool(bool),
    Null,
    Undefined,
    /// interop.Pointer address
    Pointer(usize),
    /// flat string: written without creating handles
    FlatString,
    /// anything else, including strings that need flattening
    Other,
}

impl Layout {
    #[inline(always)]
    pub fn classify(&self, v: v8::Local<v8::Value>) -> Value {
        let w = word(v);
        if is_smi(w) {
            return Value::Int(smi(w));
        }
        if w == self.undefined {
            return Value::Undefined;
        }
        if w == self.null {
            return Value::Null;
        }
        if w == self.true_value {
            return Value::Bool(true);
        }
        if w == self.false_value {
            return Value::Bool(false);
        }
        unsafe {
            let m = map(w);
            if m == self.heap_number_map {
                return Value::Number(f64::from_bits(field(w, HEAP_NUMBER_VALUE)));
            }
            if let Some(a) = self.interop_address(w, m) {
                return Value::Pointer(a);
            }
            let t: u16 = field(m, MAP_INSTANCE_TYPE);
            if t < FIRST_NONSTRING_TYPE {
                let r = t & STRING_REPRESENTATION;
                if r != CONS_STRING && r != THIN_STRING {
                    return Value::FlatString;
                }
            }
        }
        Value::Other
    }

    /// Smi value.
    #[inline(always)]
    pub fn int(v: v8::Local<v8::Value>) -> Option<i32> {
        let w = word(v);
        is_smi(w).then(|| smi(w))
    }

    /// Address of an interop object whose map is that of the instance in `proto_slot`.
    #[inline(always)]
    pub fn instance_address(
        &self,
        v: v8::Local<v8::Value>,
        proto_slot: *const usize,
    ) -> Option<usize> {
        let w = word(v);
        if is_smi(w) || proto_slot.is_null() {
            return None;
        }
        unsafe { (map(w) == map(*proto_slot)).then(|| interop_field_address(w)) }
    }

    /// Address passed for null, undefined, an interop.Pointer or struct view, or a
    /// Reference's storage once it has some (out-parameters).
    #[inline(always)]
    pub fn pointer(&self, v: v8::Local<v8::Value>) -> Option<usize> {
        let w = word(v);
        if w == self.null || w == self.undefined {
            return Some(0);
        }
        if is_smi(w) {
            return None;
        }
        unsafe {
            let m = map(w);
            if let Some(a) = self.interop_address(w, m) {
                return Some(a);
            }
            self.reference_storage(w, m)
        }
    }

    /// Storage address of a Reference (heap object `w` with map `m`), if allocated.
    #[inline(always)]
    unsafe fn reference_storage(&self, w: usize, m: usize) -> Option<usize> {
        unsafe {
            if !self.interop_layout(m) || interop_kind(w) != crate::handles::Kind::Reference as u32 {
                return None;
            }
            let address = interop_field_address(w);
            (address != 0).then_some(address)
        }
    }

    /// Whether map `m` is one of interop objects (`handles` fields), with or without
    /// the owner field.
    #[inline(always)]
    unsafe fn interop_layout(&self, m: usize) -> bool {
        unsafe {
            let pointer_map = map(*self.pointer_proto);
            if !self.other_maps || field::<u16>(m, MAP_INSTANCE_TYPE) != field::<u16>(pointer_map, MAP_INSTANCE_TYPE) {
                return false;
            }
            let start = field::<u8>(m, MAP_INOBJECT_START);
            let pointer = field::<u8>(pointer_map, MAP_INOBJECT_START);
            start == pointer || start as usize == pointer as usize + OWNER_WORDS
        }
    }

    /// Address of an interop.Pointer or struct view (heap object `w` with map `m`).
    #[inline(always)]
    unsafe fn interop_address(&self, w: usize, m: usize) -> Option<usize> {
        unsafe {
            let pointer_map = map(*self.pointer_proto);
            if m == pointer_map {
                return Some(interop_field_address(w));
            }
            // GObjects are interop.Pointers and struct views with their class's prototype:
            // the same embedder fields, in other maps
            if self.interop_layout(m) {
                let kind = interop_kind(w);
                if kind == crate::handles::Kind::Pointer as u32 || kind == crate::handles::Kind::Struct as u32 {
                    return Some(interop_field_address(w));
                }
            }
            None
        }
    }

    /// Latin-1 characters of a sequential one-byte string, valid until V8 allocates.
    #[inline(always)]
    pub fn latin1<'a>(&self, v: v8::Local<'a, v8::Value>) -> Option<&'a [u8]> {
        let w = word(v);
        if !self.seq_strings || is_smi(w) {
            return None;
        }
        unsafe {
            let t = instance_type(w);
            (t < FIRST_NONSTRING_TYPE && t & 0xf == SEQ_ONE_BYTE).then(|| {
                let len = field::<u32>(w, STRING_LENGTH) as usize;
                std::slice::from_raw_parts((w - 1 + SEQ_STRING_CHARS) as *const u8, len)
            })
        }
    }

    #[inline(always)]
    pub fn callback_info(&self) -> bool {
        self.callback_info
    }

    /// Whether interop objects with other prototypes (GObjects, owned Pointers) take
    /// the raw paths.
    pub fn other_maps(&self) -> bool {
        self.other_maps
    }

    #[inline(always)]
    pub fn null_word(&self) -> usize {
        self.null
    }

    #[inline(always)]
    pub fn bool_word(&self, b: bool) -> usize {
        if b {
            self.true_value
        } else {
            self.false_value
        }
    }

    /// Checks the layout against the V8 API. `pointer` makes an interop.Pointer, with
    /// an owner when asked.
    pub fn probe<'s>(
        scope: &mut v8::PinScope<'s, '_>,
        pointer_proto: *const usize,
        pointer: impl Fn(&mut v8::PinScope<'s, '_>, usize, bool) -> Option<v8::Local<'s, v8::Object>>,
    ) -> Option<Layout> {
        if cfg!(not(target_pointer_width = "64")) || pointer_proto.is_null() {
            return None;
        }
        for n in [0, 1, -1, 42, i32::MIN, i32::MAX] {
            let w = word(v8::Integer::new(scope, n).into());
            if !is_smi(w) || smi(w) != n || smi_word(n) != w {
                return None;
            }
        }
        let undefined = word(v8::undefined(scope).into());
        let null = word(v8::null(scope).into());
        let true_value = word(v8::Boolean::new(scope, true).into());
        let false_value = word(v8::Boolean::new(scope, false).into());
        let oddballs = [undefined, null, true_value, false_value];
        for (i, w) in oddballs.iter().enumerate() {
            if is_smi(*w)
                || unsafe { instance_type(*w) } != ODDBALL_TYPE
                || oddballs[i + 1..].contains(w)
            {
                return None;
            }
        }
        let heap_number_map = unsafe { map(word(v8::Number::new(scope, 1.5).into())) };
        for n in [1.5, -0.0, 1e300, 4503599627370497.0] {
            let w = word(v8::Number::new(scope, n).into());
            if is_smi(w)
                || unsafe { map(w) } != heap_number_map
                || unsafe { field::<u64>(w, HEAP_NUMBER_VALUE) } != n.to_bits()
            {
                return None;
            }
        }
        let flat = v8::String::new(scope, "nativescript").unwrap();
        let cons = v8::Script::compile(
            scope,
            v8::String::new(scope, "(s => s + s)('abcdefghijklmnop'.slice(1))").unwrap(),
            None,
        )
        .and_then(|s| s.run(scope))?;
        let mut layout = Layout {
            undefined,
            null,
            true_value,
            false_value,
            heap_number_map,
            pointer_proto,
            callback_info: false,
            other_maps: false,
            seq_strings: true,
        };
        layout.seq_strings = probe_strings(scope, &layout);
        if !matches!(
            layout.classify(v8::Integer::new(scope, -5).into()),
            Value::Int(-5)
        ) || !matches!(layout.classify(flat.into()), Value::FlatString)
            || !cons.is_string()
            || !matches!(layout.classify(cons), Value::Other)
        {
            return None;
        }
        let object = v8::Object::new(scope);
        if !matches!(layout.classify(object.into()), Value::Other) {
            return None;
        }
        for address in [0x7f12_3456_7890usize, 0x10] {
            let p = pointer(scope, address, false)?;
            match layout.classify(p.into()) {
                Value::Pointer(a) if a == address => {}
                _ => return None,
            }
            unsafe { set_object_address(&p, address + 2) };
            let read = unsafe {
                crate::handles::api_field(&p, 1) as u64 | (crate::handles::api_field(&p, 2) as u64) << 32
            };
            if read != (address + 2) as u64 {
                return None;
            }
        }
        layout.other_maps = true;
        layout.other_maps = (|| {
            let p = pointer(scope, 0x7f12_3456_7890, false)?;
            let owned = pointer(scope, 0x7f12_3456_7891, true)?;
            let proto = v8::Object::new(scope);
            p.set_prototype(scope, proto.into())?;
            owned.set_prototype(scope, proto.into())?;
            let plain = v8::Object::new(scope);
            plain.set_prototype(scope, proto.into())?;
            (matches!(layout.classify(p.into()), Value::Pointer(0x7f12_3456_7890))
                && matches!(layout.classify(owned.into()), Value::Pointer(0x7f12_3456_7891))
                && matches!(layout.classify(plain.into()), Value::Other))
            .then_some(())
        })()
        .is_some();
        let external = v8::External::new(scope, 0x7f00_1234_5678usize as *mut c_void);
        if unsafe { field::<usize>(word(external.into()), EXTERNAL_VALUE) } != 0x7f00_1234_5678 {
            return None;
        }
        RAW_EXTERNALS.store(true, Ordering::Relaxed);
        RAW_FIELDS.store(true, Ordering::Relaxed);
        let callback_info = probe_callback_info(scope);
        Some(Layout {
            callback_info,
            ..layout
        })
    }
}

/// Externals and internal fields don't depend on the isolate: set by the first
/// successful probe.
static RAW_EXTERNALS: AtomicBool = AtomicBool::new(false);
static RAW_FIELDS: AtomicBool = AtomicBool::new(false);

#[inline(always)]
pub fn raw_fields() -> bool {
    RAW_FIELDS.load(Ordering::Relaxed)
}

/// Value of a `v8::External`.
#[inline(always)]
pub fn external_value(v: v8::Local<v8::Value>) -> *mut c_void {
    if RAW_EXTERNALS.load(Ordering::Relaxed) {
        unsafe { field(word(v), EXTERNAL_VALUE) }
    } else {
        let ext: v8::Local<v8::External> = unsafe { v8::Local::cast_unchecked(v) };
        ext.value()
    }
}

#[inline(always)]
fn object_word(o: &v8::Object) -> usize {
    unsafe { *(o as *const v8::Object as *const usize) }
}

/// Internal field `index` of an object that has it, a Smi; only once [`raw_fields`].
#[inline(always)]
pub unsafe fn object_field(o: &v8::Object, index: usize) -> u32 {
    smi_value(unsafe { field(object_word(o), EMBEDDER_FIELDS + EMBEDDER_FIELD_SIZE * index) })
}

/// Writes a Smi to internal field `index`; Smis need no write barrier.
#[inline(always)]
pub unsafe fn set_object_field(o: &v8::Object, index: usize, value: u32) {
    let w = object_word(o);
    unsafe { ((w - 1 + EMBEDDER_FIELDS + EMBEDDER_FIELD_SIZE * index) as *mut usize).write(smi_value_word(value)) };
}

/// Writes an interop object's address (`handles` fields 1 and 2).
#[inline(always)]
pub unsafe fn set_object_address(o: &v8::Object, address: usize) {
    unsafe {
        set_object_field(o, 1, address as u64 as u32);
        set_object_field(o, 2, ((address as u64) >> 32) as u32);
    }
}

#[inline(always)]
unsafe fn interop_kind(w: usize) -> u32 {
    smi_value(unsafe { field(w, EMBEDDER_FIELDS) }) & 3
}

#[inline(always)]
unsafe fn interop_field_address(w: usize) -> usize {
    unsafe {
        let low = smi_value(field(w, EMBEDDER_FIELDS + EMBEDDER_FIELD_SIZE)) as u64;
        let high = smi_value(field(w, EMBEDDER_FIELDS + 2 * EMBEDDER_FIELD_SIZE)) as u64;
        (low | high << 32) as usize
    }
}

/// Raw `FunctionCallbackInfo` access, valid when [`Layout::callback_info`].
pub mod info {
    use super::*;

    #[inline(always)]
    pub unsafe fn argc(info: *const v8::FunctionCallbackInfo) -> usize {
        unsafe { *(info as *const usize).add(INFO_ARGC) }
    }

    /// Isolate pointer for raw V8 calls.
    #[inline(always)]
    pub unsafe fn raw_isolate(info: *const v8::FunctionCallbackInfo) -> v8::UnsafeRawIsolatePtr {
        unsafe { std::mem::transmute(*(info as *const usize).add(INFO_ISOLATE)) }
    }

    /// Sets the return value to the object in a handle slot.
    #[inline(always)]
    pub unsafe fn set_return_handle(
        info: *const v8::FunctionCallbackInfo,
        slot: *const v8::Object,
    ) {
        unsafe { set_return_word(info, *(slot as *const usize)) };
    }

    /// The isolate, borrowed from its slot.
    #[inline(always)]
    pub unsafe fn isolate(info: *const v8::FunctionCallbackInfo) -> *const v8::Isolate {
        unsafe { (info as *const usize).add(INFO_ISOLATE) as *const v8::Isolate }
    }

    #[inline(always)]
    pub unsafe fn arg<'s>(
        info: *const v8::FunctionCallbackInfo,
        i: usize,
    ) -> v8::Local<'s, v8::Value> {
        unsafe { std::mem::transmute((info as *const usize).add(INFO_FIRST_ARG + i)) }
    }

    /// Argument `i` of a method, the receiver being argument 0: its slot precedes the
    /// arguments'.
    #[inline(always)]
    pub unsafe fn method_arg<'s>(
        info: *const v8::FunctionCallbackInfo,
        i: usize,
    ) -> v8::Local<'s, v8::Value> {
        unsafe { std::mem::transmute((info as *const usize).add(INFO_RECEIVER + i)) }
    }

    /// Sets the return value to a Smi, oddball or other immortal word.
    #[inline(always)]
    pub unsafe fn set_return_word(info: *const v8::FunctionCallbackInfo, w: usize) {
        unsafe { *(info as *mut usize).add(INFO_RETURN_VALUE) = w };
    }

    /// Sets the return value to an int32 (a Smi).
    #[inline(always)]
    pub unsafe fn set_return_int32(info: *const v8::FunctionCallbackInfo, v: i32) {
        unsafe { set_return_word(info, smi_word(v)) };
    }
}

thread_local! {
    static PROBED: Cell<bool> = const { Cell::new(false) };
    static PROBED_ISOLATE: Cell<usize> = const { Cell::new(0) };
}

unsafe extern "C" fn probe_callback(info: *const v8::FunctionCallbackInfo) {
    let args = v8::FunctionCallbackArguments::from_function_callback_info(unsafe { &*info });
    let slot = |i: usize| unsafe { (info as *const usize).add(i) } as *const v8::Value;
    let ok = unsafe { info::argc(info) } == args.length() as usize
        && args.length() == 2
        && slot(INFO_RECEIVER) == &*args.this() as *const v8::Object as *const v8::Value
        && slot(INFO_FIRST_ARG) == &*args.get(0) as *const v8::Value
        && slot(INFO_FIRST_ARG + 1) == &*args.get(1) as *const v8::Value
        && word(args.get(0)) == smi_word(7);
    let mut rv = v8::ReturnValue::from_function_callback_info(unsafe { &*info });
    rv.set_int32(41);
    let set = unsafe { *(info as *const usize).add(INFO_RETURN_VALUE) } == smi_word(41);
    if ok && set {
        unsafe { info::set_return_int32(info, 42) };
    }
    PROBED_ISOLATE.with(|p| p.set(unsafe { *(info as *const usize).add(INFO_ISOLATE) }));
    PROBED.with(|p| p.set(ok && set));
}

fn probe_strings(scope: &mut v8::PinScope, layout: &Layout) -> bool {
    for text in ["nativescript", "", "caf\u{e9} cr\u{e8}me"] {
        let latin1: Vec<u8> = text.chars().map(|c| c as u8).collect();
        for kind in [v8::NewStringType::Normal, v8::NewStringType::Internalized] {
            let Some(s) = v8::String::new_from_utf8(scope, text.as_bytes(), kind) else {
                return false;
            };
            if layout.latin1(s.into()) != Some(&latin1[..]) {
                return false;
            }
        }
    }
    let two_byte = v8::String::new(scope, "\u{20ac}").unwrap();
    layout.latin1(two_byte.into()).is_none()
}

fn probe_callback_info(scope: &mut v8::PinScope) -> bool {
    PROBED.with(|p| p.set(false));
    let Some(f) = v8::Function::builder_raw(probe_callback).build(scope) else {
        return false;
    };
    let recv = v8::Object::new(scope);
    let args = [
        v8::Integer::new(scope, 7).into(),
        v8::String::new(scope, "x").unwrap().into(),
    ];
    let result = f.call(scope, recv.into(), &args);
    let isolate: usize = unsafe { std::mem::transmute(scope.as_raw_isolate_ptr()) };
    PROBED.with(|p| p.get())
        && PROBED_ISOLATE.with(|p| p.get()) == isolate
        && result.is_some_and(|r| word(r) == smi_word(42))
}
