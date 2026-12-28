//! JS functions called by GObject: signal handlers and virtual functions.

use super::gobject;
use crate::ffi::{call, hold, js_scope, new_closure_data, on_js_thread, ClosureData};
use crate::report_exception;
use crate::state::State;
use nativescript_core::platform::gobject::{self as gobj, GValue};
use nativescript_metadata::Type;
use std::ffi::c_void;
/// A signal handler called by its GClosure's marshal ([`handler_marshal`]) with the
/// signal's GValues, so it needs no C entry point or signature of its own. Freed by
/// [`release_handler`]. `weak`: the caller keeps `function` alive.
pub fn marshal_handler<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    function: v8::Local<'s, v8::Function>,
    user_data: usize,
    weak: bool,
) -> usize {
    let mut data = Box::new(ClosureData::new(st));
    data.handler = true;
    data.user_data = user_data;
    hold(scope, &mut data, function, weak);
    let ptr = &*data as *const ClosureData as usize;
    st.closures.borrow_mut().insert(ptr, data);
    ptr
}

/// GClosureMarshal of [`marshal_handler`]'s closures.
pub unsafe extern "C" fn handler_marshal(
    closure: *mut c_void,
    ret: *mut GValue,
    n: u32,
    params: *const GValue,
    _hint: *mut c_void,
    _marshal_data: *mut c_void,
) {
    let data = unsafe { &*(gobj::closure_data(closure) as *const ClosureData) };
    let st = unsafe { &*data.state };
    if !on_js_thread(st) {
        let (ret, params) = (ret as usize, params as usize);
        crate::event_loop::run_on_js_thread(
            &data.main_loop,
            Box::new(move || unsafe { marshal_js(data, ret as *mut GValue, n as usize, params as *const GValue) }),
        );
        return;
    }
    unsafe { marshal_js(data, ret, n as usize, params) };
    crate::event_loop::schedule_microtasks(st);
}

unsafe fn marshal_js(data: &ClosureData, ret: *mut GValue, n: usize, params: *const GValue) {
    let st = unsafe { &*data.state };
    let Some(context) = st.context_local() else {
        return;
    };
    let isolate = unsafe { &mut *st.isolate.get() };
    js_scope!(tc, isolate, context);
    let Some(function) = (unsafe { data.function_slot.get().as_ref() }) else {
        return;
    };
    let rooted;
    let function = if data.function.is_none() {
        // a GC while the arguments are read could collect a weak one
        rooted = v8::Local::new(tc, unsafe { std::mem::transmute::<&v8::Function, v8::Local<v8::Function>>(function) });
        &*rooted
    } else {
        function
    };
    let undefined: v8::Local<v8::Value> = v8::undefined(tc).into();
    let mut inline = [undefined; 8];
    let mut heap = Vec::new();
    let argv = if n < inline.len() {
        &mut inline[..n + 1]
    } else {
        heap.resize(n + 1, undefined);
        &mut heap[..]
    };
    for (i, arg) in argv[..n].iter_mut().enumerate() {
        *arg = unsafe { gobject::signal_arg(tc, st, params.add(i)) };
    }
    argv[n] = match data.user_data {
        0 => v8::null(tc).into(),
        a => crate::interop::new_pointer(tc, st, a, None).into(),
    };
    let Some(result) = call(tc, context, function, undefined, argv) else {
        if !tc.has_terminated() {
            if let Some(exception) = tc.exception() {
                let message = tc.message();
                report_exception(tc, exception, message);
                st.uncaught.set(st.uncaught.get() + 1);
            }
        }
        return;
    };
    if !ret.is_null() && unsafe { (*ret).g_type } != 0 {
        if let Err(e) = unsafe { gobject::set_value(tc, ret, result) } {
            eprintln!("[nativescript] signal handler return value: {e}");
        }
    }
}

/// C function pointer for a vfunc slot: calls `method` on the JS object of its first
/// argument, the instance. Lives as long as the runtime, like the class.
pub fn method_closure<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    method: v8::Local<'s, v8::Function>,
    signature: &[Type],
    dispose: bool,
) -> Result<usize, String> {
    new_closure_data(scope, st, method, signature, Some(dispose)).map(|d| unsafe { (*d).code() })
}

/// Frees a signal handler's closure: GLib finalized its GClosure.
pub fn release_handler(st: &State, data: usize) {
    let released = st.closures.borrow_mut().remove(&data);
    if released.is_some() {
        st.closure_generation.set(st.closure_generation.get() + 1);
    }
}

/// Drops the weak handles of handlers while the isolate is still there.
pub fn reset_weak_handlers(st: &State) {
    for c in st.closures.borrow().values() {
        c.reset_weak();
    }
}

