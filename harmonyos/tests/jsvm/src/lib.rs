use std::ffi::{c_char, CStr};

#[no_mangle]
unsafe extern "C" fn standin_init(flags: *const c_char) {
    nativescript_v8::init(&CStr::from_ptr(flags).to_string_lossy());
}
