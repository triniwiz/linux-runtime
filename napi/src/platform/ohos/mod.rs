//! HarmonyOS: ArkTS objects and classes in JS.

pub mod arkts;
mod frames;
pub mod objects;

use crate::js::Js;
use crate::state::State;
use crate::sys::napi_value;
use nativescript_core::main_loop::MainLoop;

/// Scripts to run after the shared ones they extend, before the app.
pub const SCRIPTS: &[(&str, &str)] = &[
    ("nativescript:arkts-proxy", include_str!("../../../../core/js/ohos/arkts-proxy.js")),
    ("nativescript:arkts", include_str!("../../../../core/js/ohos/arkts.js")),
];

/// A runtime's state of this platform.
pub struct Data {
    arkts: arkts::Data,
    frames: frames::Frames,
}

impl Data {
    pub fn new() -> Self {
        Data { arkts: Default::default(), frames: Default::default() }
    }

    pub fn main_loop(&self) -> MainLoop {
        MainLoop::current()
    }
}

pub fn install(js: Js, natives: napi_value) {
    arkts::install(js, natives);
    frames::install(js, natives);
}

/// After the runtime is set up.
pub fn started(_: &State) {}

/// Whether something keeps the loop alive.
pub fn alive(st: &State) -> bool {
    st.platform.frames.pending()
}

/// Work to do after each checkpoint.
pub fn drain(st: &State) {
    arkts::drain(st);
}

pub fn stop(st: &State) {
    st.platform.frames.cancel();
}

pub fn shutdown(st: &State) {
    st.platform.frames.cancel();
    arkts::shutdown(st);
}
