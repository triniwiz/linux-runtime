//! Timers and jobs on the thread's `MainLoop`, as in the V8 runtime.

use crate::js::*;
use crate::state::{current, state, State};
use crate::sys::*;
use nativescript_core::main_loop::MainLoop;
use std::ptr::null_mut;
use std::time::Duration;

pub struct Timer {
    env: napi_env,
    function: napi_ref,
    args: Vec<napi_ref>,
    repeat: bool,
    source: u64,
}

impl Drop for Timer {
    fn drop(&mut self) {
        let js = Js(self.env);
        js.delete_ref(self.function);
        for a in &self.args {
            js.delete_ref(*a);
        }
    }
}

/// Reports the pending exception as uncaught.
pub fn report_pending(st: &State) {
    let js = st.js();
    if let Some(e) = js.take_exception() {
        if st.terminated() {
            return;
        }
        // a Node-API host reports it (process 'uncaughtException')
        #[cfg(not(feature = "engine"))]
        unsafe {
            napi_fatal_exception(js.0, e);
        }
        #[cfg(feature = "engine")]
        {
            // @nativescript/core's hook
            if let Ok(hook) = js.get(js.global(), "__onUncaughtError") {
                if js.type_of(hook) == FUNCTION {
                    let _ = js.call(hook, js.undefined(), &[e]);
                    js.clear_exception();
                }
            }
            let text = js.describe(e);
            eprintln!("Uncaught {text}");
            *st.host.last_error.borrow_mut() = Some(text);
        }
        st.uncaught.set(st.uncaught.get() + 1);
    }
}

/// Runs `f` in a handle scope, then reports exceptions and runs pending jobs.
pub fn with_js(st: &State, f: impl FnOnce(Js)) {
    if st.terminated() {
        return;
    }
    let js = st.js();
    let mut scope = null_mut();
    unsafe { napi_open_handle_scope(js.0, &mut scope) };
    f(js);
    report_pending(st);
    checkpoint(st);
    unsafe { napi_close_handle_scope(js.0, scope) };
}

/// Runs pending jobs (microtasks) and reports unhandled rejections.
pub fn checkpoint(st: &State) {
    let js = st.js();
    st.jobs_scheduled.set(false);
    // a Node-API host drains its own microtasks
    #[cfg(not(feature = "engine"))]
    let _ = js;
    // a job that throws stops the queue: report and continue
    #[cfg(feature = "engine")]
    while unsafe { js_execute_pending_jobs(js.0) } != 0 {
        if !js.is_exception_pending() {
            break;
        }
        report_pending(st);
    }
    // after the jobs: engines may run finalizers there (Hermes)
    crate::state::drain_adopted(st);
    crate::platform::drain(st);
    let flush = st.flush_rejections.get();
    if !flush.is_null() {
        let _ = js.call(js.deref(flush), js.undefined(), &[]);
        report_pending(st);
    }
}

/// Runs jobs queued by a C -> JS callback from the main loop, not mid C call.
pub fn schedule_jobs(st: &State) {
    if st.jobs_scheduled.replace(true) {
        return;
    }
    // native code may run a loop of its own inside ours
    st.main_loop.innermost().post(|| {
        if let Some(st) = current() {
            with_js(st, |_| {});
        }
    });
}

pub fn alive(st: &State) -> bool {
    !st.timers.borrow().is_empty() || st.loop_refs.get() > 0 || st.jobs_scheduled.get() || crate::platform::alive(st)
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
        let Some(t) = timers.get(&id) else { return false };
        (t.function, t.args.clone(), t.repeat)
    };
    // a one-shot timer's refs must outlive the call
    let one_shot = if repeat {
        None
    } else {
        st.timers.borrow_mut().remove(&id)
    };
    with_js(st, |js| {
        let argv: Vec<napi_value> = args.iter().map(|a| js.deref(*a)).collect();
        let _ = js.call(js.deref(function), js.undefined(), &argv);
    });
    drop(one_shot);
    // clearInterval() from the callback removes the timer
    repeat && st.timers.borrow().contains_key(&id)
}

unsafe fn add_timer(env: napi_env, info: napi_callback_info, repeat: bool) -> napi_value {
    let st = state(env);
    let js = st.js();
    let mut argc = 0usize;
    napi_get_cb_info(env, info, &mut argc, null_mut(), null_mut(), null_mut());
    let mut argv = vec![null_mut(); argc.max(2)];
    let undefined = js.undefined();
    argv.iter_mut().for_each(|a| *a = undefined);
    napi_get_cb_info(
        env,
        info,
        &mut argc,
        argv.as_mut_ptr(),
        null_mut(),
        null_mut(),
    );
    if js.type_of(argv[0]) != FUNCTION {
        js.throw_type("the callback must be a function");
        return null_mut();
    }
    let delay = js
        .f64_of(argv[1])
        .ok()
        .filter(|d| d.is_finite())
        .unwrap_or(0.0)
        .max(0.0);
    let id = st.next_timer.get().wrapping_add(1).max(1);
    st.next_timer.set(id);
    let interval = (delay as u32).max(repeat as u32);
    let source = st.main_loop.add_timer(Duration::from_millis(interval.into()), Box::new(move || timer_fired(id)));
    let timer = Timer {
        env,
        function: js.reference(argv[0], 1),
        args: argv.iter().skip(2).map(|a| js.reference(*a, 1)).collect(),
        repeat,
        source,
    };
    st.timers.borrow_mut().insert(id, timer);
    js.uint(id)
}

unsafe extern "C" fn set_timeout(env: napi_env, info: napi_callback_info) -> napi_value {
    add_timer(env, info, false)
}

unsafe extern "C" fn set_interval(env: napi_env, info: napi_callback_info) -> napi_value {
    add_timer(env, info, true)
}

unsafe extern "C" fn clear_timer(env: napi_env, info: napi_callback_info) -> napi_value {
    let st = state(env);
    let (a, ..) = cb_args::<1>(env, info);
    let id = st.js().f64_of(a[0]).unwrap_or(0.0) as u32;
    let timer = st.timers.borrow_mut().remove(&id);
    if let Some(timer) = timer {
        st.main_loop.remove_timer(timer.source);
    }
    null_mut()
}

unsafe extern "C" fn loop_ref(env: napi_env, _: napi_callback_info) -> napi_value {
    let st = state(env);
    st.loop_refs.set(st.loop_refs.get() + 1);
    null_mut()
}

unsafe extern "C" fn loop_unref(env: napi_env, _: napi_callback_info) -> napi_value {
    let st = state(env);
    st.loop_refs.set((st.loop_refs.get() - 1).max(0));
    null_mut()
}

unsafe extern "C" fn report_rejection(env: napi_env, info: napi_callback_info) -> napi_value {
    let st = state(env);
    let (a, ..) = cb_args::<1>(env, info);
    eprintln!("Uncaught (in promise) {}", st.js().describe(a[0]));
    st.uncaught.set(st.uncaught.get() + 1);
    null_mut()
}

/// Rejection tracking through the engine's `onUnhandledPromiseRejectionTracker` hook.
const REJECTIONS: &str = r#"(function (report) {
  const pending = new Map();
  Object.defineProperty(globalThis, 'onUnhandledPromiseRejectionTracker', {
    value(promise, reason, handled) {
      if (handled) pending.delete(promise);
      else pending.set(promise, reason);
    },
  });
  return function flush() {
    if (pending.size === 0) return;
    const reasons = [...pending.values()];
    pending.clear();
    for (const r of reasons) report(r);
  };
})"#;

pub fn install(st: &State, global: napi_value) -> JsResult<()> {
    let js = st.js();
    type Cb = unsafe extern "C" fn(napi_env, napi_callback_info) -> napi_value;
    for (name, cb) in [
        ("setTimeout", set_timeout as Cb),
        ("setInterval", set_interval),
        ("clearTimeout", clear_timer),
        ("clearInterval", clear_timer),
    ] {
        js.set(global, name, js.function(name, Some(cb), null_mut()));
    }
    let ns = js.object();
    js.set(ns, "ref", js.function("ref", Some(loop_ref), null_mut()));
    js.set(
        ns,
        "unref",
        js.function("unref", Some(loop_unref), null_mut()),
    );
    js.set(global, "nativescript", ns);

    let init = crate::run_script(js, REJECTIONS, "nativescript:rejections")?;
    let report = js.function("report", Some(report_rejection), null_mut());
    let flush = js.call(init, js.undefined(), &[report])?;
    st.flush_rejections.set(js.reference(flush, 1));
    Ok(())
}

/// Runs `f` on the JS thread of `main_loop` (from any thread), then drains jobs.
/// `release` drops a loop reference taken with [`hold`].
pub fn post(main_loop: &MainLoop, release: bool, f: Box<dyn FnOnce(&State) + Send>) {
    main_loop.post(move || {
        if let Some(st) = current() {
            if release {
                st.loop_refs.set((st.loop_refs.get() - 1).max(0));
            }
            with_js(st, |_| f(st));
        }
    });
}

/// Keeps the loop alive until a matching `post(.., release = true, ..)`.
pub fn hold(st: &State) {
    st.loop_refs.set(st.loop_refs.get() + 1);
}

/// Calls `global.__onLiveSync()`, the hook @nativescript/core installs.
pub fn livesync(st: &State) {
    with_js(st, |js| {
        if let Ok(f) = js.get(js.global(), "__onLiveSync") {
            if js.type_of(f) == FUNCTION {
                let _ = js.call(f, js.undefined(), &[]);
            }
        }
    });
}
