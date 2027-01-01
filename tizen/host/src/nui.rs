//! Fast calls from @nativescript/core to the C# `Widgets` class. They skip the .NET bridge, which
//! costs about 50 times more per call.
//!
//! - `__nsNui(operation, view, ...arguments)` performs an operation on a view
//! - `__nsNuiEvents(callback)` sets the function that receives the views' events

use nativescript_napi::js::{cb_args, FUNCTION, NUMBER, STRING};
use nativescript_napi::sys::*;
use nativescript_napi::{event_loop, state, Runtime};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, CStr};
use std::ptr::null_mut;

/// `Widgets.Call`: (operation, view, numbers, number count, UTF-8 text, text length). Writes its
/// result to the first number. Returns null, or an error message that the caller frees.
pub type Call = unsafe extern "C" fn(i32, i32, *mut f64, i32, *const u8, i32) -> *mut c_char;

const MAX_ARGS: usize = 40;

thread_local! {
    static CALL: Cell<Option<Call>> = const { Cell::new(None) };
    static EVENTS: Cell<napi_ref> = const { Cell::new(null_mut()) };
    static TEXT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

pub fn install(runtime: &Runtime, call: Call) {
    CALL.set(Some(call));
    let js = nativescript_napi::js::Js(runtime.env());
    let mut scope = null_mut();
    unsafe { napi_open_handle_scope(js.0, &mut scope) };
    js.set_functions(js.global(), &[("__nsNui", nui), ("__nsNuiEvents", set_events)]);
    unsafe { napi_close_handle_scope(js.0, scope) };
}

unsafe extern "C" fn nui(env: napi_env, info: napi_callback_info) -> napi_value {
    let (args, count, ..) = cb_args::<MAX_ARGS>(env, info);
    let js = nativescript_napi::js::Js(env);
    let mut numbers = [0f64; MAX_ARGS];
    let mut used = 0;
    // taken out of the cell, because the call can raise an event that calls this function again
    let mut text = TEXT.take();
    text.clear();
    for &arg in &args[2..count.clamp(2, MAX_ARGS)] {
        match js.type_of(arg) {
            NUMBER => numbers[used] = js.f64_of(arg).unwrap_or(0.0),
            STRING => {
                let length = js.utf8_len(arg).unwrap_or(0);
                text.resize(length + 1, 0);
                let _ = js.write_utf8(arg, text.as_mut_ptr(), length + 1);
                text.truncate(length);
                continue;
            }
            _ => numbers[used] = js.bool_of(arg) as i32 as f64,
        }
        used += 1;
    }
    let (Ok(operation), Ok(view), Some(call)) = (js.f64_of(args[0]), js.f64_of(args[1]), CALL.get()) else {
        js.throw_type("__nsNui(operation, view, ...arguments)");
        return null_mut();
    };
    let error = call(operation as i32, view as i32, numbers.as_mut_ptr(), used as i32, text.as_ptr(), text.len() as i32);
    TEXT.replace(text);
    if error.is_null() {
        return js.number(numbers[0]);
    }
    js.throw(&format!("NUI {}", CStr::from_ptr(error).to_string_lossy()));
    libc::free(error as _);
    null_mut()
}

unsafe extern "C" fn set_events(env: napi_env, info: napi_callback_info) -> napi_value {
    let ([callback], ..) = cb_args::<1>(env, info);
    let js = nativescript_napi::js::Js(env);
    if js.type_of(callback) == FUNCTION {
        let old = EVENTS.replace(js.reference(callback, 1));
        if !old.is_null() {
            js.delete_ref(old);
        }
    }
    js.undefined()
}

/// Called by `Widgets` on the UI thread. Returns whether JS handled the event.
///
/// # Safety
/// `text` is null or `length` bytes of UTF-8.
#[no_mangle]
pub unsafe extern "C" fn ns_nui_event(view: i32, kind: i32, a: f64, b: f64, c: f64, text: *const u8, length: i32) -> i32 {
    let (Some(st), events) = (state::current(), EVENTS.get()) else { return 0 };
    if events.is_null() || st.terminated() {
        return 0;
    }
    let js = st.js();
    let mut scope = null_mut();
    napi_open_handle_scope(js.0, &mut scope);
    let text = if text.is_null() {
        js.undefined()
    } else {
        js.string(&String::from_utf8_lossy(std::slice::from_raw_parts(text, length as usize)))
    };
    let args = [js.int(view), js.int(kind), js.number(a), js.number(b), js.number(c), text];
    let handled = js.call(js.deref(events), js.undefined(), &args).map(|v| js.bool_of(v)).unwrap_or(false);
    event_loop::report_pending(st);
    napi_close_handle_scope(js.0, scope);
    event_loop::schedule_jobs(st);
    handled as i32
}
