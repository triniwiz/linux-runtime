//! Native `TextEncoder` / `TextDecoder` (WHATWG Encoding), on core's decoders.

use crate::throw_error;
use nativescript_core::text::{Decoder, Encoding};

type Args<'s> = v8::FunctionCallbackArguments<'s>;
type Rv<'s> = v8::ReturnValue<'s, v8::Value>;

// [0] brand, [1] packed decoder state; aligned pointer slots, stored `<< 1`
const FIELDS: usize = 2;
const ENCODER: usize = 0x7e01;
const DECODER: usize = 0x7e02;
const TAG: u16 = 0;

fn get(o: v8::Local<v8::Object>, i: i32) -> usize {
    (unsafe { o.get_aligned_pointer_from_internal_field(i, TAG) } as usize) >> 1
}

fn set(o: v8::Local<v8::Object>, i: i32, v: usize) {
    o.set_aligned_pointer_in_internal_field(i, (v << 1) as *const std::ffi::c_void, TAG);
}

fn str<'s>(scope: &mut v8::PinScope<'s, '_>, s: &str) -> v8::Local<'s, v8::String> {
    v8::String::new(scope, s).unwrap()
}

fn type_error(scope: &mut v8::PinScope<'_, '_>, msg: &str) {
    let msg = str(scope, msg);
    let e = v8::Exception::type_error(scope, msg);
    scope.throw_exception(e);
}

fn branded<'s>(scope: &mut v8::PinScope<'s, '_>, args: &Args<'s>, brand: usize) -> Option<v8::Local<'s, v8::Object>> {
    let this = args.this();
    if this.internal_field_count() == FIELDS && get(this, 0) == brand {
        return Some(this);
    }
    type_error(scope, "Illegal invocation");
    None
}

fn require_new(scope: &mut v8::PinScope<'_, '_>, args: &Args<'_>, name: &str) -> bool {
    if !args.is_construct_call() {
        type_error(scope, &format!("Class constructor {name} cannot be invoked without 'new'"));
    }
    args.is_construct_call()
}

/// WebIDL dictionary: undefined/null are the defaults, anything else must be an object.
fn dictionary<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    value: v8::Local<'s, v8::Value>,
    name: &str,
) -> Result<Option<v8::Local<'s, v8::Object>>, ()> {
    if value.is_null_or_undefined() {
        return Ok(None);
    }
    match v8::Local::<v8::Object>::try_from(value) {
        Ok(o) => Ok(Some(o)),
        Err(_) => {
            type_error(scope, &format!("The \"{name}\" argument must be an object"));
            Err(())
        }
    }
}

fn flag<'s>(scope: &mut v8::PinScope<'s, '_>, dict: Option<v8::Local<'s, v8::Object>>, name: &str) -> Option<bool> {
    let Some(dict) = dict else { return Some(false) };
    let key = str(scope, name);
    Some(dict.get(scope, key.into())?.boolean_value(scope))
}

fn encoder_new<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, _rv: Rv<'s>) {
    if require_new(scope, &args, "TextEncoder") {
        set(args.this(), 0, ENCODER);
    }
}

fn encoder_encoding<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    if branded(scope, &args, ENCODER).is_some() {
        rv.set(str(scope, "utf-8").into());
    }
}

fn encode<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    if branded(scope, &args, ENCODER).is_none() {
        return;
    }
    let input = args.get(0);
    let text = if input.is_undefined() {
        String::new()
    } else {
        let Some(s) = input.to_string(scope) else { return };
        // lone surrogates become U+FFFD
        s.to_rust_string_lossy(scope)
    };
    let len = text.len();
    let store = v8::ArrayBuffer::new_backing_store_from_vec(text.into_bytes()).make_shared();
    let buffer = v8::ArrayBuffer::with_backing_store(scope, &store);
    rv.set(v8::Uint8Array::new(scope, buffer, 0, len).unwrap().into());
}

fn encode_into<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    if branded(scope, &args, ENCODER).is_none() {
        return;
    }
    let Some(text) = args.get(0).to_string(scope) else { return };
    let Ok(dest) = v8::Local::<v8::Uint8Array>::try_from(args.get(1)) else {
        return type_error(scope, "The \"destination\" argument must be an instance of Uint8Array");
    };
    let out: &mut [u8] = match dest.byte_length() {
        0 => &mut [],
        n => unsafe { std::slice::from_raw_parts_mut(dest.data() as *mut u8, n) },
    };
    let mut read = 0;
    let written = text.write_utf8_v2(scope, out, v8::WriteFlags::kReplaceInvalidUtf8, Some(&mut read));
    let result = v8::Object::new(scope);
    for (name, n) in [("read", read), ("written", written)] {
        let key = str(scope, name);
        let value = v8::Number::new(scope, n as f64);
        result.set(scope, key.into(), value.into());
    }
    rv.set(result.into());
}

fn decoder_new<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, _rv: Rv<'s>) {
    if !require_new(scope, &args, "TextDecoder") {
        return;
    }
    let label = if args.get(0).is_undefined() {
        "utf-8".to_owned()
    } else {
        let Some(s) = args.get(0).to_string(scope) else { return };
        s.to_rust_string_lossy(scope)
    };
    let Ok(options) = dictionary(scope, args.get(1), "options") else { return };
    let Some(encoding) = Encoding::for_label(&label) else {
        let msg = str(scope, &format!("The encoding \"{label}\" is not supported"));
        let e = v8::Exception::range_error(scope, msg);
        scope.throw_exception(e);
        return;
    };
    let Some(fatal) = flag(scope, options, "fatal") else { return };
    let Some(ignore_bom) = flag(scope, options, "ignoreBOM") else { return };
    let this = args.this();
    set(this, 0, DECODER);
    set(this, 1, Decoder::new(encoding, fatal, ignore_bom).pack() as usize);
}

fn decoder_state<'s>(scope: &mut v8::PinScope<'s, '_>, args: &Args<'s>) -> Option<(v8::Local<'s, v8::Object>, Decoder)> {
    let this = branded(scope, args, DECODER)?;
    Some((this, Decoder::unpack(get(this, 1) as u32)))
}

fn decoder_encoding<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    if let Some((_, d)) = decoder_state(scope, &args) {
        rv.set(str(scope, d.encoding.name()).into());
    }
}

fn decoder_fatal<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    if let Some((_, d)) = decoder_state(scope, &args) {
        rv.set_bool(d.fatal);
    }
}

fn decoder_ignore_bom<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    if let Some((_, d)) = decoder_state(scope, &args) {
        rv.set_bool(d.ignore_bom);
    }
}

/// An ArrayBuffer, SharedArrayBuffer or view's bytes; detached reads as empty.
fn byte_source<'a>(value: v8::Local<'a, v8::Value>) -> Option<&'a [u8]> {
    let (ptr, len) = if let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(value) {
        (view.data() as *const u8, view.byte_length())
    } else if let Ok(buf) = v8::Local::<v8::ArrayBuffer>::try_from(value) {
        (buf.data().map_or(std::ptr::null(), |p| p.as_ptr() as *const u8), buf.byte_length())
    } else if let Ok(buf) = v8::Local::<v8::SharedArrayBuffer>::try_from(value) {
        let store = buf.get_backing_store();
        (store.data().map_or(std::ptr::null(), |p| p.as_ptr() as *const u8), buf.byte_length())
    } else {
        return None;
    };
    Some(if ptr.is_null() || len == 0 { &[] } else { unsafe { std::slice::from_raw_parts(ptr, len) } })
}

fn decode<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let Some((this, mut decoder)) = decoder_state(scope, &args) else { return };
    let input = args.get(0);
    let bytes = if input.is_undefined() {
        &[][..]
    } else {
        match byte_source(input) {
            Some(b) => b,
            None => {
                return type_error(
                    scope,
                    "The \"input\" argument must be an ArrayBuffer, SharedArrayBuffer or ArrayBufferView",
                )
            }
        }
    };
    let Ok(options) = dictionary(scope, args.get(1), "options") else { return };
    let Some(stream) = flag(scope, options, "stream") else { return };
    let result = decoder.decode(bytes, stream);
    set(this, 1, decoder.pack() as usize);
    match result {
        Ok(text) => match v8::String::new(scope, &text) {
            Some(s) => rv.set(s.into()),
            None => throw_error(scope, "string too long"),
        },
        Err(_) => type_error(scope, &format!("The encoded data was not valid for encoding {}", decoder.encoding.name())),
    }
}

// a macro: V8 callbacks must be fn items, not fn pointers
macro_rules! class {
    ($scope:expr, $name:literal, $ctor:expr, [$(($gname:literal, $getter:expr)),*], [$(($mname:literal, $method:expr)),*]) => {{
        let scope = &mut *$scope;
        let tmpl = v8::FunctionTemplate::new(scope, $ctor);
        tmpl.instance_template(scope).set_internal_field_count(FIELDS);
        let class_name = str(scope, $name);
        tmpl.set_class_name(class_name);
        let proto = tmpl.prototype_template(scope);
        $(
            let key = str(scope, $gname);
            let getter = v8::FunctionTemplate::new(scope, $getter);
            proto.set_accessor_property(key.into(), Some(getter), None, v8::PropertyAttribute::NONE);
        )*
        $(
            let key = str(scope, $mname);
            let method = v8::FunctionTemplate::builder($method)
                .constructor_behavior(v8::ConstructorBehavior::Throw)
                .build(scope);
            proto.set_with_attr(key.into(), method.into(), v8::PropertyAttribute::NONE);
        )*
        let tag = v8::Symbol::get_to_string_tag(scope);
        proto.set_with_attr(tag.into(), class_name.into(), v8::PropertyAttribute::READ_ONLY | v8::PropertyAttribute::DONT_ENUM);
        tmpl.get_function(scope)
    }};
}

/// Defines the two classes on the global object, as `web.js` defines its globals.
pub fn install<'s>(scope: &mut v8::PinScope<'s, '_>) -> Option<()> {
    let encoder = class!(scope, "TextEncoder", encoder_new, [("encoding", encoder_encoding)], [("encode", encode), ("encodeInto", encode_into)])?;
    let decoder = class!(
        scope,
        "TextDecoder",
        decoder_new,
        [("encoding", decoder_encoding), ("fatal", decoder_fatal), ("ignoreBOM", decoder_ignore_bom)],
        [("decode", decode)]
    )?;
    let global = scope.get_current_context().global(scope);
    for (name, value) in [("TextEncoder", encoder), ("TextDecoder", decoder)] {
        let key = str(scope, name);
        global.define_own_property(scope, key.into(), value.into(), v8::PropertyAttribute::DONT_ENUM)?;
    }
    Some(())
}
