//! V8 over Node-API: napi-android's v8-api.cpp on rusty_v8. The platform is
//! set up here since the C++ shim can't create one (libc++ vs libstdc++).

use std::ffi::{c_char, CStr};
use std::sync::OnceLock;

static PLATFORM: OnceLock<v8::SharedRef<v8::Platform>> = OnceLock::new();

/// Hands V8 ICU's data before `V8::initialize`, from @nativescript/linux-icu (or the
/// `embed-icu` build); see `nativescript_core::icu`.
fn init_icu() {
    #[cfg(feature = "embed-icu")]
    let embedded = Some(icudtl::ICU_DATA);
    #[cfg(not(feature = "embed-icu"))]
    let embedded = None;
    nativescript_core::icu::init(77, embedded, v8::icu::set_common_data_77, v8::icu::set_default_locale);
}

/// Initializes V8 once with `flags`; call before the runtime is created.
pub fn init(flags: &str) {
    PLATFORM.get_or_init(|| {
        if !flags.is_empty() {
            v8::V8::set_flags_from_string(flags);
        }
        init_icu();
        let platform = v8::new_default_platform(0, false).make_shared();
        v8::V8::initialize_platform(platform.clone());
        v8::V8::initialize();
        platform
    });
}

/// Runs the platform's foreground tasks for `isolate` (from js_execute_pending_jobs).
#[no_mangle]
pub unsafe extern "C" fn ns_v8_pump(isolate: *mut v8::RealIsolate) {
    if let (Some(platform), false) = (PLATFORM.get(), isolate.is_null()) {
        let isolate = v8::Isolate::from_raw_ptr(isolate);
        while v8::Platform::pump_message_loop(platform, &isolate, false) {}
    }
}

#[no_mangle]
pub unsafe extern "C" fn ns_v8_fatal_error(location: *const c_char, message: *const c_char) {
    let text = |p: *const c_char| {
        if p.is_null() {
            String::new()
        } else {
            CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    };
    eprintln!("V8 fatal error: {}: {}", text(location), text(message));
    std::process::abort();
}
