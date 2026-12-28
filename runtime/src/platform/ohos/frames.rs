//! requestAnimationFrame on the display's vsync.

use crate::event_loop::{current, with_js};
use crate::state::{state, State};
use nativescript_core::platform::frames;
use std::cell::RefCell;

type Args<'s> = v8::FunctionCallbackArguments<'s>;
type Rv<'s> = v8::ReturnValue<'s, v8::Value>;

#[derive(Default)]
pub struct Frames {
    handler: RefCell<Option<v8::Global<v8::Function>>>,
    frames: frames::Frames,
}

fn frame(time_ns: i64) {
    let Some(st) = current() else { return };
    if !st.frames.frames.arrived(time_ns) {
        return;
    }
    let Some(handler) = st.frames.handler.borrow().clone() else {
        return;
    };
    with_js(&st, |scope| {
        let handler = v8::Local::new(scope, handler);
        let time = v8::Number::new(scope, frames::to_now_ms(time_ns, crate::natives::start())).into();
        let recv = v8::undefined(scope).into();
        handler.call(scope, recv, &[time]);
    });
}

/// Whether a frame is pending (keeps the loop alive).
pub fn pending(st: &State) -> bool {
    st.frames.frames.pending()
}

pub fn cancel(st: &State) {
    st.frames.frames.cancel();
}

fn request_frame<'s>(scope: &mut v8::PinScope<'s, '_>, _args: Args<'s>, _rv: Rv<'s>) {
    let st = state(scope);
    st.frames.frames.request(&st.main_loop, frame);
}

fn set_frame_handler<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, _rv: Rv<'s>) {
    let st = state(scope);
    if let Ok(f) = v8::Local::<v8::Function>::try_from(args.get(0)) {
        *st.frames.handler.borrow_mut() = Some(v8::Global::new(scope, f));
    }
}

pub fn install<'s>(scope: &mut v8::PinScope<'s, '_>, natives: v8::Local<'s, v8::Object>) {
    for (name, f) in [
        ("requestFrame", v8::Function::new(scope, request_frame)),
        ("setFrameHandler", v8::Function::new(scope, set_frame_handler)),
    ] {
        let key = v8::String::new(scope, name).unwrap();
        natives.set(scope, key.into(), f.unwrap().into());
    }
}
