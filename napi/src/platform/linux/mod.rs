//! Linux: GObject classes as JS classes, SIGUSR1 for LiveSync, and the addon for Node-API hosts.

#[cfg(not(feature = "engine"))]
pub mod addon;
#[cfg(not(feature = "engine"))]
pub mod embed;
pub mod gobject;

pub use gobject as objects;

use crate::js::Js;
use crate::state::State;
use crate::sys::napi_value;
use nativescript_core::platform::glib::MainContext;

/// Scripts to run after the shared ones they extend, before the app.
#[cfg(feature = "engine")]
pub const SCRIPTS: &[(&str, &str)] = &[
    ("nativescript:glib", include_str!("../../../../core/js/linux/glib.js")),
    ("nativescript:gobject", include_str!("../../../../core/js/linux/gobject.js")),
];

/// A runtime's state of this platform.
pub struct Data {
    pub gobjects: gobject::GObjects,
    main_context: MainContext,
}

impl Data {
    pub fn new() -> Self {
        Data { gobjects: Default::default(), main_context: MainContext::for_current_thread() }
    }

    pub fn main_loop(&self) -> nativescript_core::main_loop::MainLoop {
        self.main_context.main_loop()
    }
}

pub fn install(js: Js, natives: napi_value) {
    for (name, cb) in gobject::NATIVES {
        js.set(natives, name, js.function(name, Some(cb), std::ptr::null_mut()));
    }
}

/// After the runtime is set up: SIGUSR1 calls `global.__onLiveSync()` (the CLI signals after
/// syncing files).
#[cfg(feature = "engine")]
pub fn started(st: &State) {
    use nativescript_core::nsbundle::{fuses, Fuse};
    // release builds: no LiveSync hook (any same-user process could reset the UI)
    if st.host.parent.is_none() && fuses::get().is_on(Fuse::EnvOverrides) {
        nativescript_core::platform::glib::on_signal(libc::SIGUSR1, || {
            if let Some(st) = crate::state::current() {
                crate::event_loop::livesync(st);
            }
        });
    }
}

/// Whether something keeps the loop alive.
pub fn alive(_: &State) -> bool {
    false
}

#[cfg(feature = "engine")]
pub fn stop(_: &State) {}

/// Work to do after each checkpoint.
pub fn drain(st: &State) {
    gobject::drain(st);
}

#[cfg(feature = "engine")]
pub fn shutdown(st: &State) {
    gobject::shutdown(st);
}
