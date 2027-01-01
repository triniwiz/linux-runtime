//! Runs the NativeScript runtime on the UI thread of a Tizen .NET app, which reaches .NET through
//! the app's own dotnet-bridge. GLib's main loop, which Tizen runs the UI on, also runs JS timers.

mod dev;
mod dotnet;
mod log;
mod nui;

use dotnet_interop::EntryPoints;
use nativescript_core::{bundle, config};
use nativescript_napi::Runtime;
use std::cell::RefCell;
use std::ffi::{c_char, CStr};
use std::path::Path;
use std::sync::Arc;

#[cfg(feature = "v8")]
const ENGINE: &str = "v8";
#[cfg(not(feature = "v8"))]
const ENGINE: &str = "quickjs";

thread_local! {
    static RUNTIME: RefCell<Option<Runtime>> = const { RefCell::new(None) };
}

/// Starts the runtime on the calling thread and runs the app. Returns 0, or 1 after logging the
/// error. The runtime keeps running after this returns, for timers and events.
///
/// - `app`: the folder with the app's JavaScript
/// - `data`: the app's writable folder; debug builds keep the files the CLI changes there
/// - `cache`: the folder for the code cache
///
/// # Safety
/// `bridge` is what the bridge's `GetEntryPoints` returned, and the strings are UTF-8 paths.
#[no_mangle]
pub unsafe extern "C" fn ns_start(bridge: *const EntryPoints, widgets: nui::Call, metadata: *const c_char, app: *const c_char, data: *const c_char, cache: *const c_char, print: log::Print) -> i32 {
    log::redirect(print);
    let path = |p| CStr::from_ptr(p).to_string_lossy().into_owned();
    match start(*bridge, widgets, &path(metadata), Path::new(&path(app)), Path::new(&path(data)), &path(cache)) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("NativeScript: {e}");
            1
        }
    }
}

fn start(bridge: EntryPoints, widgets: nui::Call, metadata: &str, packaged: &Path, data: &Path, cache: &str) -> Result<(), String> {
    if RUNTIME.with_borrow(Option::is_some) {
        return Err("already running".into());
    }
    let dev = dev::Dev::new(packaged, data);
    let app = dev.as_ref().map_or(packaged, |dev| &dev.app);
    let metadata = bundle::load_metadata(&[metadata.into()]).map_err(|e| e.to_string())?;
    #[cfg(feature = "v8")]
    {
        nativescript_v8::init(&config::v8_flags(Some(app)));
        nativescript_napi_buffer::keep();
    }
    #[cfg(not(feature = "v8"))]
    {
        extern crate nativescript_quickjs;
        let _ = config::v8_flags;
    }
    let runtime = Runtime::new(Arc::new(metadata), ENGINE)?;
    #[cfg(feature = "v8")]
    runtime.cache_code(Path::new(cache).join("code"), nativescript_v8::CODE);
    #[cfg(not(feature = "v8"))]
    let _ = cache;
    runtime.set_argv(&["nativescript".into(), app.to_string_lossy().into_owned()]);
    #[cfg(feature = "v8")]
    if dev.is_some() {
        if let Err(e) = runtime.start_inspector(9229, false, "NativeScript") {
            eprintln!("{e}");
        }
    }
    dotnet::install(&runtime, bridge)?;
    nui::install(&runtime, widgets);
    let app = app.to_path_buf();
    if let Some(dev) = dev {
        dev.listen(runtime.main_loop());
    }
    // kept even if the entry script throws, so that timers and events it already set up still run
    RUNTIME.set(Some(runtime));
    RUNTIME.with(|r| {
        // SAFETY: only `start` sets the runtime, and it does so once
        let runtime = unsafe { (*r.as_ptr()).as_ref().unwrap() };
        runtime.run_file(&app)
    })
}
