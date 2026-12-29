//! ArkTS from JavaScript, as in the V8 runtime. The JS half is core/js/ohos/arkts-proxy.js.

use crate::event_loop;
use crate::js::*;
use crate::state::{current, state, State};
use crate::sys::*;
use nativescript_core::platform::arkts::api::{kind, Deferred, Env, Info, Ref, Value};
use nativescript_core::platform::arkts::{element_size, get, set_app, worker, App, Ark, Bytes, View};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{c_int, c_void};
use std::ptr::null_mut;
use std::rc::Rc;

/// A JS exception is pending, or a message to throw.
enum Failure {
    Pending,
    Message(String),
}

impl From<Thrown> for Failure {
    fn from(_: Thrown) -> Self {
        Failure::Pending
    }
}

type Outcome<T> = Result<T, Failure>;

fn failed(what: &str) -> Failure {
    Failure::Message(format!("{what} failed"))
}

/// Functions of arkts-proxy.js.
#[derive(Clone, Copy)]
enum Hook {
    Lower,
    Existing,
    Wrap,
    Run,
    Entries,
    Follow,
    Pending,
    Forget,
}

const HOOKS: [&str; 8] = ["lower", "existing", "wrap", "run", "entries", "follow", "pending", "forget"];

/// ids JS collected, released outside its GC
type Collected = Rc<RefCell<Vec<u64>>>;

struct Exported {
    /// weak, to hand out the same ArkTS function again
    reference: Ref,
    is_class: bool,
}

#[derive(Default)]
pub struct Data {
    bridge: RefCell<Option<Rc<Bridge>>>,
    hooks: RefCell<Vec<napi_ref>>,
}

pub struct Bridge {
    ark: Ark,
    hooks: Vec<napi_ref>,
    /// ArkTS objects JS has, by id
    imported: RefCell<HashMap<u64, Ref>>,
    exported: RefCell<HashMap<u64, Exported>>,
    /// ArkTS promises that JS ones settle
    deferreds: RefCell<HashMap<u64, Deferred>>,
    collected: Collected,
    /// ids of the classes whose ArkTS constructor is running
    constructing: RefCell<Vec<u64>>,
    /// `this` of the function ArkTS is calling
    this: Cell<Value>,
    /// calls of ArkTS JS is waiting for
    depth: Cell<u32>,
}

impl std::ops::Deref for Bridge {
    type Target = Ark;
    fn deref(&self) -> &Ark {
        &self.ark
    }
}

type Seen = Vec<(napi_value, Value)>;

impl Bridge {
    fn hook(&self, js: Js, hook: Hook, args: &[napi_value]) -> Outcome<napi_value> {
        Ok(js.call(js.deref(self.hooks[hook as usize]), js.undefined(), args)?)
    }

    fn made(&self, value: Option<Value>) -> Outcome<Value> {
        value.ok_or_else(|| failed("creating an ArkTS value"))
    }

    /// Throws the pending ArkTS exception in JS.
    fn rethrow(&self, js: Js, what: &str) -> Failure {
        let Some(exception) = self.take_exception() else { return failed(what) };
        match self.to_js(js, exception) {
            Ok(e) => {
                unsafe { napi_throw(js.0, e) };
                Failure::Pending
            }
            Err(e) => e,
        }
    }

    /// Result of an ArkTS call.
    fn returned(&self, js: Js, result: Option<Value>, what: &str) -> Outcome<napi_value> {
        match result {
            Some(v) => self.to_js(js, v),
            None => Err(self.rethrow(js, what)),
        }
    }

    fn object(&self, id: f64) -> Outcome<Value> {
        let reference = self.imported.borrow().get(&(id as u64)).copied();
        reference.map(|r| self.ark.deref(r)).ok_or_else(|| Failure::Message("not an ArkTS object".into()))
    }

    /// The ArkTS function for `id` of arkts-proxy.js's `exported`.
    fn function_value(&self, id: u64) -> Outcome<Value> {
        let old = self.exported.borrow().get(&id).map(|e| e.reference);
        if let Some(value) = old.map(|r| self.ark.deref(r)).filter(|v| !v.is_null()) {
            return Ok(value);
        }
        let (value, reference) = self.function(id, invoked).ok_or_else(|| failed("creating an ArkTS function"))?;
        self.set_id(value, -(id as f64));
        self.exported.borrow_mut().insert(id, Exported { reference, is_class: false });
        if let Some(old) = old {
            self.delete(old);
        }
        Ok(value)
    }

    fn import(&self, id: u64, value: Value) -> Outcome<()> {
        let reference = unsafe { get!(self, create_reference(value, 1)) }.ok_or_else(|| failed("referencing an ArkTS object"))?;
        self.imported.borrow_mut().insert(id, reference);
        // externals can't be keys: they get a new wrapper each time
        if self.kind(value) != kind::EXTERNAL {
            self.set_id(value, id as f64);
        }
        Ok(())
    }

    /// The JS object of an ArkTS object or function: the same one while it's alive.
    fn wrap(&self, js: Js, value: Value, callable: bool) -> Outcome<napi_value> {
        if let Some(id) = self.id_of(value) {
            let existing = self.hook(js, Hook::Existing, &[js.number(id)])?;
            if js.type_of(existing) != UNDEFINED {
                return Ok(existing);
            }
        }
        let class = if callable { None } else { self.under_construction(value) };
        let name = self.named(value, c"name").filter(|n| callable && self.kind(*n) == kind::STRING);
        let name = name.map_or_else(|| js.string(""), |n| self.read_string(js, n));
        let id = self.next();
        let object = self.hook(js, Hook::Wrap, &[js.number(id as f64), js.boolean(callable), name, js.number(class.unwrap_or(0) as f64)])?;
        self.import(id, value)?;
        Ok(object)
    }

    /// The class of `value` while its ArkTS constructor runs.
    fn under_construction(&self, value: Value) -> Option<u64> {
        let classes = self.constructing.borrow().clone();
        classes.into_iter().rev().find(|c| {
            self.object(*c as f64).is_ok_and(|class| unsafe { get!(self, instance_of(value, class)) } == Some(true))
        })
    }

    fn string(&self, js: Js, text: napi_value) -> Outcome<Value> {
        let mut length = 0;
        ok(unsafe { napi_get_value_string_utf16(js.0, text, null_mut(), 0, &mut length) })?;
        let mut units = vec![0u16; length + 1];
        ok(unsafe { napi_get_value_string_utf16(js.0, text, units.as_mut_ptr(), units.len(), &mut length) })?;
        units.truncate(length);
        self.made(self.utf16(units))
    }

    fn read_string(&self, js: Js, value: Value) -> napi_value {
        let units = self.read_utf16(value);
        let mut out = null_mut();
        unsafe { napi_create_string_utf16(js.0, units.as_ptr(), units.len(), &mut out) };
        out
    }

    /// A property key: a string, or an index of `SYMBOLS`.
    fn key(&self, js: Js, key: napi_value) -> Outcome<Value> {
        match js.f64_of(key) {
            Ok(index) => self.made(self.symbol(index as usize)),
            Err(_) => self.string(js, key),
        }
    }

    fn items(&self, js: Js, array: napi_value) -> Outcome<Vec<napi_value>> {
        let mut length = 0;
        ok(unsafe { napi_get_array_length(js.0, array, &mut length) })?;
        let item = |i| {
            let mut v = null_mut();
            ok(unsafe { napi_get_element(js.0, array, i, &mut v) })?;
            Ok(v)
        };
        (0..length).map(item).collect()
    }

    fn list_to_ark(&self, js: Js, array: napi_value) -> Outcome<Vec<Value>> {
        self.items(js, array)?.into_iter().map(|v| self.to_ark(js, v)).collect()
    }

    fn to_ark(&self, js: Js, value: napi_value) -> Outcome<Value> {
        self.write(js, value, &mut Vec::new())
    }

    fn write(&self, js: Js, value: napi_value, seen: &mut Seen) -> Outcome<Value> {
        let is = |f: unsafe extern "C" fn(napi_env, napi_value, *mut bool) -> napi_status| {
            let mut is = false;
            unsafe { f(js.0, value, &mut is) == 0 && is }
        };
        match js.type_of(value) {
            UNDEFINED => return Ok(self.undefined()),
            NULL => return self.made(unsafe { get!(self, get_null()) }),
            BOOLEAN => return self.made(unsafe { get!(self, get_boolean(js.bool_of(value))) }),
            NUMBER => return self.made(unsafe { get!(self, create_double(js.f64_of(value)?)) }),
            STRING => return self.string(js, value),
            BIGINT => {
                let (mut sign, mut count) = (0, 0);
                ok(unsafe { napi_get_value_bigint_words(js.0, value, null_mut(), &mut count, null_mut()) })?;
                let mut words = vec![0u64; count];
                ok(unsafe { napi_get_value_bigint_words(js.0, value, &mut sign, &mut count, words.as_mut_ptr()) })?;
                return self.made(unsafe { get!(self, create_bigint(sign, count, words.as_ptr())) });
            }
            SYMBOL => return Err(Failure::Message("symbols can't be passed to ArkTS".into())),
            _ => {}
        }
        let id = js.f64_of(self.hook(js, Hook::Lower, &[value])?)?;
        if id > 0.0 {
            return self.object(id);
        }
        if id < 0.0 {
            return self.function_value(-id as u64);
        }
        if let Some((_, value)) = seen.iter().find(|(o, _)| js.strict_equals(*o, value)) {
            return Ok(*value);
        }
        if is(napi_is_promise) {
            let mut deferred = null_mut();
            let promise = self.made(unsafe { get!(self, create_promise(&mut deferred)) })?;
            let id = self.next();
            self.deferreds.borrow_mut().insert(id, deferred);
            self.hook(js, Hook::Follow, &[value, js.number(id as f64)])?;
            return Ok(promise);
        }
        if is(napi_is_date) {
            let mut time = 0.0;
            ok(unsafe { napi_get_date_value(js.0, value, &mut time) })?;
            return self.made(unsafe { get!(self, create_date(time)) });
        }
        if let Some((data, length)) = js.buffer_of(value) {
            let buffer = self.made(unsafe { self.buffer(data as *const c_void, length) })?;
            if is(napi_is_typedarray) {
                let (mut kind, mut offset): (c_int, usize) = (0, 0);
                let (mut count, mut data, mut array) = (0, null_mut(), null_mut());
                ok(unsafe { napi_get_typedarray_info(js.0, value, &mut kind, &mut count, &mut data, &mut array, &mut offset) })?;
                return self.made(unsafe { get!(self, create_typedarray(kind, length / element_size(kind), buffer, 0)) });
            }
            if is(napi_is_dataview) {
                return self.made(unsafe { get!(self, create_dataview(length, buffer, 0)) });
            }
            return Ok(buffer);
        }
        if is(napi_is_error) {
            let property = |name| self.to_ark(js, js.get(value, name)?);
            let (message, code, stack) = (property("message")?, property("code")?, property("stack")?);
            return self.made(self.error(message, code, stack));
        }
        if is(napi_is_array) {
            let items = self.items(js, value)?;
            let result = self.made(unsafe { get!(self, create_array(items.len())) })?;
            seen.push((value, result));
            for (i, item) in items.into_iter().enumerate() {
                let item = self.write(js, item, seen)?;
                unsafe { (self.api.set_element)(self.env, result, i as u32, item) };
            }
            return Ok(result);
        }
        let result = self.made(unsafe { get!(self, create_object()) })?;
        seen.push((value, result));
        let entries = self.items(js, self.hook(js, Hook::Entries, &[value])?)?;
        let [keys, values, functions] = [0, 1, 2].map(|i| self.items(js, entries[i]));
        for ((key, value), function) in keys?.into_iter().zip(values?).zip(functions?) {
            let value = match js.f64_of(function)? as u64 {
                0 => self.write(js, value, seen)?,
                id => self.function_value(id)?,
            };
            unsafe { (self.api.set_property)(self.env, result, self.string(js, key)?, value) };
        }
        Ok(result)
    }

    fn to_js(&self, js: Js, value: Value) -> Outcome<napi_value> {
        let reading = || failed("reading an ArkTS value");
        unsafe {
            Ok(match self.kind(value) {
                kind::UNDEFINED => js.undefined(),
                kind::NULL => js.null(),
                kind::BOOLEAN => js.boolean(get!(self, get_bool(value)).ok_or_else(reading)?),
                kind::NUMBER => js.number(get!(self, get_double(value)).ok_or_else(reading)?),
                kind::STRING => self.read_string(js, value),
                kind::BIGINT => {
                    let (negative, words) = self.read_bigint(value);
                    let mut out = null_mut();
                    ok(napi_create_bigint_words(js.0, negative as c_int, words.len(), words.as_ptr(), &mut out))?;
                    out
                }
                kind::SYMBOL => return Err(Failure::Message("ArkTS symbols can't be read".into())),
                kind::FUNCTION => self.wrap(js, value, true)?,
                kind::EXTERNAL => self.wrap(js, value, false)?,
                _ => return self.read_object(js, value),
            })
        }
    }

    unsafe fn read_object(&self, js: Js, value: Value) -> Outcome<napi_value> {
        let mut out = null_mut();
        if get!(self, is_array(value)) == Some(true) {
            let mut items = Vec::new();
            for i in 0..get!(self, get_array_length(value)).unwrap_or(0) {
                items.push(self.returned(js, get!(self, get_element(value, i)), "reading an array")?);
            }
            return Ok(js.array(&items));
        }
        if get!(self, is_promise(value)) == Some(true) {
            let parts = self.items(js, self.hook(js, Hook::Pending, &[])?)?;
            let then = self.named(value, c"then").ok_or_else(|| Failure::Message("not an ArkTS promise".into()))?;
            let settle = [self.function_value(js.f64_of(parts[1])? as u64)?, self.function_value(js.f64_of(parts[2])? as u64)?];
            if self.call_function(then, value, &settle).is_none() {
                return Err(self.rethrow(js, "awaiting an ArkTS promise"));
            }
            return Ok(parts[0]);
        }
        if let Some(Bytes { data, length, view }) = self.bytes(value) {
            let (buffer, target) = js.arraybuffer(length);
            if length > 0 && !data.is_null() && !target.is_null() {
                std::ptr::copy_nonoverlapping(data as *const u8, target, length);
            }
            match view {
                View::Buffer => return Ok(buffer),
                View::Data => ok(napi_create_dataview(js.0, length, buffer, 0, &mut out))?,
                View::Typed(kind) => ok(napi_create_typedarray(js.0, kind, length / element_size(kind), buffer, 0, &mut out))?,
            }
            return Ok(out);
        }
        if get!(self, is_date(value)) == Some(true) {
            ok(napi_create_date(js.0, get!(self, get_date(value)).unwrap_or(f64::NAN), &mut out))?;
            return Ok(out);
        }
        if get!(self, is_error(value)) == Some(true) {
            let message = self.named(value, c"message").filter(|m| self.kind(*m) == kind::STRING);
            let message = message.map_or_else(|| js.string(""), |m| self.read_string(js, m));
            ok(napi_create_error(js.0, null_mut(), message, &mut out))?;
            for (name, v) in self.error_properties(value) {
                js.define(out, name, self.to_js(js, v)?, 1 | 2 | 4);
            }
            return Ok(out);
        }
        self.wrap(js, value, false)
    }

    /// Releases what either collector dropped.
    fn drain(&self, js: Js) {
        let collected = self.collected.take();
        for id in &collected {
            if let Some(reference) = self.imported.borrow_mut().remove(id) {
                self.delete(reference);
            }
        }
        let mut finalized = self.take_finalized();
        finalized.retain(|id| {
            let mut exported = self.exported.borrow_mut();
            // made again since
            if exported.get(id).is_none_or(|e| !self.ark.deref(e.reference).is_null()) {
                return false;
            }
            let removed = exported.remove(id);
            self.delete(removed.unwrap().reference);
            true
        });
        if collected.is_empty() && finalized.is_empty() {
            return;
        }
        let list = |ids: Vec<u64>| js.array(&ids.into_iter().map(|id| js.number(id as f64)).collect::<Vec<_>>());
        let _ = self.hook(js, Hook::Forget, &[list(collected), list(finalized)]);
    }
}

/// ArkTS called one of our functions.
unsafe extern "C" fn invoked(_: Env, info: Info) -> Value {
    let Some(st) = current() else { return null_mut() };
    let Some(bridge) = bridge_of(st) else { return null_mut() };
    let received = bridge.received(info);
    let id = received.data as u64;
    let is_class = bridge.exported.borrow().get(&id).is_some_and(|e| e.is_class);
    let construct = is_class && bridge.constructs(info);
    let run = |js: Js| {
        let args = received.args.iter().map(|a| bridge.to_js(js, *a)).collect::<Outcome<Vec<_>>>()?;
        let outer = bridge.this.replace(received.this);
        let result = bridge.hook(js, Hook::Run, &[js.number(id as f64), js.boolean(construct), js.array(&args)]);
        bridge.this.set(outer);
        bridge.to_ark(js, result?)
    };
    enter(st, &bridge, run).unwrap_or(null_mut())
}

/// Runs `f` in JS for a call from ArkTS. An exception goes back to ArkTS when JS is waiting
/// further up the stack, and is reported as uncaught otherwise.
fn enter(st: &State, bridge: &Bridge, f: impl FnOnce(Js) -> Outcome<Value>) -> Option<Value> {
    let js = st.js();
    let mut scope = null_mut();
    unsafe { napi_open_handle_scope(js.0, &mut scope) };
    let result = f(js).map_err(|e| fail(js, e)).ok();
    if bridge.depth.get() > 0 {
        if let Some(exception) = js.take_exception() {
            match bridge.to_ark(js, exception) {
                Ok(e) => bridge.throw(e),
                Err(_) => js.clear_exception(),
            }
        }
    } else {
        event_loop::report_pending(st);
    }
    unsafe { napi_close_handle_scope(js.0, scope) };
    // JS may be waiting for native code that called ArkTS
    event_loop::schedule_jobs(st);
    result
}

fn bridge_of(st: &State) -> Option<Rc<Bridge>> {
    st.platform.arkts.bridge.borrow().clone()
}

fn fail(js: Js, failure: Failure) {
    match failure {
        Failure::Message(e) => js.throw(&e),
        Failure::Pending if !js.is_exception_pending() => js.throw("a Node-API call failed"),
        Failure::Pending => {}
    }
}

unsafe fn connect(st: &State, env: Env, app: &'static App) -> Result<Rc<Bridge>, String> {
    let bridge = Rc::new(Bridge {
        ark: Ark::new(env, app)?,
        hooks: st.platform.arkts.hooks.borrow().clone(),
        imported: Default::default(),
        exported: Default::default(),
        deferreds: Default::default(),
        collected: Default::default(),
        constructing: Default::default(),
        this: Cell::new(null_mut()),
        depth: Cell::new(0),
    });
    *st.platform.arkts.bridge.borrow_mut() = Some(bridge.clone());
    Ok(bridge)
}

/// Connects the ArkTS environment of the app's main thread.
///
/// # Safety
/// `env` is this thread's ArkTS `napi_env`, inside a handle scope.
pub unsafe fn attach(env: Env, module: &str, kits: serde_json::Value) -> Result<(), String> {
    let st = current().ok_or("no runtime on this thread")?;
    connect(st, env, set_app(module, kits)?).map(drop)
}

/// This thread's bridge. A worker's is made on first use.
fn bridge(st: &State) -> Result<Rc<Bridge>, String> {
    if let Some(bridge) = bridge_of(st) {
        return Ok(bridge);
    }
    #[cfg(feature = "engine")]
    if st.host.parent.is_some() {
        let (env, app) = worker::open()?;
        return unsafe { connect(st, env, app) };
    }
    Err("ArkTS is only available in an app".into())
}

/// Passes a call of the ArkTS host on to JS (`emit` or `expose`, see arkts.js).
pub fn host(kind: &str, args: &[Value]) -> Option<Value> {
    let st = current()?;
    let bridge = bridge_of(st)?;
    enter(st, &bridge, |js| {
        let mut values = vec![js.string(kind)];
        for arg in args {
            values.push(bridge.to_js(js, *arg)?);
        }
        let result = js.call(js.get(js.global(), "__nsArktsHost")?, js.undefined(), &values)?;
        bridge.to_ark(js, result)
    })
}

/// Runs `f` in an ArkTS handle scope, for callbacks that don't come from ArkTS.
pub fn scoped(f: impl FnOnce()) {
    let bridge = current().and_then(bridge_of);
    let _ark = bridge.as_ref().map(|b| b.scope());
    f();
}

pub fn drain(st: &State) {
    if let Some(bridge) = bridge_of(st) {
        let _ark = bridge.scope();
        bridge.drain(st.js());
    }
}

pub fn shutdown(st: &State) {
    st.platform.arkts.bridge.take();
    worker::close();
}

/// Runs `f`, which may call ArkTS, for a native function with up to `N` arguments.
unsafe fn with_bridge<const N: usize>(
    env: napi_env,
    info: napi_callback_info,
    f: impl FnOnce(Js, &Bridge, [napi_value; N]) -> Outcome<napi_value>,
) -> napi_value {
    let st = state(env);
    let (args, ..) = cb_args::<N>(env, info);
    let result = match bridge(st) {
        Ok(bridge) => {
            let _ark = bridge.scope();
            bridge.depth.set(bridge.depth.get() + 1);
            let result = f(st.js(), &bridge, args);
            bridge.depth.set(bridge.depth.get() - 1);
            result
        }
        Err(e) => Err(Failure::Message(e)),
    };
    result.unwrap_or_else(|e| {
        fail(st.js(), e);
        null_mut()
    })
}

macro_rules! natives {
    ($($(#[$doc:meta])* $name:ident($js:ident, $ark:ident, [$($arg:ident),*]) $body:block)*) => {
        $($(#[$doc])* unsafe extern "C" fn $name(env: napi_env, info: napi_callback_info) -> napi_value {
            with_bridge(env, info, |$js, $ark, [$($arg),*]| $body)
        })*
    };
}

natives! {
    id(js, ark, []) {
        Ok(js.number(ark.next() as f64))
    }
    load(js, ark, [name]) {
        let name = js.to_string(name);
        if let Some(exports) = ark.load(&name) {
            return ark.to_js(js, exports);
        }
        Err(match ark.rethrow(js, "loading") {
            Failure::Message(_) => Failure::Message(format!("no ArkTS module '{name}'")),
            e => e,
        })
    }
    /// arktsKit(name): JSON of `{ symbol: [module, export] }`, undefined for an unknown kit
    kit(js, ark, [name]) {
        Ok(ark.app.kits.get(js.to_string(name)).map_or_else(|| js.undefined(), |kit| js.string(&kit.to_string())))
    }
    /// arktsHandle(value, f): calls `f(env, napi_value)` with Pointers for the native SDK's
    /// functions that take ArkTS values
    handle(js, ark, [value, f]) {
        let value = ark.to_ark(js, value)?;
        let pointer = |address| crate::interop::new_pointer(state(js.0), address, None);
        Ok(js.call(f, js.undefined(), &[pointer(ark.env as usize), pointer(value as usize)])?)
    }
    /// arktsGlobal(): ArkTS's globalThis
    global(js, ark, []) {
        ark.wrap(js, get!(ark, get_global()).ok_or_else(|| failed("reading the ArkTS global"))?, false)
    }
    get_property(js, ark, [id, key]) {
        let (object, key) = (ark.object(js.f64_of(id)?)?, ark.key(js, key)?);
        ark.returned(js, get!(ark, get_property(object, key)), "reading an ArkTS property")
    }
    /// arktsSet(id, key, value, function): `function` is the id of the ArkTS function to set instead, or 0
    set_property(js, ark, [id, key, value, function]) {
        let (object, key) = (ark.object(js.f64_of(id)?)?, ark.key(js, key)?);
        let value = match js.f64_of(function)? as u64 {
            0 => ark.to_ark(js, value)?,
            function => ark.function_value(function)?,
        };
        match (ark.api.set_property)(ark.env, object, key, value) {
            0 => Ok(js.undefined()),
            _ => Err(ark.rethrow(js, "setting an ArkTS property")),
        }
    }
    has_property(js, ark, [id, key]) {
        let (object, key) = (ark.object(js.f64_of(id)?)?, ark.key(js, key)?);
        Ok(js.boolean(get!(ark, has_property(object, key)) == Some(true)))
    }
    delete_property(js, ark, [id, key]) {
        let (object, key) = (ark.object(js.f64_of(id)?)?, ark.key(js, key)?);
        Ok(js.boolean(get!(ark, delete_property(object, key)) == Some(true)))
    }
    keys(js, ark, [id]) {
        ark.returned(js, ark.keys(ark.object(js.f64_of(id)?)?), "listing an ArkTS object")
    }
    /// arktsCall(id, thisId, args)
    call(js, ark, [id, this, args]) {
        let args = ark.list_to_ark(js, args)?;
        let this = match js.f64_of(this)? {
            0.0 => ark.undefined(),
            id => ark.object(id)?,
        };
        ark.returned(js, ark.call_function(ark.object(js.f64_of(id)?)?, this, &args), "the ArkTS call")
    }
    new(js, ark, [id, args]) {
        let args = ark.list_to_ark(js, args)?;
        let class = ark.object(js.f64_of(id)?)?;
        ark.returned(js, get!(ark, new_instance(class, args.len(), args.as_ptr())), "the ArkTS constructor")
    }
    /// arktsConstruct(baseId, classId, args): `super(...)` of a JS class
    construct(js, ark, [base, class, args]) {
        let args = ark.list_to_ark(js, args)?;
        let class = js.f64_of(class)?;
        let (base, target) = (ark.object(js.f64_of(base)?)?, ark.object(class)?);
        ark.constructing.borrow_mut().push(class as u64);
        let result = ark.returned(js, ark.construct(base, &args, target), "the ArkTS constructor");
        ark.constructing.borrow_mut().pop();
        result
    }
    instance_of(js, ark, [object, class]) {
        let (object, class) = (ark.object(js.f64_of(object)?)?, ark.object(js.f64_of(class)?)?);
        Ok(js.boolean(get!(ark, instance_of(object, class)) == Some(true)))
    }
    /// arktsClass(name, function): an ArkTS class whose constructor runs `function`
    class(js, ark, [name, function]) {
        let function = js.f64_of(function)? as u64;
        let class = ark.class(&js.to_string(name), function, invoked).ok_or_else(|| failed("creating an ArkTS class"))?;
        ark.exported.borrow_mut().insert(function, Exported { reference: null_mut(), is_class: true });
        let id = ark.next();
        ark.import(id, class)?;
        Ok(js.number(id as f64))
    }
    /// arktsMember(classId, isStatic, key, value, get, set): the last three are functions' ids, or 0
    member(js, ark, [class, is_static, key, value, getter, setter]) {
        let class = ark.object(js.f64_of(class)?)?;
        let target = if js.bool_of(is_static) { Some(class) } else { ark.named(class, c"prototype") };
        let mut members = [None; 3];
        for (member, id) in members.iter_mut().zip([value, getter, setter]) {
            let id = js.f64_of(id)? as u64;
            if id != 0 {
                *member = Some(ark.function_value(id)?);
            }
        }
        let key = ark.key(js, key)?;
        match target.and_then(|t| ark.define(t, key, members)) {
            Some(_) => Ok(js.undefined()),
            None => Err(ark.rethrow(js, "defining an ArkTS member")),
        }
    }
    /// arktsThis(): `this` of the function ArkTS is calling
    this(js, ark, []) {
        ark.to_js(js, ark.this.get())
    }
    /// arktsSettle(id, resolve, value)
    settle(js, ark, [id, resolve, value]) {
        let deferred = ark.deferreds.borrow_mut().remove(&(js.f64_of(id)? as u64));
        if let Some(deferred) = deferred {
            let value = ark.to_ark(js, value).unwrap_or_else(|_| {
                js.clear_exception();
                ark.undefined()
            });
            let settle = if js.bool_of(resolve) { ark.api.resolve_deferred } else { ark.api.reject_deferred };
            settle(ark.env, deferred, value);
        }
        Ok(js.undefined())
    }
    /// arktsToken(id): releases the ArkTS object `id` once it's collected
    token(js, ark, [id]) {
        unsafe extern "C" fn collected(_: napi_env, data: *mut c_void, _: *mut c_void) {
            let (collected, id) = *Box::from_raw(data as *mut (Collected, u64));
            collected.borrow_mut().push(id);
        }
        let data = Box::new((ark.collected.clone(), js.f64_of(id)? as u64));
        let mut token = null_mut();
        ok(napi_create_external(js.0, Box::into_raw(data) as *mut c_void, Some(collected), null_mut(), &mut token))?;
        Ok(token)
    }
}

/// arktsBind(hooks)
unsafe extern "C" fn bind(env: napi_env, info: napi_callback_info) -> napi_value {
    let js = Js(env);
    let ([hooks], ..) = cb_args::<1>(env, info);
    let hooks = HOOKS.map(|name| js.reference(js.get(hooks, name).unwrap_or(null_mut()), 1));
    *state(env).platform.arkts.hooks.borrow_mut() = hooks.to_vec();
    null_mut()
}

pub fn install(js: Js, natives: napi_value) {
    type Cb = unsafe extern "C" fn(napi_env, napi_callback_info) -> napi_value;
    for (name, f) in [
        ("arktsBind", bind as Cb),
        ("arktsId", id),
        ("arktsLoad", load),
        ("arktsKit", kit),
        ("arktsHandle", handle),
        ("arktsGlobal", global),
        ("arktsGet", get_property),
        ("arktsSet", set_property),
        ("arktsHas", has_property),
        ("arktsDelete", delete_property),
        ("arktsKeys", keys),
        ("arktsCall", call),
        ("arktsNew", new),
        ("arktsConstruct", construct),
        ("arktsInstanceOf", instance_of),
        ("arktsClass", class),
        ("arktsMember", member),
        ("arktsThis", this),
        ("arktsSettle", settle),
        ("arktsToken", token),
    ] {
        js.set(natives, name, js.function(name, Some(f), null_mut()));
    }
}
