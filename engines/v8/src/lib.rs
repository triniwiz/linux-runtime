//! V8 over Node-API: napi-android's v8-api.cpp on rusty_v8. The platform is
//! set up here since the C++ shim can't create one.

mod inspector;

use std::ffi::{c_char, CStr};
use std::sync::OnceLock;

static PLATFORM: OnceLock<v8::SharedRef<v8::Platform>> = OnceLock::new();

/// Linked instead of rusty_v8's own 10.8 MB of ICU data; the ICU package has the other languages.
#[no_mangle]
#[allow(non_upper_case_globals)]
static icudt78_dat: nativescript_core::icu::English = nativescript_core::icu::ENGLISH;

/// Hands V8 ICU's data before `V8::initialize`, from libnativescript_icu.so (or the
/// `embed-icu` build); see `nativescript_core::icu`.
fn init_icu() {
    use nativescript_core::icu;
    std::hint::black_box(&icudt78_dat);
    icu::init(78, icu::EMBEDDED, v8::icu::set_common_data_78, v8::icu::set_default_locale);
}

/// Initializes V8 once with `flags`; call before the runtime is created.
pub fn init(flags: &str) {
    PLATFORM.get_or_init(|| {
        if !flags.is_empty() {
            v8::V8::set_flags_from_string(flags);
        }
        if nativescript_core::platform::jitless() {
            v8::V8::set_flags_from_string("--jitless");
        }
        init_icu();
        let platform = v8::new_default_platform(0, false).make_shared();
        v8::V8::initialize_platform(platform.clone());
        v8::V8::initialize();
        platform
    });
}

/// V8's side of the code cache. Pass it to `Runtime::cache_code`.
pub const CODE: nativescript_napi::code_cache::Engine = {
    use nativescript_napi::sys::{napi_env, napi_status, napi_value};
    use std::ffi::c_void;
    extern "C" {
        fn ns_v8_run_cached(env: napi_env, source: napi_value, file: *const c_char, code: *const u8, length: usize, made: *mut *mut c_void, result: *mut napi_value) -> napi_status;
        fn ns_v8_code(env: napi_env, made: *mut c_void, out: *mut c_void, take: unsafe extern "C" fn(*mut c_void, *const u8, usize));
    }
    nativescript_napi::code_cache::Engine { run: ns_v8_run_cached, code: ns_v8_code }
};

/// Collects all garbage, for when the system runs out of memory.
///
/// # Safety
/// `env` is the env of a runtime on this thread.
pub unsafe fn low_memory(env: nativescript_napi::sys::napi_env) {
    extern "C" {
        fn ns_v8_low_memory(env: nativescript_napi::sys::napi_env);
    }
    ns_v8_low_memory(env);
}

/// Runs the platform's foreground tasks for `isolate` (from js_execute_pending_jobs).
#[no_mangle]
pub unsafe extern "C" fn ns_v8_pump(isolate: *mut v8::RealIsolate) {
    if let (Some(platform), false) = (PLATFORM.get(), isolate.is_null()) {
        let isolate = v8::Isolate::from_raw_ptr(isolate);
        while v8::Platform::pump_message_loop(platform, &isolate, false) {}
    }
}

/// Creates an isolate and enters it on this thread until it is disposed. It is created in Rust
/// because the v8 crate's inspector only works with isolates that the crate created.
#[no_mangle]
pub unsafe extern "C" fn ns_v8_isolate_new(allocator: *mut v8::Allocator, owner: *mut *mut v8::OwnedIsolate) -> *mut v8::RealIsolate {
    let allocator = v8::UniquePtr::from_raw(allocator).unwrap();
    let isolate = Box::new(v8::Isolate::new(v8::CreateParams::default().array_buffer_allocator(allocator)));
    let raw = isolate.as_raw_isolate_ptr();
    *owner = Box::into_raw(isolate);
    std::mem::transmute(raw)
}

#[no_mangle]
pub unsafe extern "C" fn ns_v8_isolate_dispose(owner: *mut v8::OwnedIsolate) {
    inspector::stop();
    drop(Box::from_raw(owner));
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
