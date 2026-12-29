//! Chrome DevTools Protocol for the engines that have a debugger (`--inspect`).

use crate::event_loop::{post, with_js};
use crate::state::{current, State};
use crate::sys::*;
use nativescript_core::inspector::{listen, Frontend};
use nativescript_core::main_loop::MainLoop;
use nativescript_core::resolve::{file_url_to_path, path_to_file_url};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::ffi::{c_char, c_void};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// Id of our own commands, whose answers stay here.
const OWN_COMMAND: i64 = -1;
/// The runtime's scripts: pauses and steps skip them.
const INTERNAL: &str = "^nativescript:";

struct Task(js_debugger_task, *mut c_void);
// SAFETY: made to be run on another thread than the one posting it
unsafe impl Send for Task {}

struct Session {
    connection: u64,
    debugger: *mut c_void,
    outbox: Sender<String>,
}
// SAFETY: engines take debugger calls from any thread
unsafe impl Send for Session {}

#[derive(Default)]
struct Scripts {
    sources: HashMap<String, String>,
    names: HashMap<String, String>,
}

pub struct Inspector {
    /// null once the runtime is gone
    engine: Mutex<Engine>,
    main_loop: MainLoop,
    tasks: Mutex<VecDeque<Task>>,
    /// ordered: `engine` first, then this
    session: Mutex<Option<Session>>,
    scripts: Mutex<Scripts>,
    waiting: Mutex<bool>,
    changed: Condvar,
    pause: AtomicBool,
}

struct Engine(napi_runtime);
// SAFETY: only passed to js_debugger_connect, which any thread may call
unsafe impl Send for Engine {}

unsafe extern "C" fn post_task(context: *mut c_void, task: js_debugger_task, data: *mut c_void) {
    let inspector = &*(context as *const Inspector);
    inspector.tasks.lock().unwrap().push_back(Task(task, data));
    inspector.changed.notify_all();
    post(&inspector.main_loop, false, Box::new(|st| {
        let inspector = st.host.inspector.borrow().clone();
        if let Some(inspector) = inspector {
            inspector.run_tasks(false);
        }
    }));
}

unsafe extern "C" fn send(context: *mut c_void, connection: u64, json: *const c_char, length: usize) {
    let inspector = &*(context as *const Inspector);
    let text = String::from_utf8_lossy(std::slice::from_raw_parts(json as *const u8, length));
    inspector.reply(connection, &text);
}

impl Inspector {
    fn run_tasks(&self, cancelled: bool) {
        loop {
            let task = self.tasks.lock().unwrap().pop_front();
            let Some(Task(run, data)) = task else { break };
            unsafe { run(data, cancelled) };
        }
    }

    fn reply(&self, connection: u64, text: &str) {
        let mut text = text.to_owned();
        if text.contains("\"Debugger.scriptParsed\"") {
            if let Ok(mut message) = serde_json::from_str::<Value>(&text) {
                let params = &mut message["params"];
                if let (Some(id), Some(name)) = (params["scriptId"].as_str(), params["url"].as_str()) {
                    self.scripts.lock().unwrap().names.insert(id.to_owned(), name.to_owned());
                    if name.starts_with('/') {
                        params["url"] = path_to_file_url(Path::new(name)).into();
                    }
                    text = message.to_string();
                }
            }
        } else if text.contains(&format!("\"id\":{OWN_COMMAND}")) {
            return;
        }
        self.outbox(connection, text);
    }

    fn outbox(&self, connection: u64, text: String) {
        if let Some(session) = self.session.lock().unwrap().as_ref().filter(|s| s.connection == connection) {
            let _ = session.outbox.send(text);
        }
    }

    /// Answers what the engine's debugger doesn't know, and translates file URLs, which the
    /// engine knows as paths. Returns what's left for the engine.
    fn translate(&self, connection: u64, text: String) -> Vec<String> {
        let Ok(mut message) = serde_json::from_str::<Value>(&text) else { return vec![text] };
        let result = match message["method"].as_str() {
            Some("Debugger.getScriptSource") => {
                let scripts = self.scripts.lock().unwrap();
                let name = message["params"]["scriptId"].as_str().and_then(|id| scripts.names.get(id));
                let source = name.and_then(|n| scripts.sources.get(n));
                json!({ "scriptSource": source.map_or("// This script ran before the debugger started.", |s| s) })
            }
            Some("Runtime.runIfWaitingForDebugger") => {
                *self.waiting.lock().unwrap() = false;
                self.changed.notify_all();
                json!({})
            }
            Some("Debugger.setBreakpointByUrl") => {
                let path = message["params"]["url"].as_str().filter(|u| u.starts_with("file:")).map(file_url_to_path);
                let Some(path) = path else { return vec![text] };
                message["params"]["url"] = path.to_string_lossy().into();
                return vec![message.to_string()];
            }
            Some("Debugger.enable") => {
                let ignore = json!({ "id": OWN_COMMAND, "method": "Debugger.setBlackboxPatterns", "params": { "patterns": [INTERNAL] } });
                return vec![text, ignore.to_string()];
            }
            Some("Debugger.setBlackboxPatterns") => {
                if let Some(patterns) = message["params"]["patterns"].as_array_mut() {
                    patterns.push(INTERNAL.into());
                }
                return vec![message.to_string()];
            }
            _ => return vec![text],
        };
        self.outbox(connection, json!({ "id": message["id"], "result": result }).to_string());
        Vec::new()
    }

    fn with_session(&self, connection: u64, f: impl FnOnce(*mut c_void)) {
        // keeps the runtime alive meanwhile
        let engine = self.engine.lock().unwrap();
        let debugger = self.session.lock().unwrap().as_ref().filter(|s| s.connection == connection).map(|s| s.debugger);
        if let Some(debugger) = debugger.filter(|_| !engine.0.is_null()) {
            f(debugger);
        }
    }

    fn receive(&self, connection: u64, text: &str) {
        self.with_session(connection, |debugger| unsafe {
            js_debugger_receive(debugger, text.as_ptr().cast(), text.len());
        });
    }

    fn end(&self, connection: Option<u64>) {
        let session = {
            let mut session = self.session.lock().unwrap();
            session.take_if(|s| connection.is_none_or(|c| c == s.connection))
        };
        if let Some(session) = session {
            unsafe { js_debugger_disconnect(session.debugger) };
        }
    }

    pub fn script(&self, name: &str, source: &str) {
        self.scripts.lock().unwrap().sources.insert(name.to_owned(), source.to_owned());
        if !name.starts_with("nativescript:") && self.pause.swap(false, Ordering::Relaxed) {
            let connection = self.session.lock().unwrap().as_ref().map(|s| s.connection);
            if let Some(connection) = connection {
                self.receive(connection, &json!({ "id": OWN_COMMAND, "method": "Debugger.pause" }).to_string());
                self.run_tasks(false);
            }
        }
    }

    fn wait(&self, st: &State) {
        eprintln!("Waiting for the debugger to connect");
        while *self.waiting.lock().unwrap() {
            with_js(st, |_| self.run_tasks(false));
            let waiting = self.waiting.lock().unwrap();
            // a task may arrive just before this waits
            let _ = self.changed.wait_timeout_while(waiting, Duration::from_millis(50), |w| {
                *w && self.tasks.lock().unwrap().is_empty()
            });
        }
        with_js(st, |_| self.run_tasks(false));
    }
}

struct Server(Arc<Inspector>);

impl Frontend for Server {
    fn connected(&self, connection: u64, outbox: Sender<String>) {
        let engine = self.0.engine.lock().unwrap();
        if engine.0.is_null() {
            return;
        }
        let debugger = unsafe { js_debugger_connect(engine.0, connection) };
        *self.0.session.lock().unwrap() = Some(Session { connection, debugger, outbox });
    }

    fn received(&self, connection: u64, message: String) {
        for message in self.0.translate(connection, message) {
            self.0.receive(connection, &message);
        }
    }

    fn disconnected(&self, connection: u64) {
        let _engine = self.0.engine.lock().unwrap();
        self.0.end(Some(connection));
    }
}

/// How often an engine with a server of its own gets to handle the frontend's messages.
const PUMP: Duration = Duration::from_millis(50);

/// Serves the engine's debugger on `port` of localhost. `wait` pauses the first script once a
/// frontend connected.
pub fn start(st: &State, engine: napi_runtime, port: u16, wait: bool, title: &str) -> Result<(), String> {
    let inspector = Arc::new(Inspector {
        engine: Mutex::new(Engine(engine)),
        main_loop: st.main_loop.clone(),
        tasks: Default::default(),
        session: Default::default(),
        scripts: Default::default(),
        waiting: Mutex::new(wait),
        changed: Default::default(),
        pause: AtomicBool::new(wait),
    });
    // the engine's copies live on in tasks it posts: never freed
    let context = Arc::into_raw(inspector.clone()) as *mut c_void;
    let host = js_debugger_host { context, post: post_task, send };
    match unsafe { js_debugger_start(st.env, engine, port, &host) } {
        1 => {
            listen(port, title, Server(inspector.clone()))?;
            *st.host.inspector.borrow_mut() = Some(inspector.clone());
            if wait {
                inspector.wait(st);
            }
            Ok(())
        }
        2 => {
            eprintln!("Debugger listening on 127.0.0.1:{port}");
            let pump = || {
                if let Some(st) = current() {
                    with_js(st, |js| drop(crate::run_script(js, "0", "nativescript:pump")));
                }
                true
            };
            st.main_loop.add_timer(PUMP, Box::new(pump));
            Ok(())
        }
        _ => Err(format!("the inspector isn't available on {}", st.host.engine)),
    }
}

pub fn shutdown(st: &State) {
    let Some(inspector) = st.host.inspector.take() else { return };
    let mut engine = inspector.engine.lock().unwrap();
    inspector.end(None);
    engine.0 = std::ptr::null_mut();
    inspector.run_tasks(true);
}
