//! Runs the NativeScript runtime on the UI thread of a Tizen .NET app, which reaches .NET through
//! the app's own dotnet-bridge. GLib's main loop, which Tizen runs the UI on, also runs JS timers.

mod dotnet;
mod log;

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

/// Starts the runtime on the calling thread and runs the app folder `app`. Returns 0, or 1 when
/// that failed; the error is logged. The runtime stays, so timers and events keep running.
///
/// # Safety
/// `bridge` is what the bridge's `GetEntryPoints` returned, and the strings are UTF-8 paths.
#[no_mangle]
pub unsafe extern "C" fn ns_start(bridge: *const EntryPoints, metadata: *const c_char, app: *const c_char, print: log::Print) -> i32 {
    log::redirect(print);
    let path = |p| CStr::from_ptr(p).to_string_lossy().into_owned();
    match start(*bridge, &path(metadata), Path::new(&path(app))) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("NativeScript: {e}");
            1
        }
    }
}

fn start(bridge: EntryPoints, metadata: &str, app: &Path) -> Result<(), String> {
    if RUNTIME.with_borrow(Option::is_some) {
        return Err("already running".into());
    }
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
    runtime.set_argv(&["nativescript".into(), app.to_string_lossy().into_owned()]);
    dotnet::install(&runtime, bridge)?;
    // it stays even when the app's entry fails, to run what the entry did start
    RUNTIME.set(Some(runtime));
    RUNTIME.with(|r| {
        // SAFETY: only `start` sets the runtime, and it does so once
        let runtime = unsafe { (*r.as_ptr()).as_ref().unwrap() };
        runtime.run_file(app)
    })
}
