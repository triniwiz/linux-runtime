//! V8's weak handles, without rusty_v8's per-handle finalizer map and boxed closure: these
//! are the C bindings its `Weak` uses.

use std::ffi::c_void;

pub type Callback = unsafe extern "C" fn(*const c_void);

extern "C" {
    fn v8__Global__NewWeak(
        isolate: *mut c_void,
        data: *const v8::Data,
        parameter: *const c_void,
        callback: Callback,
    ) -> *const v8::Data;
    fn v8__Global__Reset(data: *const v8::Data);
    fn v8__WeakCallbackInfo__GetParameter(info: *const c_void) -> *mut c_void;
}

/// A weak handle slot to `value`; `callback` must [`reset`] it.
pub fn new(isolate: &mut v8::Isolate, value: v8::Local<v8::Data>, parameter: *const c_void, callback: Callback) -> *const v8::Data {
    let raw = unsafe { std::mem::transmute::<v8::UnsafeRawIsolatePtr, *mut c_void>(isolate.as_raw_isolate_ptr()) };
    unsafe { v8__Global__NewWeak(raw, &*value, parameter, callback) }
}

/// # Safety
/// `slot` is a handle from [`new`], not used afterwards.
pub unsafe fn reset(slot: *const v8::Data) {
    unsafe { v8__Global__Reset(slot) };
}

/// The parameter given to [`new`].
///
/// # Safety
/// `info` is a callback's argument.
pub unsafe fn parameter(info: *const c_void) -> *mut c_void {
    unsafe { v8__WeakCallbackInfo__GetParameter(info) }
}
