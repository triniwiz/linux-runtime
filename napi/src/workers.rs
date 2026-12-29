//! Web Workers: one thread, engine and main loop per worker. clone.js serializes the messages.

use crate::event_loop::{hold, post};
use crate::js::*;
use crate::state::{current, state, State};
use crate::sys::*;
use crate::Runtime;
use nativescript_core::main_loop::MainLoop;
use nativescript_metadata::MetaSet;
use std::path::PathBuf;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

struct Message(String, Vec<Vec<u8>>);

struct Engine(napi_runtime);
// SAFETY: only passed to js_terminate, which any thread may call
unsafe impl Send for Engine {}

#[derive(Default)]
pub struct Link {
    /// set while the worker runs, messages queue until then
    main_loop: Mutex<Option<MainLoop>>,
    pending: Mutex<Vec<Message>>,
    engine: Mutex<Option<Engine>>,
    terminated: AtomicBool,
    finished: Mutex<bool>,
    finish: Condvar,
}

pub struct Parent {
    main_loop: MainLoop,
    id: u32,
    link: Arc<Link>,
}

impl Parent {
    pub fn terminated(&self) -> bool {
        self.link.terminated.load(Ordering::SeqCst)
    }
}

/// Worker threads get the usual main thread stack: engines recurse deeper than Rust's 2 MB.
const STACK: usize = 8 << 20;

fn dispatch(st: &State, id: u32, kind: &str, data: &[napi_value]) {
    let js = st.js();
    let args = [&[js.uint(id), js.string(kind)], data].concat();
    let _ = js.call(js.deref(st.host.worker_dispatch.get()), js.undefined(), &args);
}

fn deliver(main_loop: &MainLoop, id: u32, Message(text, buffers): Message) {
    let emit = move |st: &State| {
        let js = st.js();
        let buffers: Vec<napi_value> = buffers.iter().map(|b| js.copy_buffer(b)).collect();
        dispatch(st, id, "message", &[js.string(&text), js.array(&buffers)]);
    };
    post(main_loop, false, Box::new(emit));
}

fn run_worker(meta: Arc<MetaSet>, engine: &str, path: PathBuf, parent: Parent) -> Result<(), String> {
    let link = parent.link.clone();
    let rt = Runtime::new_worker(meta, engine, parent)?;
    let st = rt.state();
    hold(st); // released by close() / terminate()
    unsafe { js_watch_termination(rt.engine(), link.terminated.as_ptr()) };
    *link.engine.lock().unwrap() = Some(Engine(rt.engine()));
    {
        let mut main_loop = link.main_loop.lock().unwrap();
        *main_loop = Some(st.main_loop.clone());
        for message in link.pending.lock().unwrap().drain(..) {
            deliver(&st.main_loop, 0, message);
        }
    }
    let result = match link.terminated.load(Ordering::SeqCst) {
        true => Ok(()),
        false => rt.run_file(&path).and_then(|_| rt.run_event_loop()),
    };
    *link.main_loop.lock().unwrap() = None;
    link.engine.lock().unwrap().take();
    result.map_err(|e| st.host.last_error.take().unwrap_or(e))
}

/// workerSpawn(path) -> id
unsafe extern "C" fn spawn(env: napi_env, info: napi_callback_info) -> napi_value {
    let st = state(env);
    let js = st.js();
    let (a, ..) = cb_args::<1>(env, info);
    let path = nativescript_core::resolve::worker_script(&js.to_string(a[0]));
    if !nativescript_core::nsbundle::is_file(&path) {
        js.throw(&format!("Worker script not found: {}", path.display()));
        return null_mut();
    }
    let id = st.host.next_id();
    let link = Arc::new(Link::default());
    let (meta, engine, main_loop) = (st.meta.clone(), st.host.engine.clone(), st.main_loop.clone());
    let worker = link.clone();
    let spawned = std::thread::Builder::new().name(format!("worker-{id}")).stack_size(STACK).spawn(move || {
        let parent = Parent { main_loop: main_loop.clone(), id, link: worker.clone() };
        let error = run_worker(meta, &engine, path, parent)
            .err()
            .filter(|e| !e.is_empty() && !worker.terminated.load(Ordering::SeqCst));
        *worker.finished.lock().unwrap() = true;
        worker.finish.notify_all();
        let exit = move |st: &State| {
            st.host.workers.borrow_mut().remove(&id);
            if let Some(e) = error {
                dispatch(st, id, "error", &[st.js().string(&e)]);
            }
            dispatch(st, id, "exit", &[]);
        };
        post(&main_loop, true, Box::new(exit));
    });
    if let Err(e) = spawned {
        js.throw(&format!("Worker: {e}"));
        return null_mut();
    }
    st.host.workers.borrow_mut().insert(id, link);
    hold(st); // released by the exit event
    js.uint(id)
}

/// workerPost(id, json, buffers): id 0 posts from a worker to its parent.
unsafe extern "C" fn post_message(env: napi_env, info: napi_callback_info) -> napi_value {
    let st = state(env);
    let js = st.js();
    let (a, ..) = cb_args::<3>(env, info);
    let id = js.f64_of(a[0]).unwrap_or(0.0) as u32;
    let buffers = js.items(a[2]).into_iter().filter_map(|b| js.bytes_of(b)).collect();
    let message = Message(js.to_string(a[1]), buffers);
    if id == 0 {
        if let Some(parent) = &st.host.parent {
            deliver(&parent.main_loop, parent.id, message);
        }
        return null_mut();
    }
    let link = st.host.workers.borrow().get(&id).cloned();
    if let Some(link) = link {
        // hold the lock so the worker can't start draining in between
        let main_loop = link.main_loop.lock().unwrap();
        match &*main_loop {
            Some(main_loop) => deliver(main_loop, 0, message),
            None => link.pending.lock().unwrap().push(message),
        }
    }
    null_mut()
}

fn stop_loop(st: &State) {
    st.loop_refs.set(0);
    let timers = std::mem::take(&mut *st.timers.borrow_mut());
    drop(timers);
    crate::platform::stop(st);
}

fn stop_worker(link: &Link) {
    if link.terminated.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Some(Engine(runtime)) = &*link.engine.lock().unwrap() {
        unsafe { js_terminate(*runtime) };
    }
    if let Some(main_loop) = &*link.main_loop.lock().unwrap() {
        main_loop.post(|| {
            if let Some(st) = current() {
                stop_loop(st);
            }
        });
    }
}

unsafe extern "C" fn terminate(env: napi_env, info: napi_callback_info) -> napi_value {
    let st = state(env);
    let (a, ..) = cb_args::<1>(env, info);
    let link = st.host.workers.borrow().get(&(st.js().f64_of(a[0]).unwrap_or(0.0) as u32)).cloned();
    if let Some(link) = link {
        stop_worker(&link);
    }
    null_mut()
}

unsafe extern "C" fn close(env: napi_env, _: napi_callback_info) -> napi_value {
    stop_loop(state(env));
    null_mut()
}

unsafe extern "C" fn set_dispatch(env: napi_env, info: napi_callback_info) -> napi_value {
    let st = state(env);
    let (a, ..) = cb_args::<1>(env, info);
    st.js().delete_ref(st.host.worker_dispatch.replace(st.js().reference(a[0], 1)));
    null_mut()
}

pub fn install(st: &State, natives: napi_value) {
    let js = st.js();
    js.set_functions(
        natives,
        &[
            ("workerSpawn", spawn),
            ("workerPost", post_message),
            ("workerTerminate", terminate),
            ("workerClose", close),
            ("workerSetDispatch", set_dispatch),
        ],
    );
    js.set(natives, "isWorker", js.boolean(st.host.parent.is_some()));
}

/// How long a runtime being dropped waits for a worker, which may be in a blocking native call.
const PATIENCE: Duration = Duration::from_millis(500);

/// Terminates the workers of a runtime being dropped. Waits for them: the process may exit next,
/// which breaks engines still running.
pub fn shutdown(st: &State) {
    let workers = std::mem::take(&mut *st.host.workers.borrow_mut());
    workers.values().for_each(|link| stop_worker(link));
    for link in workers.values() {
        let finished = link.finished.lock().unwrap();
        let _ = link.finish.wait_timeout_while(finished, PATIENCE, |finished| !*finished);
    }
}
