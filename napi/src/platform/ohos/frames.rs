//! requestAnimationFrame on the display's vsync.

use crate::event_loop::with_js;
use crate::js::*;
use crate::state::{current, state};
use crate::sys::*;
use nativescript_core::platform::frames;
use std::cell::Cell;
use std::ptr::null_mut;

#[derive(Default)]
pub struct Frames {
    handler: Cell<napi_ref>,
    frames: frames::Frames,
}

impl Frames {
    /// Whether a frame is pending (keeps the loop alive).
    pub fn pending(&self) -> bool {
        self.frames.pending()
    }

    pub fn cancel(&self) {
        self.frames.cancel();
    }
}

fn frame(time_ns: i64) {
    let Some(st) = current() else { return };
    let Frames { handler, frames } = &st.platform.frames;
    if !frames.arrived(time_ns) || handler.get().is_null() {
        return;
    }
    with_js(st, |js| {
        let time = js.number(frames::to_now_ms(time_ns, crate::natives::start()));
        let _ = js.call(js.deref(handler.get()), js.undefined(), &[time]);
    });
}

unsafe extern "C" fn request_frame(env: napi_env, _: napi_callback_info) -> napi_value {
    let st = state(env);
    st.platform.frames.frames.request(&st.main_loop, frame);
    null_mut()
}

unsafe extern "C" fn set_frame_handler(env: napi_env, info: napi_callback_info) -> napi_value {
    let st = state(env);
    let ([handler], ..) = cb_args::<1>(env, info);
    st.platform.frames.handler.set(st.js().reference(handler, 1));
    null_mut()
}

pub fn install(js: Js, natives: napi_value) {
    js.set(natives, "requestFrame", js.function("requestFrame", Some(request_frame), null_mut()));
    js.set(natives, "setFrameHandler", js.function("setFrameHandler", Some(set_frame_handler), null_mut()));
}
