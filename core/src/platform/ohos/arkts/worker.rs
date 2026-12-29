//! ArkTS on a worker's thread: an environment of its own, on a libuv loop that ours runs.

use super::api::*;
use super::app;
use crate::main_loop::{Guest, MainLoop};
use crate::platform::uv;
use std::cell::RefCell;
use std::ffi::{c_int, c_void};
use std::os::fd::RawFd;
use std::ptr::null_mut;
use std::rc::Rc;
use std::time::Duration;

const NOWAIT: c_int = 1;

struct Environment {
    env: Env,
    uv: *mut c_void,
    /// Without a handle libuv ignores everything else.
    alive: *mut c_void,
    timeout: unsafe extern "C" fn(*mut c_void) -> c_int,
    fd: RawFd,
}

thread_local! {
    static ENVIRONMENT: RefCell<Option<Rc<Environment>>> = const { RefCell::new(None) };
}

impl Guest for Environment {
    fn fd(&self) -> RawFd {
        self.fd
    }

    fn run(&self) -> Option<Duration> {
        let Ok(api) = api() else { return None };
        unsafe {
            (api.run_event_loop)(self.env, NOWAIT);
            u64::try_from((self.timeout)(self.uv)).ok().map(Duration::from_millis)
        }
    }
}

impl Environment {
    unsafe fn new() -> Result<Self, String> {
        let api = api()?;
        let mut env: Env = null_mut();
        let status = (api.create_runtime)((&mut env as *mut Env).cast());
        if status != 0 || env.is_null() {
            return Err(format!("creating an ArkTS environment for this worker failed ({status})"));
        }
        let environment = Self::on(api, env);
        if environment.is_err() {
            (api.destroy_runtime)((&mut env as *mut Env).cast());
        }
        environment
    }

    unsafe fn on(api: &Api, env: Env) -> Result<Self, String> {
        unsafe extern "C" fn woken(_: *mut c_void) {}
        let async_init: unsafe extern "C" fn(*mut c_void, *mut c_void, uv::AsyncCallback) -> c_int = uv::symbol(c"uv_async_init")?;
        let backend_fd: unsafe extern "C" fn(*mut c_void) -> c_int = uv::symbol(c"uv_backend_fd")?;
        let timeout = uv::symbol(c"uv_backend_timeout")?;
        let mut uv = null_mut();
        if (api.get_uv_loop)(env, &mut uv) != 0 || uv.is_null() {
            return Err("this worker's ArkTS environment has no event loop".into());
        }
        let alive = uv::handle(uv::ASYNC)?;
        if async_init(uv, alive, woken) != 0 {
            return Err("starting this worker's ArkTS loop failed".into());
        }
        Ok(Environment { env, uv, alive, timeout, fd: backend_fd(uv) })
    }
}

impl Drop for Environment {
    fn drop(&mut self) {
        let Ok(api) = api() else { return };
        unsafe {
            if let Ok(close) = uv::symbol::<unsafe extern "C" fn(*mut c_void, unsafe extern "C" fn(*mut c_void))>(c"uv_close") {
                close(self.alive, libc::free);
                (api.run_event_loop)(self.env, NOWAIT);
            }
            (api.destroy_runtime)((&mut self.env as *mut Env).cast());
        }
    }
}

/// This thread's ArkTS environment, created on first use, with the app's module name and kits.
/// Fails outside an app.
pub fn open() -> Result<(Env, &'static super::App), String> {
    let app = app().ok_or("ArkTS is only available in an app")?;
    ENVIRONMENT.with_borrow_mut(|environment| {
        if environment.is_none() {
            // SAFETY: only our workers get here, whose threads have no environment
            let new = Rc::new(unsafe { Environment::new() }?);
            MainLoop::current().host(new.clone());
            *environment = Some(new);
        }
        Ok((environment.as_ref().unwrap().env, app))
    })
}

pub fn close() {
    if let Some(environment) = ENVIRONMENT.take() {
        MainLoop::current().evict();
        drop(environment);
    }
}
