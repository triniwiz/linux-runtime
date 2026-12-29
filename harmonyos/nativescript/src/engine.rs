//! The runtime on the engine picked by a Cargo feature.

#[cfg(feature = "v8")]
pub use nativescript_runtime::{platform::arkts, Runtime};
#[cfg(not(feature = "v8"))]
pub use nativescript_napi::{platform::arkts, Runtime};

use nativescript_core::platform::arkts::api::Env;
use nativescript_metadata::MetaSet;

#[cfg(not(any(feature = "v8", feature = "v8-napi", feature = "quickjs", feature = "hermes", feature = "jsvm")))]
compile_error!("pick an engine: v8, v8-napi, quickjs, hermes or jsvm");

#[cfg(feature = "quickjs")]
extern crate nativescript_quickjs;
#[cfg(feature = "hermes")]
extern crate nativescript_hermes;

/// Starts the engine. `flags` are V8's.
#[cfg(feature = "v8")]
pub fn create(metadata: MetaSet, flags: &str) -> Result<Runtime, String> {
    nativescript_runtime::set_v8_flags(flags)?;
    Runtime::new(metadata)
}

/// Starts the engine. `flags` are V8's.
#[cfg(not(feature = "v8"))]
pub fn create(metadata: MetaSet, flags: &str) -> Result<Runtime, String> {
    nativescript_napi::compat::keep();
    #[cfg(not(feature = "quickjs"))]
    nativescript_napi_buffer::keep();
    #[cfg(feature = "v8-napi")]
    nativescript_v8::init(flags);
    #[cfg(feature = "jsvm")]
    nativescript_jsvm::init(flags);
    let _ = flags;
    let name = if cfg!(feature = "quickjs") {
        "quickjs"
    } else if cfg!(feature = "hermes") {
        "hermes"
    } else if cfg!(feature = "jsvm") {
        "jsvm"
    } else {
        "v8"
    };
    Runtime::new(metadata.into(), name)
}

/// # Safety
/// See `arkts::attach`.
pub unsafe fn attach(runtime: &mut Runtime, env: Env, module: &str, kits: serde_json::Value) -> Result<(), String> {
    #[cfg(feature = "v8")]
    return runtime.attach_arkts(env, module, kits);
    #[cfg(not(feature = "v8"))]
    {
        let _ = runtime;
        arkts::attach(env, module, kits)
    }
}

pub fn cache_code(runtime: &mut Runtime, dir: std::path::PathBuf) {
    #[cfg(feature = "v8")]
    runtime.cache_code(dir);
    #[cfg(not(feature = "v8"))]
    let _ = (runtime, dir);
}

pub fn inspect(runtime: &mut Runtime, port: u16) -> Result<(), String> {
    runtime.start_inspector(port, false, "NativeScript")
}
