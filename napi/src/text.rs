//! Native `TextEncoder` / `TextDecoder` (WHATWG Encoding), on core's decoders.

use crate::js::{cb_args, Js};
use crate::sys::*;
use nativescript_core::text::{Decoder, Encoding};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ffi::{c_void, CString};
use std::ptr::null_mut;

const UNDEFINED: i32 = 0;
const NULL: i32 = 1;
const OBJECT: i32 = 6;
const FUNCTION: i32 = 7;

struct Instance {
    /// None for a TextEncoder
    decoder: Option<Cell<u32>>,
}

thread_local! {
    static LIVE: RefCell<HashSet<usize>> = RefCell::new(HashSet::new());
}

unsafe extern "C" fn finalize(_: napi_env, data: *mut c_void, _: *mut c_void) {
    LIVE.with(|l| l.borrow_mut().remove(&(data as usize)));
    drop(Box::from_raw(data as *mut Instance));
}

fn wrap(js: Js, this: napi_value, instance: Instance) {
    let data = Box::into_raw(Box::new(instance)) as *mut c_void;
    LIVE.with(|l| l.borrow_mut().insert(data as usize));
    unsafe { napi_wrap(js.0, this, data, Some(finalize), null_mut(), null_mut()) };
}

fn instance<'a>(js: Js, this: napi_value, decoder: bool) -> Option<&'a Instance> {
    let mut data = null_mut();
    let found = unsafe { napi_unwrap(js.0, this, &mut data) } == 0
        && LIVE.with(|l| l.borrow().contains(&(data as usize)));
    if found {
        let instance = unsafe { &*(data as *const Instance) };
        if instance.decoder.is_some() == decoder {
            return Some(instance);
        }
    }
    js.clear_exception();
    js.throw_type("Illegal invocation");
    None
}

fn is_construct_call(js: Js, info: napi_callback_info, name: &str) -> bool {
    let mut target = null_mut();
    unsafe { napi_get_new_target(js.0, info, &mut target) };
    if target.is_null() {
        js.throw_type(&format!("Class constructor {name} cannot be invoked without 'new'"));
    }
    !target.is_null()
}

/// WebIDL dictionary: undefined/null are the defaults, anything else must be an object.
fn dictionary(js: Js, value: napi_value, name: &str) -> Result<Option<napi_value>, ()> {
    match js.type_of(value) {
        UNDEFINED | NULL => Ok(None),
        OBJECT | FUNCTION => Ok(Some(value)),
        _ => {
            js.throw_type(&format!("The \"{name}\" argument must be an object"));
            Err(())
        }
    }
}

fn flag(js: Js, dict: Option<napi_value>, name: &str) -> Result<bool, ()> {
    let Some(dict) = dict else { return Ok(false) };
    let value = js.get(dict, name).map_err(|_| ())?;
    let mut b = null_mut();
    let mut out = false;
    unsafe {
        if napi_coerce_to_bool(js.0, value, &mut b) != 0 || napi_get_value_bool(js.0, b, &mut out) != 0 {
            return Err(());
        }
    }
    Ok(out)
}

unsafe extern "C" fn encoder_new(env: napi_env, info: napi_callback_info) -> napi_value {
    let js = Js(env);
    let (_, _, this, _) = cb_args::<0>(env, info);
    if !is_construct_call(js, info, "TextEncoder") {
        return null_mut();
    }
    wrap(js, this, Instance { decoder: None });
    this
}

unsafe extern "C" fn encoder_encoding(env: napi_env, info: napi_callback_info) -> napi_value {
    let js = Js(env);
    let (_, _, this, _) = cb_args::<0>(env, info);
    match instance(js, this, false) {
        Some(_) => js.string("utf-8"),
        None => null_mut(),
    }
}

unsafe extern "C" fn encode(env: napi_env, info: napi_callback_info) -> napi_value {
    let js = Js(env);
    let (a, _, this, _) = cb_args::<1>(env, info);
    if instance(js, this, false).is_none() {
        return null_mut();
    }
    let text = if js.type_of(a[0]) == UNDEFINED { String::new() } else { js.to_string(a[0]) };
    js.uint8array(text.as_bytes())
}

unsafe extern "C" fn encode_into(env: napi_env, info: napi_callback_info) -> napi_value {
    let js = Js(env);
    let (a, _, this, _) = cb_args::<2>(env, info);
    if instance(js, this, false).is_none() {
        return null_mut();
    }
    let text = js.to_string(a[0]);
    let mut is = false;
    let mut kind = 0;
    let (mut len, mut data, mut ab, mut offset) = (0usize, null_mut(), null_mut(), 0usize);
    napi_is_typedarray(env, a[1], &mut is);
    if is {
        napi_get_typedarray_info(env, a[1], &mut kind, &mut len, &mut data, &mut ab, &mut offset);
    }
    // napi_uint8_array
    if !is || kind != 1 {
        js.throw_type("The \"destination\" argument must be an instance of Uint8Array");
        return null_mut();
    }
    let mut written = text.len().min(if data.is_null() { 0 } else { len });
    while !text.is_char_boundary(written) {
        written -= 1;
    }
    if written > 0 {
        std::ptr::copy_nonoverlapping(text.as_ptr(), data as *mut u8, written);
    }
    let read = text[..written].encode_utf16().count();
    let result = js.object();
    js.set(result, "read", js.number(read as f64));
    js.set(result, "written", js.number(written as f64));
    result
}

unsafe extern "C" fn decoder_new(env: napi_env, info: napi_callback_info) -> napi_value {
    let js = Js(env);
    let (a, _, this, _) = cb_args::<2>(env, info);
    if !is_construct_call(js, info, "TextDecoder") {
        return null_mut();
    }
    let label = if js.type_of(a[0]) == UNDEFINED { "utf-8".to_owned() } else { js.to_string(a[0]) };
    if js.is_exception_pending() {
        return null_mut();
    }
    let Ok(options) = dictionary(js, a[1], "options") else { return null_mut() };
    let Some(encoding) = Encoding::for_label(&label) else {
        let msg = CString::new(format!("The encoding \"{label}\" is not supported")).unwrap_or_default();
        napi_throw_range_error(env, null_mut(), msg.as_ptr());
        return null_mut();
    };
    let (Ok(fatal), Ok(ignore_bom)) = (flag(js, options, "fatal"), flag(js, options, "ignoreBOM")) else {
        return null_mut();
    };
    let state = Decoder::new(encoding, fatal, ignore_bom).pack();
    wrap(js, this, Instance { decoder: Some(Cell::new(state)) });
    this
}

fn decoder_of(env: napi_env, info: napi_callback_info) -> Option<Decoder> {
    let js = Js(env);
    let (_, _, this, _) = unsafe { cb_args::<0>(env, info) };
    instance(js, this, true).map(|i| Decoder::unpack(i.decoder.as_ref().unwrap().get()))
}

unsafe extern "C" fn decoder_encoding(env: napi_env, info: napi_callback_info) -> napi_value {
    decoder_of(env, info).map_or(null_mut(), |d| Js(env).string(d.encoding.name()))
}

unsafe extern "C" fn decoder_fatal(env: napi_env, info: napi_callback_info) -> napi_value {
    decoder_of(env, info).map_or(null_mut(), |d| Js(env).boolean(d.fatal))
}

unsafe extern "C" fn decoder_ignore_bom(env: napi_env, info: napi_callback_info) -> napi_value {
    decoder_of(env, info).map_or(null_mut(), |d| Js(env).boolean(d.ignore_bom))
}

unsafe extern "C" fn decode(env: napi_env, info: napi_callback_info) -> napi_value {
    let js = Js(env);
    let (a, _, this, _) = cb_args::<2>(env, info);
    let Some(instance) = instance(js, this, true) else { return null_mut() };
    let state = instance.decoder.as_ref().unwrap();
    let bytes: &[u8] = if js.type_of(a[0]) == UNDEFINED {
        &[]
    } else {
        match js.buffer_of(a[0]) {
            Some((p, len)) if !p.is_null() && len > 0 => std::slice::from_raw_parts(p, len),
            Some(_) => &[],
            None => {
                js.throw_type("The \"input\" argument must be an ArrayBuffer, SharedArrayBuffer or ArrayBufferView");
                return null_mut();
            }
        }
    };
    let Ok(options) = dictionary(js, a[1], "options") else { return null_mut() };
    let Ok(stream) = flag(js, options, "stream") else { return null_mut() };
    let mut decoder = Decoder::unpack(state.get());
    let result = decoder.decode(bytes, stream);
    state.set(decoder.pack());
    match result {
        Ok(text) => js.string(&text),
        Err(_) => {
            js.throw_type(&format!("The encoded data was not valid for encoding {}", decoder.encoding.name()));
            null_mut()
        }
    }
}

type Callback = unsafe extern "C" fn(napi_env, napi_callback_info) -> napi_value;

fn class(js: Js, name: &str, ctor: Callback, getters: &[(&str, Callback)], methods: &[(&str, Callback)]) -> napi_value {
    let names: Vec<CString> = getters.iter().chain(methods).map(|(n, _)| CString::new(*n).unwrap()).collect();
    // napi_enumerable | napi_configurable, plus napi_writable for methods
    let descriptors: Vec<napi_property_descriptor> = getters
        .iter()
        .map(|(_, f)| (None, Some(*f), 2 | 4))
        .chain(methods.iter().map(|(_, f)| (Some(*f), None, 1 | 2 | 4)))
        .zip(&names)
        .map(|((method, getter, attributes), name)| napi_property_descriptor {
            utf8name: name.as_ptr(),
            name: null_mut(),
            method,
            getter,
            setter: None,
            value: null_mut(),
            attributes,
            data: null_mut(),
        })
        .collect();
    let mut ctor_value = null_mut();
    unsafe {
        napi_define_class(
            js.0,
            name.as_ptr() as *const _,
            name.len(),
            Some(ctor),
            null_mut(),
            descriptors.len(),
            descriptors.as_ptr(),
            &mut ctor_value,
        )
    };
    ctor_value
}

/// Defines the two classes on the global object, as `web.js` defines its globals.
pub fn install(js: Js) {
    let encoder = class(js, "TextEncoder", encoder_new, &[("encoding", encoder_encoding)], &[("encode", encode), ("encodeInto", encode_into)]);
    let decoder = class(
        js,
        "TextDecoder",
        decoder_new,
        &[("encoding", decoder_encoding), ("fatal", decoder_fatal), ("ignoreBOM", decoder_ignore_bom)],
        &[("decode", decode)],
    );
    let tag = js.get(js.global(), "Symbol").and_then(|s| js.get(s, "toStringTag")).ok();
    for (name, ctor) in [("TextEncoder", encoder), ("TextDecoder", decoder)] {
        if ctor.is_null() {
            continue;
        }
        if let (Some(tag), Ok(proto)) = (tag, js.get(ctor, "prototype")) {
            let desc = napi_property_descriptor {
                utf8name: std::ptr::null(),
                name: tag,
                method: None,
                getter: None,
                setter: None,
                value: js.string(name),
                attributes: 4,
                data: null_mut(),
            };
            unsafe { napi_define_properties(js.0, proto, 1, &desc) };
        }
        js.define(js.global(), name, ctor, 1 | 4);
    }
}
