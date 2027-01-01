//! What dotnet-interop needs from the runtime.

use dotnet_interop::{napi::JsHost, EntryPoints};
use napi::{Env, JsFunction};
use nativescript_core::main_loop::MainLoop;
use nativescript_napi::{event_loop, state, Runtime};
use std::sync::{mpsc, OnceLock};
use std::thread::{self, ThreadId};

struct Host {
    thread: ThreadId,
    main_loop: MainLoop,
}

static HOST: OnceLock<Host> = OnceLock::new();

pub fn install(runtime: &Runtime, bridge: EntryPoints) -> Result<(), String> {
    dotnet_interop::attach(bridge);
    let host = HOST.get_or_init(|| Host { thread: thread::current().id(), main_loop: runtime.main_loop() });
    // SAFETY: the runtime's env, on its thread
    let env = unsafe { Env::from_raw(runtime.env() as _) };
    dotnet_interop::napi::install(&env, host, true).map_err(|e| e.to_string())?;
    // the bridge finds the app's own namespaces; Tizen's assemblies belong to the system
    runtime.run_script("NSWinRT.dotnet.registerNamespace('Tizen')", "nativescript:tizen")
}

impl JsHost for Host {
    fn is_ui_thread(&self) -> bool {
        thread::current().id() == self.thread
    }

    fn post_to_ui_thread(&self, f: Box<dyn FnOnce() + Send>) {
        if self.is_ui_thread() {
            f();
        } else {
            self.main_loop.post(f);
        }
    }

    fn run_on_ui_thread_sync(&self, f: Box<dyn FnOnce() + Send + '_>) -> bool {
        if self.is_ui_thread() {
            f();
            return true;
        }
        // SAFETY: `f` has run, or was dropped with the sender, when `recv` returns
        let f: Box<dyn FnOnce() + Send + 'static> = unsafe { std::mem::transmute(f) };
        let (done, finished) = mpsc::channel();
        self.main_loop.post(move || {
            f();
            let _ = done.send(());
        });
        finished.recv().is_ok()
    }

    fn report_error(&self, message: String) {
        eprintln!("Uncaught {message}");
    }

    fn callback_finished(&self) {
        if let Some(st) = state::current() {
            event_loop::schedule_jobs(st);
        }
    }

    fn compile(&self, env: &Env, source: &str) -> napi::Result<JsFunction> {
        env.run_script(format!("(function () {{{source}\n}})"))
    }
}
