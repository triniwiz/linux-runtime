//! Global object: lazy metadata resolution, console and the JS prelude.

use crate::interop::{self, keys};
use crate::state::{state, State};
use crate::{ffi, marshal, throw_error};
use nativescript_metadata::{Meta, MetaKind};

/// Resolves unknown globals from metadata (NON_MASKING: builtins and memoized values win).
pub fn install_interceptor(template: &v8::Local<v8::ObjectTemplate>) {
    template.set_named_property_handler(
        v8::NamedPropertyHandlerConfiguration::new()
            .getter(
                |scope: &mut v8::PinScope,
                 key: v8::Local<v8::Name>,
                 _args: v8::PropertyCallbackArguments,
                 mut rv: v8::ReturnValue<v8::Value>| {
                    if !key.is_string() {
                        return v8::Intercepted::kNo;
                    }
                    let st = state(scope);
                    if st.memoizing.get() {
                        return v8::Intercepted::kNo;
                    }
                    let name = key.to_rust_string_lossy(scope);
                    let Some(meta) = st.meta.find_global(&name) else {
                        return v8::Intercepted::kNo;
                    };
                    // a struct tag (`_GdkRGBA`): the same constructor as its typedef name
                    let resolved = if meta.js_name() != name {
                        let canonical = v8::String::new(scope, meta.js_name()).unwrap();
                        let global = scope.get_current_context().global(scope);
                        global
                            .get(scope, canonical.into())
                            .map(|v| Some((v, true)))
                            .ok_or_else(|| "failed to resolve".to_owned())
                    } else {
                        resolve(scope, &st, meta)
                    };
                    match resolved {
                        Ok(Some((value, memoize))) => {
                            if memoize {
                                let context = scope.get_current_context();
                                let global = context.global(scope);
                                st.memoizing.set(true);
                                // writable: scripts may define their own global with a C name (`comment`, `open`)
                                global.define_own_property(
                                    scope,
                                    key,
                                    value,
                                    v8::PropertyAttribute::DONT_ENUM,
                                );
                                st.memoizing.set(false);
                            }
                            rv.set(value);
                            v8::Intercepted::kYes
                        }
                        Ok(None) => v8::Intercepted::kNo,
                        Err(e) => {
                            throw_error(scope, &format!("{name}: {e}"));
                            v8::Intercepted::kYes
                        }
                    }
                },
            )
            .query(
                |scope: &mut v8::PinScope,
                 key: v8::Local<v8::Name>,
                 _args: v8::PropertyCallbackArguments,
                 mut rv: v8::ReturnValue<v8::Integer>| {
                    if !key.is_string() {
                        return v8::Intercepted::kNo;
                    }
                    let st = state(scope);
                    if st.memoizing.get() {
                        return v8::Intercepted::kNo;
                    }
                    let name = key.to_rust_string_lossy(scope);
                    match st.meta.find_global(&name) {
                        Some(m)
                            if !matches!(
                                m.kind(),
                                MetaKind::Interface | MetaKind::Protocol | MetaKind::Undefined
                            ) =>
                        {
                            rv.set_int32(v8::PropertyAttribute::DONT_ENUM.as_u32() as i32);
                            v8::Intercepted::kYes
                        }
                        _ => v8::Intercepted::kNo,
                    }
                },
            )
            .flags(
                v8::PropertyHandlerFlags::NON_MASKING
                    | v8::PropertyHandlerFlags::ONLY_INTERCEPT_STRINGS,
            ),
    );
}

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
    let function = if boolean { ffi::boolean_function_for(st, id) } else { ffi::function_for(st, id) };
    let Ok(function) = function else {
        return Ok(None);
    };
    let data = v8::External::new(scope, std::rc::Rc::as_ptr(&function) as *mut std::ffi::c_void);
    let entry = crate::thunks::entry(ffi::c_method_callback as *const std::ffi::c_void, function.address);
    // SAFETY: the thunk jumps to c_method_callback, same signature
    let callback: v8::FunctionCallback = unsafe { std::mem::transmute(entry) };
    let builder = v8::FunctionTemplate::builder_raw(callback).data(data.into());
    let template = match crate::fast::method_overload(&function) {
        Some(fast) => builder.build_fast(scope, &[fast]),
        None => builder.build(scope),
    };
    let f = template.get_function(scope).ok_or("failed to create function")?;
    let js_name = meta.js_name();
    let key = v8::String::new(scope, js_name).unwrap();
    f.set_name(key);
    Ok(Some(f))
}

/// JS value for a declaration, and whether it can be memoized on the global.
fn resolve<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    meta: Meta,
) -> Result<Option<(v8::Local<'s, v8::Value>, bool)>, String> {
    Ok(Some(match meta.kind() {
        MetaKind::Function => {
            // missing symbols resolve to undefined
            let id = st.meta.id(&meta);
            let Ok(function) = ffi::function_for(st, id) else {
                return Ok(Some((v8::undefined(scope).into(), true)));
            };
            let data = v8::External::new(
                scope,
                std::rc::Rc::as_ptr(&function) as *mut std::ffi::c_void,
            );
            // its own entry point, for CPU profiles
            let entry = crate::thunks::entry(
                ffi::c_function_callback as *const std::ffi::c_void,
                function.address,
            );
            // SAFETY: the thunk jumps to c_function_callback, same signature
            let callback: v8::FunctionCallback = unsafe { std::mem::transmute(entry) };
            let builder = v8::FunctionTemplate::builder_raw(callback).data(data.into());
            let template = match crate::fast::overload(&function) {
                Some(fast) => builder.build_fast(scope, &[fast]),
                None => builder.build(scope),
            };
            let f = template
                .get_function(scope)
                .ok_or("failed to create function")?;
            let name = v8::String::new(scope, meta.js_name()).unwrap();
            f.set_name(name);
            let key = keys::function_meta(scope);
            let id = v8::Number::new(scope, id as f64);
            f.set_private(scope, key, id.into());
            (f.into(), true)
        }
        // variables are read on every access, their value can change
        MetaKind::Var => {
            let ty = meta.var_type().ok_or("variable without type")?;
            let address = st.symbol(&meta)?;
            let value = unsafe {
                marshal::read(
                    scope,
                    st,
                    &ty,
                    address as *const u8,
                    marshal::Mem::Live(None),
                )?
            };
            (value, false)
        }
        MetaKind::JsCode => {
            let code = meta.js_code().unwrap_or("undefined");
            let source = v8::String::new(scope, code).ok_or("invalid js code")?;
            let script =
                v8::Script::compile(scope, source, None).ok_or("failed to compile constant")?;
            let value = script.run(scope).ok_or("failed to evaluate constant")?;
            (value, true)
        }
        MetaKind::Struct | MetaKind::Union => {
            let ty = if meta.kind() == MetaKind::Struct {
                nativescript_metadata::Type::Struct(meta.js_name().to_owned())
            } else {
                nativescript_metadata::Type::Union(meta.js_name().to_owned())
            };
            let f = interop::struct_constructor(scope, st, meta.js_name(), ty)
                .ok_or("failed to create constructor")?;
            (f.into(), true)
        }
        MetaKind::Interface | MetaKind::Protocol | MetaKind::Undefined => return Ok(None),
    }))
}

const PRELUDES: [(&str, &str); 8] = [
    ("nativescript:tslib", include_str!("../../core/js/tslib.js")),
    (
        "nativescript:prelude",
        include_str!("../../core/js/prelude.js"),
    ),
    ("nativescript:web", include_str!("../../core/js/web.js")),
    (
        "nativescript:gobject",
        include_str!("../../core/js/gobject.js"),
    ),
    ("nativescript:net", include_str!("../../core/js/net.js")),
    (
        "nativescript:workers",
        include_str!("../../core/js/workers.js"),
    ),
    ("nativescript:hmr", include_str!("../../core/js/hmr.js")),
    (
        "nativescript:builtins",
        include_str!("../../core/js/builtins.js"),
    ),
];

/// Runs the JS preludes (console, web APIs, process...).
pub fn install<'s>(scope: &mut v8::PinScope<'s, '_>, st: &State) -> Result<(), String> {
    let argv: Vec<String> = std::env::args().collect();
    let natives = crate::natives::create(scope, &argv);
    crate::net::install(scope, natives);
    crate::workers::install(scope, st, natives);
    crate::frames::install(scope, natives);
    crate::gobject::install(scope, natives);
    crate::modules::install_hmr(scope, natives);
    crate::app_bundle::install(scope, natives);
    crate::text::install(scope).ok_or("failed to install TextEncoder/TextDecoder")?;
    for (name, code) in PRELUDES {
        let source = v8::String::new(scope, code).unwrap();
        let name = v8::String::new(scope, name).unwrap();
        let origin = v8::ScriptOrigin::new(
            scope,
            name.into(),
            0,
            0,
            false,
            0,
            None,
            false,
            false,
            false,
            None,
        );
        let script =
            v8::Script::compile(scope, source, Some(&origin)).ok_or("failed to compile prelude")?;
        let init = script.run(scope).ok_or("failed to run prelude")?;
        let init = v8::Local::<v8::Function>::try_from(init)
            .map_err(|_| "prelude must evaluate to a function")?;
        let recv = v8::undefined(scope).into();
        init.call(scope, recv, &[natives.into()])
            .ok_or("prelude failed")?;
    }
    Ok(())
}
