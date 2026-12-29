//! HarmonyOS: ArkTS objects and classes in JS, and its vsync.

pub mod arkts;
pub mod frames;
pub mod objects;

use crate::state::State;
use crate::Runtime;
use nativescript_core::main_loop::MainLoop;
use std::cell::RefCell;
use std::rc::Rc;

/// Scripts to run after the shared ones they extend, before the app.
pub const SCRIPTS: &[(&str, &str)] = &[("nativescript:arkts", include_str!("../../../../core/js/ohos/arkts.js"))];

/// A runtime's state of this platform.
pub struct Data {
    pub arkts: RefCell<Option<Rc<arkts::Bridge>>>,
}

impl Data {
    pub fn new() -> Self {
        Data { arkts: Default::default() }
    }

    pub fn main_loop(&self) -> MainLoop {
        MainLoop::current()
    }
}

pub fn install<'s>(scope: &mut v8::PinScope<'s, '_>, natives: v8::Local<'s, v8::Object>) {
    arkts::install(scope, natives);
}

/// After the runtime is set up.
pub fn started(_st: &State) {}

/// Work to do after each microtask checkpoint.
pub fn drain(st: &State) {
    arkts::drain(st);
}

pub fn shutdown(st: &State) {
    arkts::shutdown(st);
}

impl Runtime {
    /// Connects the ArkTS environment of this thread. `module` is `bundle/module` of the app and
    /// `kits` maps the SDK's `@kit.*` modules.
    ///
    /// # Safety
    /// `env` is this thread's ArkTS `napi_env`, inside a handle scope.
    pub unsafe fn attach_arkts(&mut self, env: nativescript_core::platform::arkts::api::Env, module: &str, kits: serde_json::Value) -> Result<(), String> {
        v8::scope!(let scope, &mut **self.isolate);
        let context = v8::Local::new(scope, &self.context);
        let scope = &mut v8::ContextScope::new(scope, context);
        let bridge = arkts::Bridge::new(scope, env, nativescript_core::platform::arkts::set_app(module, kits)?)?;
        *self.state.platform.arkts.borrow_mut() = Some(Rc::new(bridge));
        Ok(())
    }
}
