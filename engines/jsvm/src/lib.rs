//! JSVM engine: provides napi_* and js_* over the system's libjsvm.so.

use std::ffi::{c_char, CString};

extern "C" {
    fn ns_jsvm_init(flags: *const c_char);
}

/// Initializes the VM once with V8 `flags`; call before the runtime is created.
pub fn init(flags: &str) {
    let flags = CString::new(flags).unwrap_or_default();
    // SAFETY: copies the string
    unsafe { ns_jsvm_init(flags.as_ptr()) };
}
