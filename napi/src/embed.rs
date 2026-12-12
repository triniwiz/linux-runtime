//! The C interop on the global object of an env the host made itself: for a host that embeds an
//! engine with Node-API and loads no addons, so neither `init()` of the addon nor the `engine`
//! runtime applies. The host keeps its own event loop, timers and microtasks, and dispatches this
//! thread's GLib main context ([`main_context`]) when it has work: C callbacks made on other
//! threads, and GIO's async results, arrive there.

use crate::globals;
use crate::interop;
use crate::state::{self, State};
use crate::sys::napi_env;
use nativescript_metadata::MetaSet;
use std::sync::Arc;

/// Installs `interop` on `env`'s global object. Once per thread, on the thread that runs the
/// env's JavaScript, inside a handle scope; the state lives as long as the thread.
///
/// # Safety
/// `env` is a live Node-API env of this thread.
pub unsafe fn install(env: napi_env, metadata: Arc<MetaSet>) -> Result<(), String> {
    if state::current().is_some() {
        return Err("the C interop is already installed on this thread".into());
    }
    let st: &'static State = Box::leak(Box::new(State::new(metadata, env)));
    state::set_current(st);
    interop::install(st, st.js().global());
    Ok(())
}

/// Makes C declarations globals. With `names`, each that is one gets an accessor
/// ([`globals::define_lazy`]); without, every declaration resolves, by whatever the engine allows
/// ([`globals::install`]). Returns how many accessors it defined (0 without `names`).
///
/// # Safety
/// After [`install`], on its thread, inside a handle scope.
pub unsafe fn define_globals<'a>(names: Option<impl IntoIterator<Item = &'a str>>) -> Result<usize, String> {
    let st = state::current().ok_or("the C interop is not installed on this thread")?;
    match names {
        Some(names) => Ok(globals::define_lazy(st, names)),
        None => globals::install(st)
            .map(|()| 0)
            .map_err(|_| "the metadata globals could not be installed".into()),
    }
}

/// This thread's GLib main context, as a `GMainContext*`, once [`install`] has run here.
pub fn main_context() -> Option<usize> {
    state::current().map(|st| st.main_context.context)
}
