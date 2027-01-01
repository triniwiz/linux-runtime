//! CommonJS, JSON and `.node` addons on the shared Node style resolver.

use crate::js::*;
use crate::state::{state, State};
use crate::sys::*;
use nativescript_core::resolve::{dir_of, format_of, is_builtin, is_system_module, read_source, resolve, Format, Kind};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_void, CString};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

/// `Err(None)`: a JS exception is pending.
pub type Load<T> = Result<T, Option<String>>;

/// `import()` in CommonJS, renamed by `esm::rewrite_dynamic_imports`; same length as `import`
/// so columns (stack traces, source maps) don't move.
pub const CJS_IMPORT: &str = "__ns$i";

pub type AddonInit = unsafe extern "C" fn(napi_env, napi_value) -> napi_value;

thread_local! {
    /// `ns:` / `node:` builtin modules, registered by the builtins prelude
    static BUILTINS: RefCell<HashMap<String, napi_ref>> = RefCell::new(HashMap::new());
    /// builtins made on first use (`ns:inspector`)
    static BUILTIN_LOADERS: RefCell<HashMap<String, napi_ref>> = RefCell::new(HashMap::new());
    /// set by napi_module_register while an addon is dlopen()ed
    pub static PENDING_MODULE: std::cell::Cell<Option<AddonInit>> = const { std::cell::Cell::new(None) };
}

pub fn set_builtin(js: Js, name: String, exports: napi_value) {
    let r = js.reference(exports, 1);
    if let Some(old) = BUILTINS.with(|b| b.borrow_mut().insert(name, r)) {
        js.delete_ref(old);
    }
}

pub fn set_builtin_loader(js: Js, name: String, loader: napi_value) {
    let r = js.reference(loader, 1);
    if let Some(old) = BUILTIN_LOADERS.with(|b| b.borrow_mut().insert(name, r)) {
        js.delete_ref(old);
    }
}

/// Name of the loader for the platform's modules.
const SYSTEM_LOADER: &str = "@";

/// A registered builtin, or the `ns:native/...` namespace builtins.js resolves; None with an
/// exception pending when that throws.
pub fn builtin(js: Js, name: &str) -> Option<napi_value> {
    if let Some(v) = BUILTINS.with(|b| b.borrow().get(name).map(|r| js.deref(*r))) {
        return Some(v);
    }
    if let Some(loader) = BUILTIN_LOADERS.with(|b| b.borrow_mut().remove(name)) {
        let Ok(exports) = js.call(js.deref(loader), js.undefined(), &[]) else {
            BUILTIN_LOADERS.with(|b| b.borrow_mut().insert(name.to_owned(), loader));
            return None;
        };
        js.delete_ref(loader);
        set_builtin(js, name.to_owned(), exports);
        return Some(exports);
    }
    if is_system_module(name) {
        let loader = BUILTIN_LOADERS.with(|b| b.borrow().get(SYSTEM_LOADER).copied())?;
        let exports = js.call(js.deref(loader), js.undefined(), &[js.string(name)]).ok()?;
        set_builtin(js, name.to_owned(), exports);
        return Some(exports);
    }
    if !name.starts_with("ns:native/") {
        return None;
    }
    let resolver = js.get(js.global(), "__nsNativeNamespace").ok()?;
    js.call(resolver, js.undefined(), &[js.string(name)]).ok()
}

fn exports_of(js: Js, module: napi_value) -> Load<napi_value> {
    js.get(module, "exports").map_err(|_| None)
}

/// `module.exports` of the CommonJS module at `path`, loading it once.
pub fn require_cjs(st: &State, path: &Path) -> Load<napi_value> {
    let js = st.js();
    if let Some(r) = st.modules.borrow().get(path) {
        return exports_of(js, js.deref(*r));
    }
    let module = js.object();
    let exports = js.object();
    let filename = js.string(&path.to_string_lossy());
    let dirname = js.string(&dir_of(path).to_string_lossy());
    js.set(module, "exports", exports);
    js.set(module, "id", filename);
    js.set(module, "filename", filename);
    js.set(module, "path", dirname);
    // cached before running so cycles see the partial exports
    st.modules
        .borrow_mut()
        .insert(path.to_path_buf(), js.reference(module, 1));

    let outcome = (|| -> Load<()> {
        let source = read_source(path)?;
        #[cfg(feature = "module_runner")]
        let (source, import) = match crate::esm::rewrite_dynamic_imports(&source) {
            Some(s) => (s, crate::esm::importer(st, path)?),
            None => (source, js.undefined()),
        };
        #[cfg(not(feature = "module_runner"))]
        let import = js.undefined();
        let wrapped = format!(
            "(function (exports, require, module, __filename, __dirname, {CJS_IMPORT}) {{{source}\n}})"
        );
        #[cfg(feature = "engine")]
        let function = crate::code_cache::run_script(st, &wrapped, path).map_err(|_| None)?;
        #[cfg(not(feature = "engine"))]
        let function = crate::run_script(js, &wrapped, &path.to_string_lossy()).map_err(|_| None)?;
        let require = require_function(js, &dir_of(path));
        js.call(
            function,
            exports,
            &[exports, require, module, filename, dirname, import],
        )
        .map_err(|_| None)?;
        Ok(())
    })();
    if outcome.is_err() {
        if let Some(r) = st.modules.borrow_mut().remove(path) {
            js.delete_ref(r);
        }
    }
    outcome?;
    js.set(module, "loaded", js.boolean(true));
    exports_of(js, module)
}

fn parse_json(js: Js, text: &str) -> Load<napi_value> {
    let json = js.get(js.global(), "JSON").map_err(|_| None)?;
    let parse = js.get(json, "parse").map_err(|_| None)?;
    js.call(parse, json, &[js.string(text)]).map_err(|_| None)
}

/// Loads a `.node` addon into this env and returns its exports.
pub fn load_addon(st: &State, path: &Path) -> Load<napi_value> {
    let js = st.js();
    if let Some(r) = st.modules.borrow().get(path) {
        return Ok(js.deref(*r));
    }
    // addons in the app bundle are loaded from app.nsbundle.unpacked/
    let disk = nativescript_core::platform::addon_file(nativescript_core::nsbundle::native_path(path)?);
    let cpath =
        CString::new(disk.to_string_lossy().as_bytes()).map_err(|_| "invalid path".to_string())?;
    PENDING_MODULE.with(|m| m.take());
    let handle = unsafe { libc::dlopen(cpath.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    if handle.is_null() {
        return Err(Some(format!(
            "{}: {}",
            path.display(),
            nativescript_core::dlerror()
        )));
    }
    let init = unsafe { libc::dlsym(handle, c"napi_register_module_v1".as_ptr()) };
    let init: AddonInit = if init.is_null() {
        PENDING_MODULE
            .with(|m| m.take())
            .ok_or_else(|| format!("{}: not a Node-API module", path.display()))?
    } else {
        unsafe { std::mem::transmute::<*mut c_void, AddonInit>(init) }
    };
    unsafe { nativescript_core::platform::bind_addon(init as *const c_void) };
    *st.module_file.borrow_mut() =
        CString::new(nativescript_core::resolve::path_to_file_url(path)).unwrap_or_default();
    let exports = js.object();
    let result = unsafe { init(js.0, exports) };
    if js.is_exception_pending() {
        return Err(None);
    }
    let exports = if result.is_null() { exports } else { result };
    st.modules
        .borrow_mut()
        .insert(path.to_path_buf(), js.reference(exports, 1));
    Ok(exports)
}

#[cfg_attr(not(feature = "module_runner"), allow(unused_variables))]
fn require_any(st: &State, path: &Path, pump: Option<Pump>) -> Load<napi_value> {
    if is_builtin(path) {
        let name = path.to_string_lossy();
        let js = st.js();
        return builtin(js, &name)
            .ok_or_else(|| (!js.is_exception_pending()).then(|| format!("No such built-in module: {name}")));
    }
    match format_of(path) {
        Format::CommonJs => require_cjs(st, path),
        Format::Json => {
            let text = nativescript_core::resolve::read_text(path)?;
            parse_json(st.js(), &text)
        }
        Format::Addon => load_addon(st, path),
        #[cfg(feature = "module_runner")]
        Format::Esm => crate::esm::require(st, path, pump),
        #[cfg(not(feature = "module_runner"))]
        Format::Esm => Err(Some(format!(
            "{}: ES modules aren't supported on this engine yet",
            path.display()
        ))),
    }
}

/// `createPumpingRequire` options, validated in JS.
#[derive(Clone, Copy)]
pub struct Pump {
    pub deadline_seconds: f64,
    pub return_pending: bool,
}

struct RequireData {
    base: PathBuf,
    pump: Option<Pump>,
}

unsafe fn base_and_spec(env: napi_env, info: napi_callback_info) -> (PathBuf, Option<Pump>, napi_value) {
    let (a, _, _, data) = cb_args::<1>(env, info);
    let data = &*(data as *const RequireData);
    (data.base.clone(), data.pump, a[0])
}

unsafe extern "C" fn require_callback(env: napi_env, info: napi_callback_info) -> napi_value {
    let st = state(env);
    let (base, pump, spec) = base_and_spec(env, info);
    if st.js().type_of(spec) != 4 {
        st.js().throw_type("require() expects a string specifier");
        return null_mut();
    }
    let spec = st.js().to_string(spec);
    match resolve(&spec, &base, Kind::Require)
        .map_err(Some)
        .and_then(|p| require_any(st, &p, pump))
    {
        Ok(v) => v,
        Err(Some(e)) => {
            st.js().throw(&e);
            null_mut()
        }
        Err(None) => null_mut(),
    }
}

unsafe extern "C" fn require_resolve(env: napi_env, info: napi_callback_info) -> napi_value {
    let js = Js(env);
    let (base, _, spec) = base_and_spec(env, info);
    let spec = js.to_string(spec);
    match resolve(&spec, &base, Kind::Require) {
        Ok(p) => js.string(&p.to_string_lossy()),
        Err(e) => {
            js.throw(&e);
            null_mut()
        }
    }
}

unsafe extern "C" fn drop_base(_: napi_env, data: *mut c_void, _: *mut c_void) {
    drop(Box::from_raw(data as *mut RequireData));
}

/// `require` resolving relative to `dir`.
pub fn require_function(js: Js, dir: &Path) -> napi_value {
    require_function_with(js, dir, None)
}

/// `require` relative to `dir`; with `pump`, an ES module awaiting at top level runs the loop.
pub fn require_function_with(js: Js, dir: &Path, pump: Option<Pump>) -> napi_value {
    let base = Box::into_raw(Box::new(RequireData { base: dir.to_path_buf(), pump })) as *mut c_void;
    let require = js.function("require", Some(require_callback), base);
    js.set(
        require,
        "resolve",
        js.function("resolve", Some(require_resolve), base),
    );
    unsafe { napi_add_finalizer(js.0, require, base, Some(drop_base), null_mut(), null_mut()) };
    require
}

/// Runs the entry file as a CommonJS module.
pub fn run_entry(st: &State, path: &Path) -> Load<()> {
    match format_of(path) {
        #[cfg(feature = "module_runner")]
        Format::Esm => crate::esm::run_entry(st, path),
        #[cfg(not(feature = "module_runner"))]
        Format::Esm => require_any(st, path, None).map(|_| ()),
        Format::CommonJs => require_any(st, path, None).map(|_| ()),
        _ => Err(Some(format!("{} isn't a script", path.display()))),
    }
}
