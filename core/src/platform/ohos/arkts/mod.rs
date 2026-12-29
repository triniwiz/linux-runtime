//! The ArkTS VM on this thread, reached through the system's Node-API. What the bridges of the
//! runtimes share: everything that doesn't depend on their JS engine.

pub mod api;
pub mod worker;

use api::*;
use std::cell::Cell;
use std::ffi::{c_int, c_void, CStr, CString};
use std::ptr::null_mut;
use std::sync::{Arc, Mutex, OnceLock};

/// Calls a Node-API function returning its out parameter.
#[macro_export]
macro_rules! ark_get {
    ($ark:expr, $f:ident ($($arg:expr),*)) => {{
        let mut out = std::mem::zeroed();
        let status = ($ark.api.$f)($ark.env $(, $arg)*, &mut out);
        (status == 0).then_some(out)
    }};
}
pub use crate::ark_get as get;

/// Symbols both engines have, by their names on `Symbol`.
pub const SYMBOLS: [&CStr; 3] = [c"iterator", c"asyncIterator", c"toPrimitive"];

pub struct App {
    module: CString,
    pub kits: serde_json::Value,
}

static APP: OnceLock<App> = OnceLock::new();

pub fn app() -> Option<&'static App> {
    APP.get()
}

pub fn set_app(module: &str, kits: serde_json::Value) -> Result<&'static App, String> {
    let module = CString::new(module).map_err(|_| "bad module name")?;
    Ok(APP.get_or_init(|| App { module, kits }))
}

pub struct Ark {
    pub api: &'static Api,
    pub env: Env,
    pub app: &'static App,
    /// ArkTS WeakMap from objects to their ids: negative for functions we made
    ids: Ref,
    ids_get: Ref,
    ids_set: Ref,
    next_id: Cell<u64>,
    finalized: Finalized,
}

/// Functions we made which ArkTS collected, released outside its GC.
type Finalized = Arc<Mutex<Vec<u64>>>;

/// What ArkTS called a function with.
pub struct Received {
    pub this: Value,
    pub args: Vec<Value>,
    pub data: *mut c_void,
}

/// An ArkTS handle scope.
pub struct Scope<'a> {
    ark: &'a Ark,
    scope: *mut c_void,
}

impl Drop for Scope<'_> {
    fn drop(&mut self) {
        unsafe { (self.ark.api.close_scope)(self.ark.env, self.scope) };
    }
}

unsafe extern "C" fn finalized(_: Env, id: *mut c_void, ids: *mut c_void) {
    let ids: Finalized = Arc::from_raw(ids as *const _);
    ids.lock().unwrap().push(id as u64);
}

impl Ark {
    /// # Safety
    /// `env` is the ArkTS environment of this thread, inside a handle scope.
    pub unsafe fn new(env: Env, app: &'static App) -> Result<Self, String> {
        let mut ark = Ark {
            api: api()?,
            env,
            app,
            ids: null_mut(),
            ids_get: null_mut(),
            ids_set: null_mut(),
            next_id: Cell::new(1),
            finalized: Default::default(),
        };
        let weak_map = get!(ark, get_global()).and_then(|g| ark.named(g, c"WeakMap"));
        let ids = weak_map.and_then(|m| get!(ark, new_instance(m, 0, null_mut())));
        let ids = ids.ok_or("the ArkTS environment has no WeakMap")?;
        let member = |name| ark.named(ids, name).and_then(|f| get!(ark, create_reference(f, 1))).unwrap_or(null_mut());
        let (get, set) = (member(c"get"), member(c"set"));
        ark.ids = get!(ark, create_reference(ids, 1)).unwrap_or(null_mut());
        (ark.ids_get, ark.ids_set) = (get, set);
        Ok(ark)
    }

    pub fn take_finalized(&self) -> Vec<u64> {
        std::mem::take(&mut *self.finalized.lock().unwrap())
    }

    pub fn scope(&self) -> Scope<'_> {
        let mut scope = null_mut();
        unsafe { (self.api.open_scope)(self.env, &mut scope) };
        Scope { ark: self, scope }
    }

    /// An id for an object known to both engines.
    pub fn next(&self) -> u64 {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        id
    }

    pub fn undefined(&self) -> Value {
        unsafe { get!(self, get_undefined()) }.unwrap_or(null_mut())
    }

    pub fn deref(&self, reference: Ref) -> Value {
        unsafe { get!(self, get_reference_value(reference)) }.unwrap_or(null_mut())
    }

    pub fn delete(&self, reference: Ref) {
        unsafe { (self.api.delete_reference)(self.env, reference) };
    }

    pub fn named(&self, object: Value, name: &CStr) -> Option<Value> {
        unsafe { get!(self, get_named_property(object, name.as_ptr())) }
    }

    /// `object[name]` of an ArkTS global.
    pub fn builtin(&self, object: &CStr, name: &CStr) -> Option<Value> {
        let global = unsafe { get!(self, get_global()) }?;
        self.named(self.named(global, object)?, name)
    }

    pub fn kind(&self, value: Value) -> i32 {
        unsafe { get!(self, type_of(value)) }.unwrap_or(kind::UNDEFINED)
    }

    pub fn call_function(&self, function: Value, this: Value, args: &[Value]) -> Option<Value> {
        unsafe { get!(self, call_function(this, function, args.len(), args.as_ptr())) }
    }

    pub fn take_exception(&self) -> Option<Value> {
        unsafe {
            match get!(self, is_exception_pending()) {
                Some(true) => get!(self, take_exception()),
                _ => None,
            }
        }
    }

    /// Exports of a module: `@ohos.*` from the system, `ets/*` files of the app, else a package.
    /// None if there's no such module, or with an exception.
    pub fn load(&self, name: &str) -> Option<Value> {
        let system = name.starts_with('@') && !name.contains('/');
        let info = if system { std::ptr::null() } else { self.app.module.as_ptr() };
        let path = if name.starts_with("ets/") {
            let module = self.app.module.to_str().ok()?.rsplit('/').next()?;
            CString::new(format!("{module}/src/main/{name}")).ok()?
        } else {
            CString::new(name).ok()?
        };
        let exports = unsafe { get!(self, load_module(path.as_ptr(), info)) };
        exports.filter(|v| !v.is_null() && self.kind(*v) != kind::UNDEFINED)
    }

    /// The id of an ArkTS object, negative for a function we made.
    pub fn id_of(&self, value: Value) -> Option<f64> {
        let id = self.call_function(self.deref(self.ids_get), self.deref(self.ids), &[value])?;
        unsafe { get!(self, get_double(id)) }
    }

    pub fn set_id(&self, value: Value, id: f64) {
        if let Some(id) = unsafe { get!(self, create_double(id)) } {
            self.call_function(self.deref(self.ids_set), self.deref(self.ids), &[value, id]);
        }
    }

    /// An ArkTS function calling `callback` with `id` as its data, and a weak reference to it.
    pub fn function(&self, id: u64, callback: Callback) -> Option<(Value, Ref)> {
        let data = id as usize as *mut c_void;
        unsafe {
            let function = get!(self, create_function(c"nativescript".as_ptr(), usize::MAX, callback, data))?;
            let ids = Arc::into_raw(self.finalized.clone()) as *mut c_void;
            (self.api.add_finalizer)(self.env, function, data, finalized, ids, null_mut());
            let reference = get!(self, create_reference(function, 0)).unwrap_or(null_mut());
            Some((function, reference))
        }
    }

    /// An ArkTS class whose constructor calls `callback` with `id` as its data.
    pub fn class(&self, name: &str, id: u64, callback: Callback) -> Option<Value> {
        let name = CString::new(name).unwrap_or_default();
        let data = id as usize as *mut c_void;
        unsafe { get!(self, define_class(name.as_ptr(), usize::MAX, callback, data, 0, std::ptr::null())) }
    }

    /// # Safety
    /// `info` is that of the running callback.
    pub unsafe fn received(&self, info: Info) -> Received {
        let (mut argc, mut data, mut this) = (0, null_mut(), null_mut());
        (self.api.get_cb_info)(self.env, info, &mut argc, null_mut(), null_mut(), &mut data);
        let mut args = vec![null_mut(); argc];
        (self.api.get_cb_info)(self.env, info, &mut argc, args.as_mut_ptr(), &mut this, null_mut());
        Received { this, args, data }
    }

    /// Whether ArkTS used `new`. HarmonyOS throws from napi_get_new_target if it didn't.
    ///
    /// # Safety
    /// `info` is that of the running callback.
    pub unsafe fn constructs(&self, info: Info) -> bool {
        let target: Option<Value> = get!(self, get_new_target(info));
        if self.take_exception().is_some() {
            return false;
        }
        target.is_some_and(|t| !t.is_null() && self.kind(t) == kind::FUNCTION)
    }

    /// `Reflect.construct(base, args, target)`
    pub fn construct(&self, base: Value, args: &[Value], target: Value) -> Option<Value> {
        let construct = self.builtin(c"Reflect", c"construct")?;
        let list = unsafe { get!(self, create_array(args.len())) }?;
        for (i, value) in args.iter().enumerate() {
            unsafe { (self.api.set_element)(self.env, list, i as u32, *value) };
        }
        self.call_function(construct, self.undefined(), &[base, list, target])
    }

    /// `Object.keys(object)`: napi_get_property_names lists private fields too on HarmonyOS.
    pub fn keys(&self, object: Value) -> Option<Value> {
        self.call_function(self.builtin(c"Object", c"keys")?, self.undefined(), &[object])
    }

    /// Defines a configurable property of `target` by `value`, or by `get` and `set`.
    pub fn define(&self, target: Value, key: Value, members: [Option<Value>; 3]) -> Option<Value> {
        let descriptor = unsafe { get!(self, create_object()) }?;
        let yes = unsafe { get!(self, get_boolean(true)) }?;
        let set = |name: &str, value| unsafe {
            (self.api.set_property)(self.env, descriptor, self.text(name)?, value);
            Some(())
        };
        set("configurable", yes)?;
        for (name, member) in ["value", "get", "set"].into_iter().zip(members) {
            let Some(member) = member else { continue };
            set(name, member)?;
            if name == "value" {
                set("writable", yes)?;
            }
        }
        self.call_function(self.builtin(c"Object", c"defineProperty")?, self.undefined(), &[target, key, descriptor])
    }

    pub fn symbol(&self, index: usize) -> Option<Value> {
        self.builtin(c"Symbol", SYMBOLS.get(index)?)
    }

    pub fn text(&self, text: &str) -> Option<Value> {
        self.utf16(text.encode_utf16().collect())
    }

    /// HarmonyOS reads the first unit even when the length is 0.
    pub fn utf16(&self, mut units: Vec<u16>) -> Option<Value> {
        let length = units.len();
        units.push(0);
        unsafe { get!(self, create_string(units.as_ptr(), length)) }
    }

    pub fn read_utf16(&self, value: Value) -> Vec<u16> {
        let mut length = 0;
        unsafe { (self.api.get_string)(self.env, value, null_mut(), 0, &mut length) };
        // room for the terminator
        let mut units = vec![0u16; length + 1];
        unsafe { (self.api.get_string)(self.env, value, units.as_mut_ptr(), units.len(), &mut length) };
        units.truncate(length);
        units
    }

    /// Sign and words of a bigint.
    pub fn read_bigint(&self, value: Value) -> (bool, Vec<u64>) {
        let (mut sign, mut count) = (0, 0);
        unsafe {
            (self.api.get_bigint)(self.env, value, null_mut(), &mut count, null_mut());
            let mut words = vec![0u64; count];
            (self.api.get_bigint)(self.env, value, &mut sign, &mut count, words.as_mut_ptr());
            (sign != 0, words)
        }
    }

    /// An ArrayBuffer with a copy of `length` bytes.
    ///
    /// # Safety
    /// `data` has `length` readable bytes, or is null.
    pub unsafe fn buffer(&self, data: *const c_void, length: usize) -> Option<Value> {
        let mut target = null_mut();
        let buffer = get!(self, create_arraybuffer(length, &mut target))?;
        if length > 0 && !data.is_null() && !target.is_null() {
            std::ptr::copy_nonoverlapping(data as *const u8, target as *mut u8, length);
        }
        Some(buffer)
    }

    /// The bytes of an ArrayBuffer, typed array or DataView, valid until ArkTS runs again.
    pub fn bytes(&self, value: Value) -> Option<Bytes> {
        let (mut data, mut length) = (null_mut(), 0);
        let (mut buffer, mut offset, mut kind) = (null_mut(), 0, 0);
        unsafe {
            if get!(self, is_arraybuffer(value)) == Some(true) {
                (self.api.get_arraybuffer_info)(self.env, value, &mut data, &mut length);
                return Some(Bytes { data, length, view: View::Buffer });
            }
            if get!(self, is_typedarray(value)) == Some(true) {
                (self.api.get_typedarray_info)(self.env, value, &mut kind, &mut length, &mut data, &mut buffer, &mut offset);
                // `length` is in bytes on HarmonyOS and in elements elsewhere
                let bytes = self.named(value, c"byteLength").and_then(|v| get!(self, get_double(v)));
                return Some(Bytes { data, length: bytes.unwrap_or(0.0) as usize, view: View::Typed(kind) });
            }
            if get!(self, is_dataview(value)) == Some(true) {
                (self.api.get_dataview_info)(self.env, value, &mut length, &mut data, &mut buffer, &mut offset);
                return Some(Bytes { data, length, view: View::Data });
            }
        }
        None
    }

    /// `(name in the other engine, value)` of an error's properties besides its message.
    pub fn error_properties(&self, error: Value) -> Vec<(&'static str, Value)> {
        [(c"code", "code"), (c"name", "name"), (c"stack", "arktsStack"), (c"data", "data")]
            .into_iter()
            .filter_map(|(from, to)| Some((to, self.named(error, from).filter(|v| self.kind(*v) != kind::UNDEFINED)?)))
            .collect()
    }

    pub fn error(&self, message: Value, code: Value, stack: Value) -> Option<Value> {
        let result = unsafe { get!(self, create_error(null_mut(), message)) }?;
        for (name, value) in [("code", code), ("stack", stack)] {
            if self.kind(value) != kind::UNDEFINED {
                unsafe { (self.api.set_property)(self.env, result, self.text(name)?, value) };
            }
        }
        Some(result)
    }

    pub fn throw(&self, error: Value) {
        unsafe { (self.api.throw)(self.env, error) };
    }
}

pub struct Bytes {
    pub data: *mut c_void,
    pub length: usize,
    pub view: View,
}

pub enum View {
    Buffer,
    Data,
    /// napi_typedarray_type
    Typed(c_int),
}

/// Bytes per element of a napi_typedarray_type.
pub fn element_size(kind: c_int) -> usize {
    match kind {
        0..=2 => 1,
        3 | 4 => 2,
        5..=7 => 4,
        _ => 8,
    }
}
