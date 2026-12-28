//! C functions as methods of GObject classes: the receiver is the first argument.

use crate::fast::{info, invoke, overloads, ret_type};
use crate::ffi::{self, CFunction};
use crate::state::State;
use crate::tagged;
use nativescript_core::call::ValueKind;
use nativescript_metadata::{MetaId, MetaKind, Type};
use std::ffi::c_void;
use std::rc::Rc;
use v8::fast_api::{CFunction as FastFunction, FastApiCallbackOptions};
/// The C function `name` as a method: `this` is its first argument (`None`: no such
/// function or symbol). `boolean`: its int result is a gboolean.
pub fn method_function<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    name: &str,
    boolean: bool,
) -> Result<Option<v8::Local<'s, v8::Function>>, String> {
    let Some(meta) = st.meta.find(name).filter(|m| m.kind() == MetaKind::Function) else {
        return Ok(None);
    };
    let id = st.meta.id(&meta);
    let function = if boolean { boolean_function_for(st, id) } else { ffi::function_for(st, id) };
    let Ok(function) = function else {
        return Ok(None);
    };
    let data = v8::External::new(scope, Rc::as_ptr(&function) as *mut c_void);
    let entry = crate::thunks::entry(c_method_callback as *const c_void, function.address);
    // SAFETY: the thunk jumps to c_method_callback, same signature
    let callback: v8::FunctionCallback = unsafe { std::mem::transmute(entry) };
    let builder = v8::FunctionTemplate::builder_raw(callback).data(data.into());
    let template = match method_overload(&function) {
        Some(fast) => builder.build_fast(scope, fast),
        None => builder.build(scope),
    };
    let f = template.get_function(scope).ok_or("failed to create function")?;
    let js_name = meta.js_name();
    let key = v8::String::new(scope, js_name).unwrap();
    f.set_name(key);
    Ok(Some(f))
}

/// [`function_for`] with its int result read as a boolean: a gboolean property's getter.
fn boolean_function_for(st: &State, id: MetaId) -> Result<Rc<CFunction>, String> {
    let key = id | 1 << 63;
    if let Some(f) = st.functions.borrow().get(&key) {
        return Ok(f.clone());
    }
    let meta = st.meta.meta_at(id).ok_or("unknown function")?;
    let address = st.symbol(&meta)? as usize;
    let mut signature = meta.signature().unwrap_or_default();
    if let Some(ret) = signature.first_mut() {
        *ret = Type::Bool;
    }
    let function = Rc::new(CFunction::new(st, meta.name(), address, signature, meta.is_variadic())?);
    st.functions.borrow_mut().insert(key, function.clone());
    Ok(function)
}

/// API callback of C functions as methods: the receiver is the first argument.
unsafe extern "C" fn c_method_callback(info: *const v8::FunctionCallbackInfo) {
    let args = v8::FunctionCallbackArguments::from_function_callback_info(unsafe { &*info });
    let function = unsafe { &*(tagged::external_value(args.data()) as *const CFunction) };
    unsafe { function.invoke(info, &args, true) }
}

/// Fast overload of `function` as a method: the receiver is its first argument.
fn method_overload(function: &CFunction) -> Option<&'static [FastFunction]> {
    function.fast.as_ref()?;
    if function.args.first() != Some(&ValueKind::Pointer)
        || function
            .args
            .iter()
            .any(|k| matches!(k, ValueKind::Other | ValueKind::Callback))
    {
        return None;
    }
    let ret = ret_type(function.ret)?;
    let ints = function.int_args.len() - 1;
    let address = match (ints + 1 == function.args.len(), function.ret.is_float()) {
        (true, false) => METHOD_INTS_INT_TRAMPOLINES[ints],
        (true, true) => METHOD_INTS_FLOAT_TRAMPOLINES[ints],
        (false, false) => METHOD_INT_TRAMPOLINES[ints],
        (false, true) => METHOD_FLOAT_TRAMPOLINES[ints],
    };
    let address = crate::thunks::entry(address, function.address);
    Some(overloads(address, info(&function.args[1..], ret)))
}

// methods: the receiver is the C function's first argument
macro_rules! method_trampolines {
    ($($n:literal => $int:ident, $float:ident, $ints_int:ident, $ints_float:ident ($($a:ident),*);)*) => {
        $(
            unsafe extern "C" fn $int(
                recv: v8::Local<v8::Value>,
                $($a: v8::Local<v8::Value>,)*
                opts: *mut FastApiCallbackOptions,
                f0: f64, f1: f64, f2: f64, f3: f64, f4: f64, f5: f64, f6: f64, f7: f64,
            ) -> u64 {
                unsafe { invoke(opts, &[recv, $($a),*], Some([f0, f1, f2, f3, f4, f5, f6, f7])) }
            }
            unsafe extern "C" fn $float(
                recv: v8::Local<v8::Value>,
                $($a: v8::Local<v8::Value>,)*
                opts: *mut FastApiCallbackOptions,
                f0: f64, f1: f64, f2: f64, f3: f64, f4: f64, f5: f64, f6: f64, f7: f64,
            ) -> f64 {
                f64::from_bits(unsafe {
                    invoke(opts, &[recv, $($a),*], Some([f0, f1, f2, f3, f4, f5, f6, f7]))
                })
            }
            unsafe extern "C" fn $ints_int(
                recv: v8::Local<v8::Value>,
                $($a: v8::Local<v8::Value>,)*
                opts: *mut FastApiCallbackOptions,
            ) -> u64 {
                unsafe { invoke(opts, &[recv, $($a),*], None) }
            }
            unsafe extern "C" fn $ints_float(
                recv: v8::Local<v8::Value>,
                $($a: v8::Local<v8::Value>,)*
                opts: *mut FastApiCallbackOptions,
            ) -> f64 {
                f64::from_bits(unsafe { invoke(opts, &[recv, $($a),*], None) })
            }
        )*
        const METHOD_INT_TRAMPOLINES: [*const c_void; 8] = [$($int as *const c_void),*];
        const METHOD_FLOAT_TRAMPOLINES: [*const c_void; 8] = [$($float as *const c_void),*];
        const METHOD_INTS_INT_TRAMPOLINES: [*const c_void; 8] = [$($ints_int as *const c_void),*];
        const METHOD_INTS_FLOAT_TRAMPOLINES: [*const c_void; 8] = [$($ints_float as *const c_void),*];
    };
}

method_trampolines! {
    0 => method_int0, method_float0, method_ints_int0, method_ints_float0 ();
    1 => method_int1, method_float1, method_ints_int1, method_ints_float1 (a);
    2 => method_int2, method_float2, method_ints_int2, method_ints_float2 (a, b);
    3 => method_int3, method_float3, method_ints_int3, method_ints_float3 (a, b, c);
    4 => method_int4, method_float4, method_ints_int4, method_ints_float4 (a, b, c, d);
    5 => method_int5, method_float5, method_ints_int5, method_ints_float5 (a, b, c, d, e);
    6 => method_int6, method_float6, method_ints_int6, method_ints_float6 (a, b, c, d, e, f);
    7 => method_int7, method_float7, method_ints_int7, method_ints_float7 (a, b, c, d, e, f, g);
}

