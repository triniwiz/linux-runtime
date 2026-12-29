//! Linux: GObject classes as JS classes, GTK's frame clock, SIGUSR1 for LiveSync.

pub mod frames;
pub mod gobject;
mod methods;
mod signals;

pub use gobject as objects;

use crate::event_loop;
use crate::state::State;
use nativescript_core::platform::glib::{self, MainContext};

/// Scripts to run after the shared ones they extend, before the app.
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

pub fn install<'s>(scope: &mut v8::PinScope<'s, '_>, natives: v8::Local<'s, v8::Object>) {
    gobject::install(scope, natives);
}

/// After the runtime is set up: SIGUSR1 calls `global.__onLiveSync()` (the CLI signals after
/// syncing files).
pub fn started(st: &State) {
    use nativescript_core::nsbundle::{fuses, Fuse};
    // release builds: no LiveSync hook (any same-user process could reset the UI)
    if st.parent.borrow().is_none() && fuses::get().is_on(Fuse::EnvOverrides) {
        glib::on_signal(libc::SIGUSR1, || event_loop::with_current(event_loop::livesync));
    }
}

/// Work to do after each microtask checkpoint.
pub fn drain(st: &State) {
    gobject::drain(st);
}

pub fn shutdown(st: &State) {
    gobject::shutdown(st);
}
