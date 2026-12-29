//! ArkTS from JavaScript: the app's ArkTS VM runs on the same thread, reached through the
//! system's Node-API.
//!
//! ArkTS objects and functions are live V8 objects that forward to them. Primitives, arrays,
//! plain objects, buffers, dates and errors are copied; promises and functions are connected.

mod convert;
mod extend;
mod object;

use crate::event_loop;
use crate::state::{state, State};
use nativescript_core::platform::arkts::api::*;
pub(crate) use nativescript_core::platform::arkts::get;
use nativescript_core::platform::arkts::{worker, App, Ark, Bytes, Received, View};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::null_mut;
use std::rc::Rc;

/// A V8 exception is pending, or a message to throw.
pub(crate) enum Failure {
    Pending,
    Message(String),
}

impl From<String> for Failure {
    fn from(e: String) -> Self {
        Failure::Message(e)
    }
}

pub(crate) type Outcome<T> = Result<T, Failure>;

/// What an ArkTS function made by us does.
enum Target {
    Call { function: v8::Global<v8::Function>, this: Option<v8::Global<v8::Object>> },
    /// A method or accessor of a class extending an ArkTS one.
    Method { function: v8::Global<v8::Function>, is_static: bool },
    /// A function in a field of such an instance, which keeps it alive.
    Field(v8::Weak<v8::Function>),
    /// The class itself, constructed by ArkTS.
    Class(v8::Global<v8::Function>),
    Settle { resolver: v8::Global<v8::PromiseResolver>, reject: bool },
}

struct Exported {
    target: Rc<Target>,
    /// weak, to hand out the same ArkTS function again
    reference: Ref,
}

pub struct Bridge {
    ark: Ark,
    imported: RefCell<HashMap<u64, Imported>>,
    exported: RefCell<HashMap<u64, Exported>>,
    /// ids collected by V8, released outside its GC
    collected: Rc<RefCell<Vec<u64>>>,
    object_template: v8::Global<v8::ObjectTemplate>,
    /// for instances of JS classes extending ArkTS ones
    instance_template: v8::Global<v8::ObjectTemplate>,
    /// ids in `imported` of the classes whose ArkTS constructor is running
    constructing: RefCell<Vec<u64>>,
    /// on functions: the forwarding object with their id
    wrapper_key: v8::Global<v8::Private>,
    /// on functions passed to ArkTS: their id in `exported`
    export_key: v8::Global<v8::Private>,
}

struct Imported {
    value: Ref,
    wrapper: v8::Weak<v8::Object>,
    role: Role,
    /// keeps an instance ArkTS was given, and its fields
    pin: Option<v8::Global<v8::Object>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Role {
    Plain,
    /// a JS class extending an ArkTS one
    Class,
    Instance,
}

impl std::ops::Deref for Bridge {
    type Target = Ark;
    fn deref(&self) -> &Ark {
        &self.ark
    }
}

impl Bridge {
    /// # Safety
    /// `env` is the ArkTS environment of this thread, inside a handle scope.
    pub unsafe fn new(scope: &mut v8::PinScope, env: Env, app: &'static App) -> Result<Self, String> {
        let ark = Ark::new(env, app)?;
        let object_template = object::template(scope);
        let instance_template = extend::template(scope);
        let key = |name: &str| {
            let name = v8::String::new(scope, name);
            let key = v8::Private::new(scope, name);
            v8::Global::new(scope, key)
        };
        let (wrapper_key, export_key) = (key("ns#arkts"), key("ns#arktsExport"));
        Ok(Bridge {
            ark,
            imported: Default::default(),
            exported: Default::default(),
            collected: Default::default(),
            object_template,
            instance_template,
            constructing: Default::default(),
            wrapper_key,
            export_key,
        })
    }

    /// Throws the pending ArkTS exception in V8.
    pub(crate) fn rethrow(&self, scope: &mut v8::PinScope, what: &str) -> Failure {
        let Some(exception) = self.take_exception() else {
            return Failure::Message(format!("{what} failed"));
        };
        match self.to_v8(scope, exception) {
            Ok(e) => {
                scope.throw_exception(e);
                Failure::Pending
            }
            Err(e) => e,
        }
    }

    pub(crate) fn call<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        function: Value,
        this: Value,
        args: &[Value],
    ) -> Outcome<v8::Local<'s, v8::Value>> {
        match self.call_function(function, this, args) {
            Some(result) => self.to_v8(scope, result),
            None => Err(self.rethrow(scope, "the ArkTS call")),
        }
    }

    /// Exports of an ArkTS module: `@ohos.*` from the system, else a file of the app.
    pub(crate) fn load<'s>(&self, scope: &mut v8::PinScope<'s, '_>, name: &str) -> Outcome<v8::Local<'s, v8::Value>> {
        let _ark = self.scope();
        match self.ark.load(name) {
            Some(v) => self.to_v8(scope, v),
            None => Err(match self.rethrow(scope, "loading") {
                Failure::Message(_) => Failure::Message(format!("no ArkTS module '{name}'")),
                e => e,
            }),
        }
    }

    /// Releases what either collector dropped.
    fn drain(&self) {
        for id in self.collected.take() {
            if let Some(i) = self.imported.borrow_mut().remove(&id) {
                self.delete(i.value);
            }
        }
        for id in self.take_finalized() {
            let removed = self.exported.borrow_mut().remove(&id);
            if let Some(e) = removed {
                self.delete(e.reference);
            }
        }
    }

    /// An ArkTS function that runs `target`.
    fn export(&self, target: Target) -> Outcome<(u64, Value)> {
        let id = self.next();
        let (function, reference) =
            self.function(id, invoked).ok_or_else(|| "creating an ArkTS function failed".to_owned())?;
        if !matches!(target, Target::Settle { .. } | Target::Call { this: Some(_), .. }) {
            self.set_id(function, -(id as f64));
        }
        self.exported.borrow_mut().insert(id, Exported { target: Rc::new(target), reference });
        Ok((id, function))
    }

    /// The JS function behind one ArkTS got from us.
    fn original<'s>(&self, scope: &mut v8::PinScope<'s, '_>, id: u64) -> Option<v8::Local<'s, v8::Function>> {
        let target = self.exported.borrow().get(&id)?.target.clone();
        match &*target {
            Target::Call { function, .. } | Target::Method { function, .. } | Target::Class(function) => {
                Some(v8::Local::new(scope, function))
            }
            Target::Field(function) => function.to_local(scope),
            Target::Settle { .. } => None,
        }
    }

    /// The function exported as `id`, unless ArkTS collected it.
    fn exported_value(&self, id: u64) -> Option<Value> {
        let reference = self.exported.borrow().get(&id)?.reference;
        Some(self.ark.deref(reference)).filter(|v| !v.is_null())
    }
}

/// ArkTS called one of our functions.
unsafe extern "C" fn invoked(_: Env, info: Info) -> Value {
    let Some(st) = event_loop::current() else { return null_mut() };
    let Some(bridge) = st.platform.arkts.borrow().clone() else { return null_mut() };
    let received = bridge.received(info);
    let target = bridge.exported.borrow().get(&(received.data as u64)).map(|e| e.target.clone());
    let Some(target) = target else { return null_mut() };
    let construct = matches!(*target, Target::Class(_)) && bridge.constructs(info);
    enter(&st, |scope| bridge.run(scope, &target, &received, construct)).unwrap_or(null_mut())
}

/// Runs `f` in V8 for a call from ArkTS. An exception goes back to ArkTS when JS is waiting
/// further up the stack, and is reported as uncaught otherwise.
pub(crate) fn enter(
    st: &State,
    f: impl for<'s, 'i> FnOnce(&mut v8::PinScope<'s, 'i>) -> Outcome<Value>,
) -> Option<Value> {
    let bridge = st.platform.arkts.borrow().clone()?;
    let context = st.context_local()?;
    let isolate = unsafe { &mut *st.isolate.get() };
    v8::scope!(let handles, isolate);
    let nested = crate::ffi::is_current(handles, context);
    let scope = &mut v8::ContextScope::new(handles, context);
    v8::tc_scope!(let tc, scope);
    let result = f(tc);
    if let Err(Failure::Message(e)) = &result {
        crate::throw_error(tc, e);
    }
    if tc.has_terminated() {
        return None;
    }
    if let Some(exception) = tc.exception() {
        let message = tc.message();
        tc.reset();
        if nested {
            if let Ok(e) = bridge.to_ark(tc, exception) {
                bridge.throw(e);
            }
            return None;
        }
        crate::report_exception(tc, exception, message);
        st.uncaught.set(st.uncaught.get() + 1);
    }
    if nested {
        event_loop::schedule_microtasks(st);
    } else {
        event_loop::checkpoint(tc, st);
    }
    result.ok()
}

/// Passes a call of the ArkTS host on to JS (`emit` or `expose`, see arkts.js).
pub fn host(kind: &str, args: &[Value]) -> Option<Value> {
    let st = event_loop::current()?;
    let bridge = st.platform.arkts.borrow().clone()?;
    enter(&st, |scope| {
        let global = scope.get_current_context().global(scope);
        let key = v8::String::new(scope, "__nsArktsHost").unwrap();
        let hook = global.get(scope, key.into()).ok_or(Failure::Pending)?;
        let hook = v8::Local::<v8::Function>::try_from(hook).map_err(|_| "no ArkTS host".to_owned())?;
        let mut values = vec![v8::String::new(scope, kind).unwrap().into()];
        for arg in args {
            values.push(bridge.to_v8(scope, *arg)?);
        }
        let recv = v8::undefined(scope).into();
        let result = hook.call(scope, recv, &values).ok_or(Failure::Pending)?;
        bridge.to_ark(scope, result)
    })
}

/// Runs `f` in an ArkTS handle scope, for callbacks that don't come from ArkTS.
pub fn scoped(f: impl FnOnce()) {
    let bridge = event_loop::current().and_then(|st| st.platform.arkts.borrow().clone());
    let _ark = bridge.as_ref().map(|b| b.scope());
    f();
}

pub fn drain(st: &State) {
    if let Some(bridge) = &*st.platform.arkts.borrow() {
        bridge.drain();
    }
}

pub(crate) fn fail(scope: &mut v8::PinScope, failure: Failure) {
    if let Failure::Message(e) = failure {
        crate::throw_error(scope, &e);
    }
}

type Args<'s> = v8::FunctionCallbackArguments<'s>;
type Rv<'s> = v8::ReturnValue<'s, v8::Value>;

/// This thread's bridge. A worker's is made on first use.
fn bridge(scope: &mut v8::PinScope) -> Result<Rc<Bridge>, String> {
    let st = state(scope);
    if let Some(bridge) = &*st.platform.arkts.borrow() {
        return Ok(bridge.clone());
    }
    if st.parent.borrow().is_none() {
        return Err("ArkTS is only available in an app".into());
    }
    let (env, app) = worker::open()?;
    let bridge = Rc::new(unsafe { Bridge::new(scope, env, app) }?);
    *st.platform.arkts.borrow_mut() = Some(bridge.clone());
    Ok(bridge)
}

pub fn shutdown(st: &State) {
    st.platform.arkts.take();
    worker::close();
}

fn with_bridge<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    mut rv: Rv<'s>,
    f: impl FnOnce(&mut v8::PinScope<'s, '_>, &Bridge) -> Outcome<v8::Local<'s, v8::Value>>,
) {
    let result = bridge(scope).map_err(Failure::Message).and_then(|bridge| f(scope, &bridge));
    match result {
        Ok(v) => rv.set(v),
        Err(e) => fail(scope, e),
    }
}

fn load<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, rv: Rv<'s>) {
    let name = args.get(0).to_rust_string_lossy(scope);
    with_bridge(scope, rv, |scope, bridge| bridge.load(scope, &name));
}

/// arktsKit(name): JSON of `{ symbol: [module, export] }`, undefined for an unknown kit
fn kit<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, rv: Rv<'s>) {
    let name = args.get(0).to_rust_string_lossy(scope);
    with_bridge(scope, rv, |scope, bridge| {
        Ok(match bridge.app.kits.get(&name) {
            Some(kit) => v8::String::new(scope, &kit.to_string()).unwrap().into(),
            None => v8::undefined(scope).into(),
        })
    });
}

/// arktsHandle(value, f): calls `f(env, napi_value)` with Pointers for the native SDK's
/// functions that take ArkTS values
fn handle<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, rv: Rv<'s>) {
    with_bridge(scope, rv, |scope, bridge| {
        let _ark = bridge.scope();
        let f = v8::Local::<v8::Function>::try_from(args.get(1)).map_err(|_| "expected a function".to_owned())?;
        let value = bridge.to_ark(scope, args.get(0))?;
        let st = state(scope);
        let env = crate::interop::new_pointer(scope, &st, bridge.env as usize, None).into();
        let value = crate::interop::new_pointer(scope, &st, value as usize, None).into();
        let recv = v8::undefined(scope).into();
        f.call(scope, recv, &[env, value]).ok_or(Failure::Pending)
    });
}

pub fn install<'s>(scope: &mut v8::PinScope<'s, '_>, natives: v8::Local<'s, v8::Object>) {
    for (name, f) in [
        ("arktsLoad", v8::Function::new(scope, load)),
        ("arktsKit", v8::Function::new(scope, kit)),
        ("arktsHandle", v8::Function::new(scope, handle)),
        ("arktsGlobal", v8::Function::new(scope, extend::global)),
        ("arktsDefine", v8::Function::new(scope, extend::define)),
        ("arktsMethods", v8::Function::new(scope, extend::methods)),
        ("arktsRelease", v8::Function::new(scope, extend::release)),
    ] {
        let key = v8::String::new(scope, name).unwrap();
        natives.set(scope, key.into(), f.unwrap().into());
    }
}
