//! An engine's compiled code of the app's scripts, kept between launches.

use crate::js::{self, JsResult};
use crate::state::State;
use crate::sys::*;
use nativescript_core::code_cache::{hash, read, write, MIN_SOURCE, WRITE_DELAY};
use std::cell::RefCell;
use std::ffi::{c_char, c_void, CString};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

/// What an engine that can keep its code provides.
#[derive(Clone, Copy)]
pub struct Engine {
    /// Runs a script with the code of an earlier launch: (env, source, name, code, its length,
    /// script, result). The code is null when there is none. Without code that the engine takes,
    /// `script` is set to what `code` makes it from.
    pub run: unsafe extern "C" fn(napi_env, napi_value, *const c_char, *const u8, usize, *mut *mut c_void, *mut napi_value) -> napi_status,
    /// Hands the code of `script` to the callback, and frees `script`.
    pub code: unsafe extern "C" fn(napi_env, *mut c_void, *mut c_void, unsafe extern "C" fn(*mut c_void, *const u8, usize)),
}

pub struct CodeCache {
    engine: Engine,
    dir: PathBuf,
    used: RefCell<Vec<String>>,
    pending: RefCell<Vec<(String, *mut c_void)>>,
}

impl CodeCache {
    pub fn new(dir: PathBuf, engine: Engine) -> Self {
        CodeCache { engine, dir, used: Default::default(), pending: Default::default() }
    }

    fn add(&self, st: &State, name: String, script: *mut c_void) {
        let mut pending = self.pending.borrow_mut();
        if pending.is_empty() {
            st.main_loop.add_timer(WRITE_DELAY, Box::new(|| {
                if let Some(st) = crate::state::current() {
                    if let Some(cache) = st.host.code_cache.get() {
                        cache.save(st);
                    }
                }
                false
            }));
        }
        pending.push((name, script));
    }

    fn save(&self, st: &State) {
        unsafe extern "C" fn take(out: *mut c_void, code: *const u8, length: usize) {
            *out.cast::<Vec<u8>>() = std::slice::from_raw_parts(code, length).to_vec();
        }
        let mut files = Vec::new();
        for (name, script) in self.pending.take() {
            let mut code = Vec::new();
            // SAFETY: `run` made the script, and this is the only use of it
            unsafe { (self.engine.code)(st.env, script, (&raw mut code).cast(), take) };
            if !code.is_empty() {
                files.push((name, code));
            }
        }
        let (dir, used) = (self.dir.clone(), self.used.borrow().clone());
        std::thread::spawn(move || {
            if let Err(e) = write(&dir, &used, &files) {
                eprintln!("code cache: {}: {e}", dir.display());
            }
        });
    }
}

/// Runs a script of the app, with the code of an earlier launch if there is any.
pub fn run_script(st: &State, source: &str, path: &Path) -> JsResult<napi_value> {
    let (js, name) = (st.js(), path.to_string_lossy());
    let cache = match st.host.code_cache.get() {
        Some(cache) if source.len() >= MIN_SOURCE => cache,
        _ => return crate::run_script(js, source, &name),
    };
    if let Some(inspector) = &*st.host.inspector.borrow() {
        inspector.script(&name, source);
    }
    let key = format!("{:016x}.{}", hash(hash(0, name.as_bytes()), source.as_bytes()), st.host.engine);
    let code = read(&cache.dir.join(&key));
    cache.used.borrow_mut().push(key.clone());
    let file = CString::new(&*name).unwrap_or_default();
    let (mut script, mut result) = (null_mut(), null_mut());
    let (data, length) = code.as_ref().map_or((std::ptr::null(), 0), |code| (code.as_ptr(), code.len()));
    let status = unsafe { (cache.engine.run)(js.0, js.string(source), file.as_ptr(), data, length, &mut script, &mut result) };
    if !script.is_null() {
        cache.add(st, key, script);
    }
    js::ok(status)?;
    Ok(result)
}
