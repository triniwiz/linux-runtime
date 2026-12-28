//! V8 foreground tasks on the isolate's main loop. Tasks posted from V8's
//! worker threads (GC finalization, the memory reducer, compile results) wake the loop instead
//! of waiting for the next JS call.

use crate::event_loop::{current, with_js};
use nativescript_core::main_loop::MainLoop;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

#[derive(Default)]
struct Registry {
    loops: HashMap<usize, MainLoop>,
    /// posted before the isolate was registered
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
        None => registry
            .early
            .entry(isolate)
            .or_default()
            .push((pending, delay)),
    }
}

/// The C++ isolate address V8 passes to the platform.
fn key(isolate: &v8::Isolate) -> usize {
    let raw = unsafe { isolate.as_raw_isolate_ptr() };
    unsafe { std::mem::transmute::<v8::UnsafeRawIsolatePtr, *mut c_void>(raw) as usize }
}

/// Routes `isolate`'s tasks to its loop until the registration drops.
pub struct Registration(usize);

pub fn register(isolate: &v8::Isolate, main_loop: &MainLoop) -> Registration {
    let isolate = key(isolate);
    let mut registry = REGISTRY.lock().unwrap();
    registry.loops.insert(isolate, main_loop.clone());
    for (pending, delay) in registry.early.remove(&isolate).unwrap_or_default() {
        attach(main_loop, pending, delay);
    }
    Registration(isolate)
}

impl Drop for Registration {
    fn drop(&mut self) {
        let early = {
            let mut registry = REGISTRY.lock().unwrap();
            registry.loops.remove(&self.0);
            registry.early.remove(&self.0)
        };
        drop(early); // outside the lock
    }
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

thread_local! {
    static RUNNING: Cell<bool> = const { Cell::new(false) };
    /// non-nestable tasks that came up while another task ran
    static DEFERRED: RefCell<Vec<Pending>> = const { RefCell::new(Vec::new()) };
}

fn run(pending: Pending) {
    // a task of a disposed isolate is dropped
    let Some(st) = current().filter(|st| key(&*unsafe { &*st.isolate.get() }) == pending.isolate) else {
        return;
    };
    if !pending.nestable && RUNNING.get() {
        return DEFERRED.with_borrow_mut(|d| d.push(pending));
    }
    let outer = RUNNING.replace(true);
    with_js(&st, |_| pending.task.run());
    RUNNING.set(outer);
    if !outer {
        for pending in DEFERRED.take() {
            attach(&st.main_loop, pending, 0.0);
        }
    }
}
