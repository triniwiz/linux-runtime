//! Runs V8's foreground tasks, such as the steps of a garbage collection, on the runtime's main
//! loop. A task posted from another thread wakes the loop.

use nativescript_core::main_loop::MainLoop;
use nativescript_napi::event_loop::with_js;
use nativescript_napi::state::current;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

#[derive(Default)]
struct Registry {
    loops: HashMap<usize, MainLoop>,
    /// Posted before the isolate had a loop, with their delays.
    early: HashMap<usize, Vec<(Pending, f64)>>,
}

static REGISTRY: LazyLock<Mutex<Registry>> = LazyLock::new(Default::default);

struct Pending {
    isolate: usize,
    task: v8::Task,
    nestable: bool,
}

pub struct Platform;

impl v8::PlatformImpl for Platform {
    fn post_task(&self, isolate: *mut c_void, task: v8::Task) {
        post(isolate, task, 0.0, true);
    }

    fn post_non_nestable_task(&self, isolate: *mut c_void, task: v8::Task) {
        post(isolate, task, 0.0, false);
    }

    fn post_delayed_task(&self, isolate: *mut c_void, task: v8::Task, delay: f64) {
        post(isolate, task, delay, true);
    }

    fn post_non_nestable_delayed_task(&self, isolate: *mut c_void, task: v8::Task, delay: f64) {
        post(isolate, task, delay, false);
    }
}

fn post(isolate: *mut c_void, task: v8::Task, delay: f64, nestable: bool) {
    let isolate = isolate as usize;
    let pending = Pending { isolate, task, nestable };
    let mut registry = REGISTRY.lock().unwrap();
    match registry.loops.get(&isolate) {
        Some(main_loop) => attach(main_loop, pending, delay),
        None => registry.early.entry(isolate).or_default().push((pending, delay)),
    }
}

thread_local! {
    /// The isolate whose tasks run on this thread's loop.
    static ISOLATE: Cell<usize> = const { Cell::new(0) };
    static RUNNING: Cell<bool> = const { Cell::new(false) };
    /// Non-nestable tasks that came up while another task ran.
    static DEFERRED: RefCell<Vec<Pending>> = const { RefCell::new(Vec::new()) };
}

/// Sends the tasks of this thread's `isolate` to the runtime's loop.
pub fn register(isolate: usize) {
    if ISOLATE.get() == isolate {
        return;
    }
    let Some(st) = current() else { return run_early(isolate) };
    ISOLATE.set(isolate);
    let mut registry = REGISTRY.lock().unwrap();
    registry.loops.insert(isolate, st.main_loop.clone());
    for (pending, delay) in registry.early.remove(&isolate).unwrap_or_default() {
        attach(&st.main_loop, pending, delay);
    }
}

/// Without a runtime there's no loop that could run the tasks later.
fn run_early(isolate: usize) {
    let due = match REGISTRY.lock().unwrap().early.get_mut(&isolate) {
        Some(early) => early.extract_if(.., |(_, delay)| *delay == 0.0).collect::<Vec<_>>(),
        None => return,
    };
    for (pending, _) in due {
        pending.task.run();
    }
}

/// Call when `isolate` is disposed. Tasks that are still waiting won't run.
pub fn unregister(isolate: usize) {
    if ISOLATE.get() == isolate {
        ISOLATE.set(0);
    }
    let early = {
        let mut registry = REGISTRY.lock().unwrap();
        registry.loops.remove(&isolate);
        registry.early.remove(&isolate)
    };
    // may post tasks, so not while locked
    drop(early);
}

fn attach(main_loop: &MainLoop, pending: Pending, delay: f64) {
    let mut pending = Some(pending);
    main_loop.add_timer(
        Duration::try_from_secs_f64(delay).unwrap_or_default(),
        Box::new(move || {
            if let Some(pending) = pending.take() {
                run(pending);
            }
            false
        }),
    );
}

fn run(pending: Pending) {
    let Some(st) = current().filter(|_| ISOLATE.get() == pending.isolate) else {
        return;
    };
    if !pending.nestable && RUNNING.get() {
        return DEFERRED.with_borrow_mut(|d| d.push(pending));
    }
    let outer = RUNNING.replace(true);
    with_js(st, |_| pending.task.run());
    RUNNING.set(outer);
    if !outer {
        for pending in DEFERRED.take() {
            attach(&st.main_loop, pending, 0.0);
        }
    }
}
