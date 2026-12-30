//! `import nativescript from 'libnativescript.so'`: starts the runtime on the app's main thread,
//! next to ArkTS.

mod engine;
mod log;
mod uv;

use engine::{arkts, Runtime};
use nativescript_core::{bundle, config};
use nativescript_core::platform::arkts::api::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

const KITS: &str = include_str!("../kits.json");

thread_local! {
    static RUNTIME: RefCell<Option<Runtime>> = const { RefCell::new(None) };
}

fn undefined(env: Env) -> Value {
    let mut v = null_mut();
    if let Ok(api) = api() {
        unsafe { (api.get_undefined)(env, &mut v) };
    }
    v
}

fn throw(env: Env, message: &str) -> Value {
    if let Ok(api) = api() {
        let units: Vec<u16> = message.encode_utf16().collect();
        let (mut text, mut error) = (null_mut(), null_mut());
        unsafe {
            (api.create_string)(env, units.as_ptr(), units.len(), &mut text);
            (api.create_error)(env, null_mut(), text, &mut error);
            (api.throw)(env, error);
        }
    }
    null_mut()
}

fn args(env: Env, info: Info) -> Vec<Value> {
    let Ok(api) = api() else { return Vec::new() };
    let mut count = 0;
    unsafe {
        (api.get_cb_info)(env, info, &mut count, null_mut(), null_mut(), null_mut());
        let mut args = vec![null_mut(); count];
        (api.get_cb_info)(env, info, &mut count, args.as_mut_ptr(), null_mut(), null_mut());
        args
    }
}

fn text(env: Env, value: Value) -> Option<String> {
    let api = api().ok()?;
    let (mut ty, mut length) = (0, 0);
    unsafe {
        (api.type_of)(env, value, &mut ty);
        if ty != kind::STRING {
            return None;
        }
        (api.get_string)(env, value, null_mut(), 0, &mut length);
        let mut units = vec![0; length + 1];
        (api.get_string)(env, value, units.as_mut_ptr(), units.len(), &mut length);
        Some(String::from_utf16_lossy(&units[..length]))
    }
}

fn option(env: Env, options: Value, name: &CStr) -> Option<String> {
    let mut value = null_mut();
    unsafe { (api().ok()?.get_named_property)(env, options, name.as_ptr(), &mut value) };
    text(env, value)
}

/// start({ app, module, metadata?, home?, locale?, timeZone?, cache?, inspect?, host? }): runs the
/// app folder `app`. `module` is `bundle/module`, `host` the first values of `ns:arkts`'s `host`.
unsafe extern "C" fn start(env: Env, info: Info) -> Value {
    if RUNTIME.with_borrow(Option::is_some) {
        return throw(env, "NativeScript is already running");
    }
    let Some(options) = args(env, info).first().copied() else {
        return throw(env, "start expects options");
    };
    match launch(env, options) {
        Ok(()) => undefined(env),
        Err(e) => throw(env, &e),
    }
}

unsafe fn launch(env: Env, options: Value) -> Result<(), String> {
    let option = |name| option(env, options, name);
    let app = PathBuf::from(option(c"app").ok_or("start needs `app`, the app's folder")?);
    let module = option(c"module").unwrap_or_default();
    log::redirect();
    if let Some(home) = option(c"home") {
        std::env::set_var("HOME", &home);
        std::env::set_current_dir(&home).map_err(|e| format!("{home}: {e}"))?;
    }
    // engines read them there; without TZ, ICU guesses the zone from its abbreviation
    for (name, value) in [("LANG", option(c"locale")), ("TZ", option(c"timeZone"))] {
        if let Some(value) = value {
            std::env::set_var(name, value);
        }
    }
    let metadata = option(c"metadata").map_or_else(|| app.join("metadata.bin"), PathBuf::from);
    let mut runtime = engine::create(bundle::load_metadata(&[metadata])?, &config::v8_flags(Some(&app)))?;
    if let Some(cache) = option(c"cache") {
        engine::cache_code(&mut runtime, cache.into());
    }
    runtime.set_argv(&["nativescript".into(), app.to_string_lossy().into_owned()]);
    let kits = serde_json::from_str(KITS).map_err(|e| e.to_string())?;
    engine::attach(&mut runtime, env, &module, kits)?;

    let mut host = null_mut();
    (api()?.get_named_property)(env, options, c"host".as_ptr(), &mut host);
    arkts::host("host", &[host]);

    let mut uv = null_mut();
    (api()?.get_uv_loop)(env, &mut uv);
    uv::watch(uv, runtime.main_loop().fd(), ready)?;
    if let Some(port) = option(c"inspect").and_then(|p| p.parse().ok()) {
        // the port may belong to another app
        if let Err(e) = engine::inspect(&mut runtime, port) {
            eprintln!("{e}");
        }
    }
    run(runtime, &app)
}

/// The runtime stays even when the app's entry fails, to show the error and take a livesync.
fn run(runtime: Runtime, app: &Path) -> Result<(), String> {
    RUNTIME.set(Some(runtime));
    RUNTIME.with(|r| {
        // SAFETY: only `start` replaces the runtime, and it does so once
        let runtime = unsafe { (*r.as_ptr()).as_mut().unwrap() };
        runtime.run_file(app)
    })
}

unsafe extern "C" fn ready(_: *mut c_void, _: c_int, _: c_int) {
    let main_loop = RUNTIME.with(|r| (*r.as_ptr()).as_ref().map(Runtime::main_loop));
    if let Some(main_loop) = main_loop {
        arkts::scoped(|| {
            main_loop.iterate(false);
        });
    }
}

/// emit(event, ...args): runs the app's `ns:arkts` listeners and returns their result.
unsafe extern "C" fn emit(env: Env, info: Info) -> Value {
    arkts::host("emit", &args(env, info)).unwrap_or(null_mut())
}

/// expose(name, value): makes `value` available as `host[name]` of `ns:arkts`.
unsafe extern "C" fn expose(env: Env, info: Info) -> Value {
    arkts::host("expose", &args(env, info)).unwrap_or(null_mut())
}

/// livesync(): applies the app's changed files.
unsafe extern "C" fn livesync(env: Env, _: Info) -> Value {
    RUNTIME.with(|r| {
        if let Some(runtime) = (*r.as_ptr()).as_ref() {
            runtime.livesync();
        }
    });
    undefined(env)
}

unsafe extern "C" fn init(env: Env, exports: Value) -> Value {
    let Ok(api) = api() else { return exports };
    let functions: [(&CStr, Callback); 4] =
        [(c"start", start), (c"emit", emit), (c"expose", expose), (c"livesync", livesync)];
    for (name, callback) in functions {
        let (mut function, mut key) = (null_mut(), null_mut());
        let units: Vec<u16> = name.to_str().unwrap().encode_utf16().collect();
        (api.create_function)(env, name.as_ptr(), usize::MAX, callback, null_mut(), &mut function);
        (api.create_string)(env, units.as_ptr(), units.len(), &mut key);
        (api.set_property)(env, exports, key, function);
    }
    exports
}

#[repr(C)]
struct NativeModule {
    version: c_int,
    flags: c_uint,
    filename: *const c_char,
    register: unsafe extern "C" fn(Env, Value) -> Value,
    name: *const c_char,
    private: *mut c_void,
    reserved: [*mut c_void; 4],
}

/// Registers the module with ArkTS as the library loads.
extern "C" fn register() {
    unsafe {
        let library = libc::dlopen(c"libace_napi.z.so".as_ptr(), libc::RTLD_NOW);
        if library.is_null() {
            return;
        }
        let register = libc::dlsym(library, c"napi_module_register".as_ptr());
        if register.is_null() {
            return;
        }
        let register: unsafe extern "C" fn(*mut NativeModule) = std::mem::transmute(register);
        register(Box::into_raw(Box::new(NativeModule {
            version: 1,
            flags: 0,
            filename: std::ptr::null(),
            register: init,
            name: c"nativescript".as_ptr(),
            private: null_mut(),
            reserved: [null_mut(); 4],
        })));
    }
}

#[used]
#[link_section = ".init_array"]
static REGISTER: extern "C" fn() = register;
