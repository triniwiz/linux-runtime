//! Timers, microtasks and jobs on the JS thread's main loop.
//! Microtasks never run in the middle of a C call; C callbacks from other
//! threads run on the JS thread.

use crate::state::{state, State};
use crate::{report_exception, throw_error};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Condvar, Mutex};

use nativescript_core::main_loop::MainLoop;
use std::time::Duration;

pub struct Timer {
    function: v8::Global<v8::Function>,
    args: Vec<v8::Global<v8::Value>>,
    repeat: bool,
    source: u64,
}

thread_local! {
    static CURRENT: RefCell<Option<Rc<State>>> = const { RefCell::new(None) };
}

pub fn set_current(st: Option<Rc<State>>) {
    CURRENT.with(|c| *c.borrow_mut() = st);
}

pub(crate) fn current() -> Option<Rc<State>> {
    CURRENT.with(|c| c.borrow().clone())
}

/// Runs `f` with a fresh scope in the runtime's context, then reports
/// exceptions, runs microtasks and reports unhandled rejections.
pub fn with_js(st: &State, f: impl FnOnce(&mut v8::PinScope<'_, '_>)) {
    enter_js(st, f, true);
}

/// `with_js` without the microtask checkpoint, for teardown.
pub fn with_js_final(st: &State, f: impl FnOnce(&mut v8::PinScope<'_, '_>)) {
    enter_js(st, f, false);
}

fn enter_js(st: &State, f: impl FnOnce(&mut v8::PinScope<'_, '_>), run_microtasks: bool) {
    let isolate = st.isolate.get();
    let Some(context) = st.context.borrow().clone() else {
        return;
    };
    let isolate = unsafe { &mut *isolate };
    v8::scope!(let scope, isolate);
    let context = v8::Local::new(scope, &context);
    let scope = &mut v8::ContextScope::new(scope, context);
    v8::tc_scope!(let tc, scope);
    f(tc);
    // terminate() is not an error
    if tc.has_terminated() {
        return;
    }
    if let Some(exception) = tc.exception() {
        let message = tc.message();
        report_exception(tc, exception, message);
        st.uncaught.set(st.uncaught.get() + 1);
        tc.reset();
    }
    if run_microtasks {
        checkpoint(tc, st);
    }
}

/// Runs pending microtasks and reports unhandled rejections.
pub fn checkpoint(scope: &mut v8::PinScope<'_, '_>, st: &State) {
    st.microtasks_scheduled.set(false);
    scope.perform_microtask_checkpoint();
    crate::napi::drain_finalizers(st);
    crate::interop::drain_adopted(st);
    crate::platform::drain(st);
    let rejections = std::mem::take(&mut *st.rejections.borrow_mut());
    for (_, value) in rejections {
        let value = v8::Local::new(scope, &value);
        let mut text = value.to_rust_string_lossy(scope);
        if let Ok(object) = v8::Local::<v8::Object>::try_from(value) {
            let key = v8::String::new(scope, "stack").unwrap();
            if let Some(stack) = object.get(scope, key.into()).filter(|s| s.is_string()) {
                text = stack.to_rust_string_lossy(scope);
            }
        }
        eprintln!("Uncaught (in promise) {text}");
        st.uncaught.set(st.uncaught.get() + 1);
    }
}

pub extern "C" fn promise_reject_callback(message: v8::PromiseRejectMessage) {
    v8::callback_scope!(unsafe scope, &message);
    let st = state(scope);
    let promise = message.get_promise();
    match message.get_event() {
        v8::PromiseRejectEvent::PromiseRejectWithNoHandler => {
            let value = message
                .get_value()
                .unwrap_or_else(|| v8::undefined(scope).into());
            let entry = (
                v8::Global::new(scope, promise),
                v8::Global::new(scope, value),
            );
            st.rejections.borrow_mut().push(entry);
        }
        v8::PromiseRejectEvent::PromiseHandlerAddedAfterReject => {
            let mut rejections = st.rejections.borrow_mut();
            rejections.retain(|(p, _)| *p != promise);
        }
        _ => {}
    }
}

/// Makes sure microtasks queued during a C -> JS callback run soon, from the
/// main loop rather than in the middle of the C call.
pub fn schedule_microtasks(st: &State) {
    if st.microtasks_scheduled.replace(true) {
        return;
    }
    // native code may run a loop of its own inside ours
    st.main_loop.innermost().post(|| with_current(|st| with_js(st, |_| {})));
}

/// Whether the loop has work keeping it alive.
pub fn alive(st: &State) -> bool {
    !st.timers.borrow().is_empty()
        || st.loop_refs.get() > 0
        || st.microtasks_scheduled.get()
        || crate::platform::frames::pending(st)
}

/// Runs the loop until no timers / references are left.
pub fn run(st: &State) {
    with_js(st, |_| {});
    while alive(st) {
        st.main_loop.iterate(true);
    }
}

/// Returns whether the timer repeats.
fn timer_fired(id: u32) -> bool {
    let Some(st) = current() else { return false };
    let (function, args, repeat) = {
        let timers = st.timers.borrow();
        let Some(timer) = timers.get(&id) else {
            return false;
        };
        (timer.function.clone(), timer.args.clone(), timer.repeat)
    };
    if !repeat {
        let timer = st.timers.borrow_mut().remove(&id);
        drop(timer);
    }
    with_js(&st, |scope| {
        let function = v8::Local::new(scope, &function);
        let args: Vec<v8::Local<v8::Value>> =
            args.iter().map(|a| v8::Local::new(scope, a)).collect();
        let recv = v8::undefined(scope).into();
        function.call(scope, recv, &args);
    });
    // clearInterval() from the callback removes the timer
    repeat && st.timers.borrow().contains_key(&id)
}

fn add_timer<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    args: v8::FunctionCallbackArguments<'s>,
    mut rv: v8::ReturnValue<'s, v8::Value>,
    repeat: bool,
) {
    let st = state(scope);
    let Ok(function) = v8::Local::<v8::Function>::try_from(args.get(0)) else {
        return throw_error(scope, "the callback must be a function");
    };
    let delay = args
        .get(1)
        .number_value(scope)
        .filter(|d| d.is_finite())
        .unwrap_or(0.0)
        .max(0.0);
    let id = st.next_timer.get().wrapping_add(1).max(1);
    st.next_timer.set(id);
    let extra = (2..args.length())
        .map(|i| v8::Global::new(scope, args.get(i)))
        .collect();
    let interval = (delay as u32).max(if repeat { 1 } else { 0 });
    let source = st.main_loop.add_timer(Duration::from_millis(interval.into()), Box::new(move || timer_fired(id)));
    st.timers.borrow_mut().insert(
        id,
        Timer {
            function: v8::Global::new(scope, function),
            args: extra,
            repeat,
            source,
        },
    );
    rv.set(v8::Integer::new_from_unsigned(scope, id).into());
}

fn set_timeout<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    args: v8::FunctionCallbackArguments<'s>,
    rv: v8::ReturnValue<'s, v8::Value>,
) {
    add_timer(scope, args, rv, false)
}

fn set_interval<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    args: v8::FunctionCallbackArguments<'s>,
    rv: v8::ReturnValue<'s, v8::Value>,
) {
    add_timer(scope, args, rv, true)
}

fn clear_timer<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    args: v8::FunctionCallbackArguments<'s>,
    _rv: v8::ReturnValue<'s, v8::Value>,
) {
    let st = state(scope);
    let Some(id) = args.get(0).uint32_value(scope) else {
        return;
    };
    let timer = st.timers.borrow_mut().remove(&id);
    if let Some(timer) = timer {
        st.main_loop.remove_timer(timer.source);
    }
}

fn queue_microtask<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    args: v8::FunctionCallbackArguments<'s>,
    _rv: v8::ReturnValue<'s, v8::Value>,
) {
    let Ok(function) = v8::Local::<v8::Function>::try_from(args.get(0)) else {
        return throw_error(scope, "queueMicrotask expects a function");
    };
    scope.enqueue_microtask(function);
}

/// `nativescript.ref()` / `unref()`: keep the loop alive (e.g. while waiting
/// for callbacks from other threads).
fn loop_ref<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    _args: v8::FunctionCallbackArguments<'s>,
    _rv: v8::ReturnValue<'s, v8::Value>,
) {
    let st = state(scope);
    st.loop_refs.set(st.loop_refs.get() + 1);
}

fn loop_unref<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    _args: v8::FunctionCallbackArguments<'s>,
    _rv: v8::ReturnValue<'s, v8::Value>,
) {
    let st = state(scope);
    st.loop_refs.set((st.loop_refs.get() - 1).max(0));
}

pub fn install<'s>(scope: &mut v8::PinScope<'s, '_>, global: v8::Local<'s, v8::Object>) {
    fn set<'s>(
        scope: &mut v8::PinScope<'s, '_>,
        target: v8::Local<'s, v8::Object>,
        name: &str,
        f: impl v8::MapFnTo<v8::FunctionCallback>,
    ) {
        let f = v8::Function::new(scope, f).unwrap();
        let key = v8::String::new(scope, name).unwrap();
        f.set_name(key);
        target.set(scope, key.into(), f.into());
    }
    set(scope, global, "setTimeout", set_timeout);
    set(scope, global, "setInterval", set_interval);
    set(scope, global, "clearTimeout", clear_timer);
    set(scope, global, "clearInterval", clear_timer);
    set(scope, global, "queueMicrotask", queue_microtask);
    let ns = v8::Object::new(scope);
    set(scope, ns, "ref", loop_ref);
    set(scope, ns, "unref", loop_unref);
    let key = v8::String::new(scope, "nativescript").unwrap();
    global.set(scope, key.into(), ns.into());
}

/// A closure invocation posted from a foreign thread.
struct Job {
    run: Mutex<Option<Box<dyn FnOnce()>>>,
    done: Mutex<bool>,
    cv: Condvar,
}

/// Runs `f` on the JS thread and waits for it.
pub fn run_on_js_thread(main_loop: &MainLoop, f: Box<dyn FnOnce() + '_>) {
    // SAFETY: the job lives on this stack frame until the JS thread signals
    // completion, so borrowed data outlives the call.
    let f: Box<dyn FnOnce()> = unsafe { std::mem::transmute(f) };
    let job = Job {
        run: Mutex::new(Some(f)),
        done: Mutex::new(false),
        cv: Condvar::new(),
    };
    let address = &job as *const Job as usize;
    main_loop.post(move || {
        // SAFETY: the posting thread waits below
        let job = unsafe { &*(address as *const Job) };
        if let Some(f) = job.run.lock().unwrap().take() {
            f();
        }
        // notified under the lock: `job` is gone once the waiter sees `done`
        let mut done = job.done.lock().unwrap();
        *done = true;
        job.cv.notify_all();
    });
    let mut done = job.done.lock().unwrap();
    while !*done {
        done = job.cv.wait(done).unwrap();
    }
}

type Completion = Box<dyn for<'s, 'i> FnOnce(&mut v8::PinScope<'s, 'i>, &State) + Send>;

/// Keeps the loop alive until a `post` with `release` runs.
pub fn begin_pending(st: &State) {
    st.loop_refs.set(st.loop_refs.get() + 1);
}

pub fn end_pending(st: &State) {
    st.loop_refs.set((st.loop_refs.get() - 1).max(0));
}

/// Runs `f` with this thread's runtime state, if any.
pub fn with_current(f: impl FnOnce(&State)) {
    if let Some(st) = current() {
        f(&st);
    }
}

/// Runs `f` on the JS thread of `main_loop`, from any thread.
pub fn post(main_loop: &MainLoop, release: bool, f: Completion) {
    main_loop.post(move || {
        with_current(|st| {
            if release {
                end_pending(st);
            }
            with_js(st, |scope| f(scope, st));
        })
    });
}

/// Runs `f` on the thread of `main_loop` without entering JS.
pub fn post_state(main_loop: &MainLoop, f: Box<dyn FnOnce(&State) + Send>) {
    main_loop.post(move || with_current(|st| f(st)));
}

/// Calls `global.__onLiveSync()`, the hook @nativescript/core installs.
pub fn livesync(st: &State) {
    with_js(st, |scope| {
        let global = scope.get_current_context().global(scope);
        let key = v8::String::new(scope, "__onLiveSync").unwrap();
        if let Some(f) = global.get(scope, key.into()).and_then(|f| v8::Local::<v8::Function>::try_from(f).ok()) {
            let recv = v8::undefined(scope).into();
            f.call(scope, recv, &[]);
        }
    });
}
