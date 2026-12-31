//! GObject classes implemented in JS (core/js/linux/gobject.js describes them, this registers
//! and runs them). An instance's JS object is a view of its instance struct with the
//! class's prototype; it holds a toggle reference, so it is kept alive while native code
//! references the GObject and only weakly held otherwise.

use crate::handles::{self, Kind};
use crate::interop::{self, keys};
use crate::state::{state, State};
use super::{methods, signals};
use crate::{marshal, report_exception, structs, throw_error, weak};
use nativescript_core::main_loop::MainLoop;
use nativescript_core::platform::gobject::{self as gobj, ClassDef, GType, GValue, In, Val, Values, Want};
use nativescript_metadata::Type;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::ffi::CString;
use std::rc::Rc;

type Args<'s> = v8::FunctionCallbackArguments<'s>;
type Rv<'s> = v8::ReturnValue<'s, v8::Value>;

pub struct Prop {
    /// the JS property: an accessor of the class, or of gobject.js reading `slot`
    key: v8::Global<v8::Value>,
    /// where gobject.js's accessors keep the value (a Symbol)
    slot: v8::Global<v8::Value>,
    /// read and written through `key` (an accessor of the class, or an override)
    custom: bool,
}

pub struct Class {
    cls: v8::Global<v8::Function>,
    proto: v8::Global<v8::Object>,
    /// a view with the class's prototype, cloned for each instance
    template: Option<v8::Global<v8::Object>>,
    /// instance struct of the nearest native ancestor
    base: Type,
    gtype: GType,
    def: &'static ClassDef,
    props: Vec<Prop>,
}

struct Entry {
    weak: Rc<WeakCell>,
    strong: Option<v8::Global<v8::Object>>,
    def: &'static ClassDef,
}

/// A weak handle to a JS object. V8 holds a reference to the cell (the callback's
/// parameter) until it collects the object or the handle is reset.
struct WeakCell {
    slot: Cell<*const v8::Data>,
    address: usize,
}

thread_local! {
    /// cells of JS objects collected since the last drain
    static COLLECTED: RefCell<Vec<Rc<WeakCell>>> = const { RefCell::new(Vec::new()) };
}

/// Runs during GC: no JS, no borrows of the runtime's state.
unsafe extern "C" fn weak_callback(info: *const std::ffi::c_void) {
    let cell = unsafe { Rc::from_raw(weak::parameter(info) as *const WeakCell) };
    unsafe { weak::reset(cell.slot.replace(std::ptr::null())) };
    COLLECTED.with(|c| c.borrow_mut().push(cell));
}

impl WeakCell {
    fn new(isolate: &mut v8::Isolate, object: v8::Local<v8::Object>, address: usize) -> Rc<Self> {
        let cell = Rc::new(WeakCell { slot: Cell::new(std::ptr::null()), address });
        let parameter = Rc::into_raw(cell.clone()) as *const std::ffi::c_void;
        cell.slot.set(weak::new(isolate, object.into(), parameter, weak_callback));
        cell
    }

    fn get<'s>(&self) -> Option<v8::Local<'s, v8::Object>> {
        let slot = self.slot.get();
        // SAFETY: a Local is a pointer to a handle slot
        (!slot.is_null()).then(|| unsafe { std::mem::transmute::<*const v8::Data, v8::Local<'s, v8::Object>>(slot) })
    }
}

impl Drop for Entry {
    fn drop(&mut self) {
        let slot = self.weak.slot.replace(std::ptr::null());
        if !slot.is_null() {
            unsafe {
                weak::reset(slot);
                // V8's reference: the callback won't run
                Rc::decrement_strong_count(Rc::as_ptr(&self.weak));
            }
        }
    }
}

/// Index of a JS class in [`GObjects::classes`]
fn class_key<'s>(scope: &v8::PinScope<'s, '_, ()>) -> v8::Local<'s, v8::Private> {
    keys::fixed(scope, 6, "ns#gclass")
}

/// Map of a GObject's JS object: closure data address to its signal handler
fn handlers_key<'s>(scope: &v8::PinScope<'s, '_, ()>) -> v8::Local<'s, v8::Private> {
    keys::fixed(scope, 7, "ns#handlers")
}

/// Calls `__nsGObject[name](...args)`, the GObject subclassing hooks of the prelude:
/// `Ok(None)` without a prelude, `Err` when the hook threw.
fn hook<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    name: &str,
    args: &[v8::Local<'s, v8::Value>],
) -> Result<Option<v8::Local<'s, v8::Value>>, ()> {
    let global = scope.get_current_context().global(scope);
    let key = v8::String::new(scope, "__nsGObject").unwrap();
    let Some(hooks) = global.get(scope, key.into()).and_then(|h| h.to_object(scope)) else {
        return Ok(None);
    };
    let key = v8::String::new(scope, name).unwrap();
    let Some(f) = hooks
        .get(scope, key.into())
        .and_then(|f| v8::Local::<v8::Function>::try_from(f).ok())
    else {
        return Ok(None);
    };
    f.call(scope, hooks.into(), args).map(Some).ok_or(())
}

/// `new` on a struct constructor: `Ok(None)` unless it makes a GObject, `Err("")` when it threw.
pub fn construct<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    ty: &Type,
    args: &Args<'s>,
) -> Result<Option<v8::Local<'s, v8::Value>>, String> {
    if let Some(target) = subclass_target(scope, args) {
        construct_subclass(scope, st, target, args.get(0))
    } else if args.new_target().is_function() {
        construct_native(scope, st, ty, args.get(0))
    } else {
        Ok(None)
    }
}

/// `class X extends GtkButton` reaches the struct constructor through `super()`, and
/// TypeScript's ES5 classes through `_super.call(this)`: the class constructed (which,
/// unlike struct constructors, has no type tag) is built by the prelude as a GObject.
fn subclass_target<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    args: &Args<'s>,
) -> Option<v8::Local<'s, v8::Object>> {
    let target = if args.new_target().is_function() {
        args.new_target().to_object(scope)?
    } else {
        let this = args.this();
        let global = scope.get_current_context().global(scope);
        if this.strict_equals(global.into()) {
            return None;
        }
        let key = v8::String::new(scope, "constructor").unwrap();
        let ctor = this.get(scope, key.into())?;
        if !ctor.is_function() {
            return None;
        }
        ctor.to_object(scope)?
    };
    let key = keys::type_tag(scope);
    if target.has_private(scope, key).unwrap_or(true) {
        return None;
    }
    Some(target)
}

/// Gives a struct constructor `.extend`.
pub fn extend_constructor<'s>(scope: &mut v8::PinScope<'s, '_>, constructor: v8::Local<'s, v8::Function>) -> Option<()> {
    let extend = v8::Function::builder(struct_extend).build(scope)?;
    let key = v8::String::new(scope, "extend")?;
    constructor.define_own_property(scope, key.into(), extend.into(), v8::PropertyAttribute::DONT_ENUM);
    Some(())
}

/// `GtkButton.extend(name?, members)`
fn struct_extend<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let mut list = vec![args.this().into()];
    list.extend((0..args.length()).map(|i| args.get(i)));
    match hook(scope, "extend", &list) {
        Ok(Some(v)) => rv.set(v),
        Ok(None) => throw_error(scope, "GObject subclassing needs the runtime's prelude"),
        Err(()) => {}
    }
}

/// `[initializer.args]` (rfcs#56), and the frozen options of every GObject's constructor that
/// native code created.
struct Initializer {
    args: v8::Global<v8::Symbol>,
    native: v8::Global<v8::Object>,
}

fn initializer<'a>(scope: &mut v8::PinScope<'_, '_>, st: &'a State) -> Option<&'a Initializer> {
    if let Some(i) = st.platform.gobjects.initializer.get() {
        return Some(i);
    }
    let list = hook(scope, "initializer", &[]).ok().flatten()?;
    let list = v8::Local::<v8::Array>::try_from(list).ok()?;
    let args = v8::Local::<v8::Symbol>::try_from(list.get_index(scope, 0)?).ok()?;
    let native = list.get_index(scope, 1)?.to_object(scope)?;
    let _ = st.platform.gobjects.initializer.set(Initializer { args: v8::Global::new(scope, args), native: v8::Global::new(scope, native) });
    st.platform.gobjects.initializer.get()
}

#[derive(Default)]
pub struct GObjects {
    classes: RefCell<Vec<Class>>,
    instances: RefCell<HashMap<usize, Entry, nativescript_core::native::FxBuildHasher>>,
    /// `new` calls inside g_object_new: (GType, JS object once a vfunc needed it)
    constructing: RefCell<Vec<(GType, Option<v8::Global<v8::Object>>)>>,
    /// JS objects of native instances, while their class's constructor runs
    adopting: RefCell<Vec<v8::Global<v8::Object>>>,
    /// instances in dispose: tracking them again would resurrect them
    disposing: RefCell<Vec<usize>>,
    signals: RefCell<HashMap<(GType, String), Rc<gobj::SignalInfo>>>,
    /// connected signal handlers: closure data -> instance
    connected: RefCell<HashMap<usize, usize, nativescript_core::native::FxBuildHasher>>,
    host: OnceCell<&'static Host>,
    /// toggle-reference data of native classes' instances
    native: OnceCell<&'static ClassDef>,
    wrappers: RefCell<HashMap<GType, Wrapper, nativescript_core::native::FxBuildHasher>>,
    protos: RefCell<HashMap<GType, v8::Global<v8::Object>, nativescript_core::native::FxBuildHasher>>,
    /// struct name -> the GObject type or interface it names, 0 for other structs
    pointees: RefCell<HashMap<String, GType, nativescript_core::native::FxBuildHasher>>,
    initializer: OnceCell<Initializer>,
    /// struct name -> its GType, found through `*_get_type` when not registered yet
    named: RefCell<HashMap<String, GType, nativescript_core::native::FxBuildHasher>>,
}

enum Wrapper {
    NotObject,
    JsClass,
    /// an interop.Pointer with the class's prototype, cloned per instance
    Native(v8::Global<v8::Object>),
}

pub struct Host {
    state: *const State,
    thread: std::thread::ThreadId,
    main_loop: MainLoop,
    /// cleared when the runtime goes: its GObjects may outlive it
    alive: std::sync::atomic::AtomicBool,
}

// the state is only used on its thread: other threads hop to it
unsafe impl Sync for Host {}

impl Host {
    /// `f` on the JS thread, without a V8 scope
    fn on_thread(&self, f: impl FnOnce(&State)) {
        if !self.alive.load(std::sync::atomic::Ordering::Acquire) {
            return;
        }
        let st = unsafe { &*self.state };
        if on_js_thread(self.thread) {
            f(st);
        } else {
            crate::event_loop::run_on_js_thread(&self.main_loop, Box::new(|| f(st)));
        }
    }

    fn run(&self, f: impl FnOnce(&mut v8::PinScope<'_, '_>, &State)) {
        if !self.alive.load(std::sync::atomic::Ordering::Acquire) {
            return;
        }
        let st = unsafe { &*self.state };
        let call = || with_scope(st, |scope| f(scope, st));
        if on_js_thread(self.thread) {
            call();
        } else {
            crate::event_loop::run_on_js_thread(&self.main_loop, Box::new(call));
        }
    }
}

#[inline]
fn on_js_thread(thread: std::thread::ThreadId) -> bool {
    thread_local!(static THREAD: std::thread::ThreadId = std::thread::current().id());
    THREAD.with(|t| *t == thread)
}

/// A scope in the runtime's context, entered from C.
fn with_scope(st: &State, f: impl FnOnce(&mut v8::PinScope<'_, '_>)) {
    let Some(context) = st.context_local() else {
        return;
    };
    let isolate = unsafe { &mut *st.isolate.get() };
    crate::ffi::js_scope!(tc, isolate, context);
    f(tc);
    if let Some(exception) = tc.exception() {
        let message = tc.message();
        report_exception(tc, exception, message);
        st.uncaught.set(st.uncaught.get() + 1);
    }
}

impl gobj::Host for Host {
    fn get_property(&self, class: u32, object: usize, index: usize, value: *mut GValue) {
        self.run(|scope, st| {
            let Some(obj) = instance(scope, st, object, false) else { return };
            let classes = st.platform.gobjects.classes.borrow();
            let prop = &classes[class as usize].props[index];
            let key = v8::Local::new(scope, if prop.custom { &prop.key } else { &prop.slot });
            drop(classes);
            let Some(v) = obj.get(scope, key) else { return };
            if !v.is_undefined() {
                if let Err(e) = unsafe { set_value(scope, value, v) } {
                    throw_error(scope, &e);
                }
            }
        });
    }

    fn set_property(&self, class: u32, object: usize, index: usize, value: *const GValue) {
        self.run(|scope, st| {
            let Some(obj) = instance(scope, st, object, false) else { return };
            let v = unsafe { to_js(scope, st, gobj::read(value)) };
            let classes = st.platform.gobjects.classes.borrow();
            let prop = &classes[class as usize].props[index];
            let key = v8::Local::new(scope, if prop.custom { &prop.key } else { &prop.slot });
            drop(classes);
            obj.set(scope, key, v);
        });
    }

    fn finalize(&self, object: usize) {
        self.on_thread(|st| {
            let entry = st.platform.gobjects.instances.borrow_mut().remove(&object);
            drop(entry);
        });
    }

    fn toggle(&self, object: usize, is_last: bool) {
        self.on_thread(|st| {
            let mut instances = st.platform.gobjects.instances.borrow_mut();
            let Some(entry) = instances.get_mut(&object) else { return };
            entry.strong = if is_last {
                None
            } else {
                let isolate = unsafe { &mut *st.isolate.get() };
                entry.weak.get().map(|o| v8::Global::new(isolate, o))
            };
        });
    }
}

fn host(st: &State) -> &'static Host {
    st.platform.gobjects.host.get_or_init(|| {
        Box::leak(Box::new(Host {
            state: st,
            thread: st.thread,
            main_loop: st.main_loop.clone(),
            alive: std::sync::atomic::AtomicBool::new(true),
        }))
    })
}

fn native_def(st: &State) -> &'static ClassDef {
    st.platform.gobjects.native.get_or_init(|| Box::leak(Box::new(ClassDef::new(host(st), u32::MAX, false))))
}

/// The struct a `Struct *` type points to.
#[inline]
pub fn pointee(ty: &Type) -> Option<&str> {
    match ty {
        Type::Pointer(inner) => match &**inner {
            Type::Struct(name) => Some(name),
            _ => None,
        },
        _ => None,
    }
}

/// Whether a struct's name stands for a GObject type.
pub fn is_object_type(st: &State, name: &str) -> bool {
    pointee_gtype(st, name) != 0
}

/// The GObject type or interface a struct name stands for (`GtkWidget`), else 0. Only
/// asked with an instance at hand, so the type is registered.
fn pointee_gtype(st: &State, name: &str) -> GType {
    if let Some(&gtype) = st.platform.gobjects.pointees.borrow().get(name) {
        return gtype;
    }
    let bare = name.strip_prefix('_').unwrap_or(name);
    let gtype = CString::new(bare).map_or(0, |c| gobj::type_from_name(&c));
    let gtype = match gobj::fundamental(gtype) {
        gobj::G_TYPE_OBJECT | gobj::G_TYPE_INTERFACE => gtype,
        _ => 0,
    };
    st.platform.gobjects.pointees.borrow_mut().insert(name.to_owned(), gtype);
    gtype
}

/// A `Struct *` value: the JS object of the GObject when the struct is a GObject type.
pub fn read_pointer<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    ty: &Type,
    address: usize,
) -> Option<v8::Local<'s, v8::Object>> {
    let name = pointee(ty)?;
    if pointee_gtype(st, name) == 0 {
        return None;
    }
    wrap(scope, st, address, false)
}

/// The JS object of the GObject at `address`: the instance of its JS class, or an
/// interop.Pointer with its native class's prototype, one per GObject while JS holds it.
/// `owned`: the caller's reference passes to the JS object. `None` when it isn't a GObject.
pub fn wrap<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    address: usize,
    owned: bool,
) -> Option<v8::Local<'s, v8::Object>> {
    let release = |owned: bool| {
        if owned {
            unsafe { gobj::g_object_unref(address as _) };
        }
    };
    if let Some(o) = live(scope, st, address) {
        release(owned);
        return Some(o);
    }
    let template = match wrapper(scope, st, gobj::instance_type(address)) {
        Some(Ok(t)) => t,
        Some(Err(())) => {
            let o = instance(scope, st, address, false);
            release(owned);
            return o;
        }
        None => return None,
    };
    let object = handles::clone(scope, template)?;
    handles::set_address(object, address);
    // without ownership annotations, take a reference of our own: a floating one (a new
    // widget) becomes it, a borrowed object stays referenced by whoever else holds it
    let floating = unsafe { gobj::g_object_is_floating(address as _) } != 0;
    if floating {
        unsafe { gobj::g_object_ref_sink(address as _) };
    }
    track(scope, st, address, object, native_def(st), owned || floating);
    release(owned || floating);
    Some(object)
}

/// How instances of `gtype` read in JS: `Ok(template)` for native classes, `Err` for JS
/// classes of this runtime, `None` for types that aren't GObjects.
fn wrapper<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    gtype: GType,
) -> Option<Result<v8::Local<'s, v8::Object>, ()>> {
    let made = |scope: &mut v8::PinScope<'s, '_>, w: &Wrapper| match w {
        Wrapper::NotObject => None,
        Wrapper::JsClass => Some(Err(())),
        Wrapper::Native(t) => Some(Ok(v8::Local::new(scope, t))),
    };
    if let Some(w) = st.platform.gobjects.wrappers.borrow().get(&gtype) {
        return made(scope, w);
    }
    let ours = host(st) as *const Host as *const u8;
    let mut js = false;
    let mut t = gtype;
    while t != 0 && !js {
        js = gobj::class_def(t).is_some_and(|d| std::ptr::eq(d.host as *const dyn gobj::Host as *const u8, ours));
        t = gobj::type_parent(t);
    }
    let w = if !gobj::is_a(gtype, gobj::G_TYPE_OBJECT) {
        Wrapper::NotObject
    } else if js {
        Wrapper::JsClass
    } else {
        let proto = class_proto(scope, st, gtype)?;
        let template = interop::new_pointer(scope, st, 0, None);
        template.set_prototype(scope, proto.into());
        Wrapper::Native(v8::Global::new(scope, template))
    };
    let result = made(scope, &w);
    st.platform.gobjects.wrappers.borrow_mut().insert(gtype, w);
    result
}

/// The prototype of a native class's instances: its struct constructor's (`GtkLabel.prototype`)
/// when the metadata has one, inheriting the parent class's, and interop.Pointer's at the root.
pub fn class_proto<'s>(scope: &mut v8::PinScope<'s, '_>, st: &State, gtype: GType) -> Option<v8::Local<'s, v8::Object>> {
    if let Some(p) = st.platform.gobjects.protos.borrow().get(&gtype) {
        return Some(v8::Local::new(scope, p));
    }
    let parent = match gobj::type_parent(gtype) {
        0 => interop::new_pointer(scope, st, 0, None).get_prototype(scope)?.to_object(scope)?,
        p => class_proto(scope, st, p)?,
    };
    let proto = constructor_proto(scope, st, gtype).unwrap_or_else(|| v8::Object::new(scope));
    let object_proto = v8::Object::new(scope).get_prototype(scope)?;
    if proto.get_prototype(scope).is_some_and(|p| p == object_proto) {
        proto.set_prototype(scope, parent.into());
    }
    st.platform.gobjects.protos.borrow_mut().insert(gtype, v8::Global::new(scope, proto));
    let id = v8::Number::new(scope, gtype as f64);
    let _ = hook(scope, "populate", &[proto.into(), id.into()]);
    Some(proto)
}

fn constructor_proto<'s>(scope: &mut v8::PinScope<'s, '_>, st: &State, gtype: GType) -> Option<v8::Local<'s, v8::Object>> {
    let name = gobj::type_name(gtype).to_str().ok()?;
    let global = scope.get_current_context().global(scope);
    for name in [name.to_owned(), format!("_{name}")] {
        let key = v8::String::new(scope, &name)?;
        let Some(ctor) = global.get(scope, key.into()).filter(|v| v.is_function()) else {
            continue;
        };
        if !matches!(interop::type_from_value(scope, st, ctor), Some(Type::Struct(_))) {
            continue;
        }
        let key = v8::String::new(scope, "prototype")?;
        return ctor.to_object(scope)?.get(scope, key.into())?.to_object(scope);
    }
    None
}

/// The GType of the struct `name`, registering it through its `*_get_type` function; 0
/// for structs that aren't GTypes.
fn gtype_named(scope: &mut v8::PinScope<'_, '_>, st: &State, name: &str) -> GType {
    if let Some(&gtype) = st.platform.gobjects.named.borrow().get(name) {
        return gtype;
    }
    let bare = name.strip_prefix('_').unwrap_or(name);
    let mut gtype = CString::new(bare).map_or(0, |c| gobj::type_from_name(&c));
    if gtype == 0 {
        if let Some(n) = v8::String::new(scope, bare) {
            if let Ok(Some(v)) = hook(scope, "gtype", &[n.into()]) {
                gtype = gtype_of(scope, v);
            }
        }
    }
    st.platform.gobjects.named.borrow_mut().insert(name.to_owned(), gtype);
    gtype
}

/// `new GtkLabel(props)`: a new instance of a native GObject class (`Ok(None)` for other
/// structs).
fn construct_native<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    ty: &Type,
    props: v8::Local<'s, v8::Value>,
) -> Result<Option<v8::Local<'s, v8::Value>>, String> {
    let Type::Struct(name) = ty else { return Ok(None) };
    let gtype = gtype_named(scope, st, name);
    if gtype == 0 || !gobj::is_a(gtype, gobj::G_TYPE_OBJECT) {
        return Ok(None);
    }
    if gobj::is_abstract(gtype) {
        return Err(format!("{name} is abstract: extend it, or create one with a C constructor"));
    }
    let address = create(scope, st, gtype, props)?;
    if address == 0 {
        return Err(format!("failed to create a {name}"));
    }
    let owned = gobj::new_is_owned(gtype, address);
    wrap(scope, st, address, owned).map(|o| Some(o.into())).ok_or_else(|| format!("failed to create a {name}"))
}

fn tag<'s>(scope: &mut v8::PinScope<'s, '_>, o: v8::Local<'s, v8::Object>) -> Option<u32> {
    let key = class_key(scope);
    let v = o.get_private(scope, key)?;
    if v.is_undefined() {
        return None;
    }
    v.uint32_value(scope)
}

/// The JS object of a GObject created by a JS class (made when needed), else None.
pub fn instance<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    address: usize,
    dispose: bool,
) -> Option<v8::Local<'s, v8::Object>> {
    if let Some(o) = live(scope, st, address) {
        return Some(o);
    }
    let def = gobj::instance_class(address)?;
    if !std::ptr::eq(def.host as *const dyn gobj::Host as *const u8, host(st) as *const Host as *const u8) {
        return None;
    }
    let object = bare(scope, st, def.class, address)?;
    if dispose || st.platform.gobjects.disposing.borrow().contains(&address) {
        return Some(object);
    }
    let gtype = gobj::instance_type(address);
    {
        let mut frames = st.platform.gobjects.constructing.borrow_mut();
        if let Some(frame) = frames.last_mut().filter(|f| f.0 == gtype && f.1.is_none()) {
            frame.1 = Some(v8::Global::new(scope, object));
            drop(frames);
            track(scope, st, address, object, def, false);
            return Some(object);
        }
    }
    // created by native code (GtkBuilder, g_object_new): run the class's constructor
    track(scope, st, address, object, def, false);
    let cls = v8::Local::new(scope, &st.platform.gobjects.classes.borrow()[def.class as usize].cls);
    st.platform.gobjects.adopting.borrow_mut().push(v8::Global::new(scope, object));
    v8::tc_scope!(let tc, scope);
    let options: Option<v8::Local<v8::Value>> = initializer(tc, st).map(|i| v8::Local::new(tc, &i.native).into());
    if cls.new_instance(tc, options.as_slice()).is_none() {
        if let Some(exception) = tc.exception() {
            let message = tc.message();
            report_exception(tc, exception, message);
            st.uncaught.set(st.uncaught.get() + 1);
        }
    }
    let mut adopting = st.platform.gobjects.adopting.borrow_mut();
    if let Some(i) = adopting.iter().position(|g| v8::Local::new(tc, g) == object) {
        adopting.remove(i);
    }
    Some(object)
}

/// Handle slot of the JS object of a GObject, for returns without a scope.
#[inline]
pub fn live_slot(st: &State, address: usize) -> Option<*const v8::Object> {
    let instances = st.platform.gobjects.instances.borrow();
    let entry = instances.get(&address)?;
    let slot = match &entry.strong {
        // SAFETY: the Global belongs to this isolate
        Some(g) => unsafe { v8::Handle::get_unchecked(g) as *const v8::Object },
        None => entry.weak.slot.get() as *const v8::Object,
    };
    (!slot.is_null()).then_some(slot)
}

fn live<'s>(scope: &mut v8::PinScope<'s, '_>, st: &State, address: usize) -> Option<v8::Local<'s, v8::Object>> {
    let instances = st.platform.gobjects.instances.borrow();
    let entry = instances.get(&address)?;
    match &entry.strong {
        Some(g) => Some(v8::Local::new(scope, g)),
        None => entry.weak.get().map(|o| v8::Local::new(scope, o)),
    }
}

fn bare<'s>(scope: &mut v8::PinScope<'s, '_>, st: &State, class: u32, address: usize) -> Option<v8::Local<'s, v8::Object>> {
    let template = st.platform.gobjects.classes.borrow()[class as usize].template.as_ref().map(|t| v8::Local::new(scope, t));
    if let Some(object) = template.and_then(|t| handles::clone(scope, t)) {
        handles::set_address(object, address);
        return Some(object);
    }
    let (base, proto) = {
        let classes = st.platform.gobjects.classes.borrow();
        let c = &classes[class as usize];
        (c.base.clone(), v8::Local::new(scope, &c.proto))
    };
    let object = structs::view(scope, st, &base, address, None).ok()?.to_object(scope)?;
    object.set_prototype(scope, proto.into());
    Some(object)
}

/// `release`: the caller drops a reference right after, leaving the toggle reference.
fn track<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    address: usize,
    object: v8::Local<'s, v8::Object>,
    def: &'static ClassDef,
    release: bool,
) {
    let isolate = unsafe { &mut *st.isolate.get() };
    let weak = WeakCell::new(isolate, object, address);
    let tracked = st.platform.gobjects.instances.borrow().contains_key(&address);
    // strong while others reference it too; the toggle notification would drop a
    // handle made for an object only JS will reference
    let refs = gobj::ref_count(address) + !tracked as u32 - release as u32;
    let strong = (refs > 1).then(|| v8::Global::new(scope, object));
    let previous = st.platform.gobjects.instances.borrow_mut().insert(address, Entry { weak, strong, def });
    if previous.is_none() {
        let data = def as *const ClassDef as *mut std::ffi::c_void;
        unsafe { gobj::g_object_add_toggle_ref(address as _, gobj::toggle_notify, data) };
    }
}

/// The runtime goes: its classes stop calling into it, and its JS objects let go.
pub fn shutdown(st: &State) {
    if let Some(host) = st.platform.gobjects.host.get() {
        host.alive.store(false, std::sync::atomic::Ordering::Release);
    }
    let gobjects = &st.platform.gobjects;
    // the process outlives a worker, and so do GTypes and objects shared with other threads
    let worker = st.parent.borrow().is_some();
    if worker {
        gobj::restore_vfuncs(gobjects.classes.borrow().iter().map(|c| c.def));
        for (closure, instance) in std::mem::take(&mut *gobjects.connected.borrow_mut()) {
            gobj::disconnect_data(instance, closure);
        }
        // JS run by a destructor would find objects released before it
        st.stop_callbacks();
    }
    // taken out first: releasing an object can run code that looks instances up
    let instances = std::mem::take(&mut *gobjects.instances.borrow_mut());
    signals::reset_weak_handlers(st);
    COLLECTED.with(|c| c.borrow_mut().clear());
    for (address, entry) in instances {
        let data = entry.def as *const ClassDef as *mut std::ffi::c_void;
        drop(entry);
        if worker {
            unsafe { gobj::g_object_remove_toggle_ref(address as _, gobj::toggle_notify, data) };
        }
    }
}

pub fn enter_dispose(st: &State, address: usize) {
    st.platform.gobjects.disposing.borrow_mut().push(address);
}

pub fn leave_dispose(st: &State, address: usize) {
    let mut disposing = st.platform.gobjects.disposing.borrow_mut();
    if let Some(i) = disposing.iter().rposition(|&a| a == address) {
        disposing.remove(i);
    }
}

/// Drops the toggle references of collected JS objects (from the event loop: it can
/// finalize the GObject, calling into JS).
pub fn drain(st: &State) {
    loop {
        let collected = COLLECTED.with(|c| std::mem::take(&mut *c.borrow_mut()));
        if collected.is_empty() {
            return;
        }
        for cell in collected {
            let address = cell.address;
            let entry = {
                let mut instances = st.platform.gobjects.instances.borrow_mut();
                // a newer JS object may have replaced the collected one
                match instances.get(&address) {
                    Some(e) if Rc::ptr_eq(&e.weak, &cell) && e.strong.is_none() => instances.remove(&address),
                    _ => None,
                }
            };
            if let Some(entry) = entry {
                let data = entry.def as *const ClassDef as *mut std::ffi::c_void;
                drop(entry);
                unsafe { gobj::g_object_remove_toggle_ref(address as _, gobj::toggle_notify, data) };
            }
        }
    }
}

/// `new X()` / `super()` of a JS GObject class `target`: `Ok(None)` when it isn't one.
fn construct_subclass<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    target: v8::Local<'s, v8::Object>,
    props: v8::Local<'s, v8::Value>,
) -> Result<Option<v8::Local<'s, v8::Value>>, String> {
    let class = match tag(scope, target) {
        Some(c) => c,
        None => {
            // first construction: gobject.js describes the class and registers it
            match hook(scope, "register", &[target.into()]) {
                Ok(Some(v)) if v.is_true() => {}
                Ok(_) => return Ok(None),
                Err(()) => return Err(String::new()),
            }
            tag(scope, target).ok_or("the class wasn't registered")?
        }
    };
    let (gtype, def, proto) = {
        let classes = st.platform.gobjects.classes.borrow();
        let c = &classes[class as usize];
        (c.gtype, c.def, v8::Local::new(scope, &c.proto))
    };
    // the class's constructor, running for a GObject native code created
    let adopted = st.platform.gobjects.adopting.borrow().last().map(|g| v8::Local::new(scope, g));
    if let Some(adopted) = adopted {
        if adopted.get_prototype(scope).is_some_and(|p| p == proto) {
            st.platform.gobjects.adopting.borrow_mut().pop();
            return Ok(Some(adopted.into()));
        }
    }
    st.platform.gobjects.constructing.borrow_mut().push((gtype, None));
    let created = create(scope, st, gtype, props);
    let frame = st.platform.gobjects.constructing.borrow_mut().pop();
    let address = created?;
    let object = match frame.and_then(|f| f.1) {
        Some(g) => v8::Local::new(scope, &g),
        None => {
            let object = bare(scope, st, class, address).ok_or("failed to create the JS object")?;
            track(scope, st, address, object, def, false);
            object
        }
    };
    if gobj::new_is_owned(gtype, address) {
        unsafe {
            if gobj::g_object_is_floating(address as _) != 0 {
                gobj::g_object_ref_sink(address as _);
            }
            // the toggle reference keeps it alive from here
            gobj::g_object_unref(address as _);
        }
    }
    Ok(Some(object.into()))
}

fn is_plain_object<'s>(scope: &mut v8::PinScope<'s, '_>, v: v8::Local<'s, v8::Value>) -> Option<v8::Local<'s, v8::Object>> {
    if !v.is_object() || v.is_function() || v.is_array() || handles::of(v).is_some() {
        return None;
    }
    let o = v.to_object(scope)?;
    let proto = o.get_prototype(scope)?;
    let object_proto = v8::Object::new(scope).get_prototype(scope)?;
    (proto.is_null() || proto == object_proto).then_some(o)
}

/// A GObject of `gtype` with the construct properties in `props`: its `[initializer.args]` when it
/// has one (rfcs#56), else its own string keys.
fn create<'s>(scope: &mut v8::PinScope<'s, '_>, st: &State, gtype: GType, props: v8::Local<'s, v8::Value>) -> Result<usize, String> {
    let mut props = is_plain_object(scope, props);
    if let (Some(o), Some(i)) = (props, initializer(scope, st)) {
        let key = v8::Local::new(scope, &i.args);
        if o.has_own_property(scope, key.into()).unwrap_or(false) {
            let args = o.get(scope, key.into()).unwrap_or_else(|| v8::undefined(scope).into());
            props = is_plain_object(scope, args);
        }
    }
    let Some(props) = props else {
        return Ok(gobj::new_object(gtype, &[], &Values(Vec::new())));
    };
    let keys = props
        .get_own_property_names(scope, Default::default())
        .ok_or("failed to read the properties")?;
    let mut names = Vec::with_capacity(keys.length() as usize);
    let mut types = Vec::with_capacity(names.capacity());
    let mut items = Vec::with_capacity(names.capacity());
    for i in 0..keys.length() {
        let key = keys.get_index(scope, i).ok_or("failed to read the properties")?;
        let name = key.to_rust_string_lossy(scope);
        let canonical = CString::new(gobj::canonical_name(&name)).map_err(|e| e.to_string())?;
        let pspec = gobj::find_property(gtype, &canonical).ok_or_else(|| format!("the class has no property '{name}'"))?;
        types.push(gobj::param_value_type(pspec));
        names.push(canonical);
        items.push(props.get(scope, key).ok_or("failed to read the properties")?);
    }
    let mut values = Values::with_types(&types);
    for (value, item) in values.0.iter_mut().zip(items) {
        unsafe { set_value(scope, value, item)? };
    }
    Ok(gobj::new_object(gtype, &names, &values))
}

/// Sets an initialized GValue from a JS value.
///
/// # Safety
/// `value` is an initialized GValue.
pub unsafe fn set_value<'s>(scope: &mut v8::PinScope<'s, '_>, value: *mut GValue, v: v8::Local<'s, v8::Value>) -> Result<(), String> {
    let gtype = unsafe { (*value).g_type };
    let want = gobj::want(gtype).ok_or_else(|| format!("values of GType {gtype} are not supported"))?;
    let text;
    let input = match want {
        Want::Bool => In::Bool(v.boolean_value(scope)),
        Want::Number => In::Number(v.number_value(scope).unwrap_or(0.0)),
        Want::Int64 | Want::UInt64 => match v8::Local::<v8::BigInt>::try_from(v) {
            Ok(b) if matches!(want, Want::UInt64) => In::BigUint(b.u64_value().0),
            Ok(b) => In::BigInt(b.i64_value().0),
            Err(_) => In::Number(v.number_value(scope).unwrap_or(0.0)),
        },
        Want::Str => {
            if v.is_null_or_undefined() {
                In::Str(None)
            } else {
                text = CString::new(v.to_rust_string_lossy(scope).replace('\0', "")).unwrap();
                In::Str(Some(&text))
            }
        }
        Want::Address => In::Address(address_of(scope, v)?),
    };
    unsafe { gobj::write(value, input) }
}

fn address_of<'s>(scope: &mut v8::PinScope<'s, '_>, v: v8::Local<'s, v8::Value>) -> Result<usize, String> {
    if v.is_null_or_undefined() {
        return Ok(0);
    }
    match handles::of(v) {
        Some((o, Kind::Pointer | Kind::Struct)) => Ok(handles::address(o)),
        Some((_, Kind::Reference)) => interop::reference_storage(scope, v).ok_or_else(|| "an empty Reference".into()),
        None => Err("expected a GObject, Pointer or null".into()),
    }
}

pub fn to_js<'s>(scope: &mut v8::PinScope<'s, '_>, st: &State, v: Val) -> v8::Local<'s, v8::Value> {
    match v {
        Val::None => v8::undefined(scope).into(),
        Val::Bool(b) => v8::Boolean::new(scope, b).into(),
        Val::I64(n) => marshal::number_or_bigint(scope, n),
        Val::U64(n) if n <= (1u64 << 53) => v8::Number::new(scope, n as f64).into(),
        Val::U64(n) => v8::BigInt::new_from_u64(scope, n).into(),
        Val::F64(n) => v8::Number::new(scope, n).into(),
        Val::Str(None) | Val::Object(0) | Val::Pointer(0) => v8::null(scope).into(),
        Val::Str(Some(s)) => v8::String::new(scope, &s.to_string_lossy()).map_or_else(|| v8::null(scope).into(), Into::into),
        Val::Object(a) => match wrap(scope, st, a, false) {
            Some(o) => o.into(),
            None => interop::new_pointer(scope, st, a, None).into(),
        },
        Val::Pointer(a) => interop::new_pointer(scope, st, a, None).into(),
    }
}

/// A signal argument as handlers have always had it: gbooleans as the C int they are,
/// values of fundamental types GLib doesn't know (GdkEvent) as Pointers.
///
/// # Safety
/// `value` is an initialized GValue.
pub unsafe fn signal_arg<'s>(scope: &mut v8::PinScope<'s, '_>, st: &State, value: *const GValue) -> v8::Local<'s, v8::Value> {
    match unsafe { gobj::read(value) } {
        Val::Bool(b) => v8::Integer::new(scope, b as i32).into(),
        Val::None if unsafe { (*value).g_type } != 0 => to_js(scope, st, Val::Pointer(unsafe { (*value).data[0] } as usize)),
        v => to_js(scope, st, v),
    }
}

fn str_arg<'s>(scope: &mut v8::PinScope<'s, '_>, o: v8::Local<'s, v8::Object>, key: &str) -> Option<v8::Local<'s, v8::Value>> {
    let k = v8::String::new(scope, key)?;
    o.get(scope, k.into())
}

fn gtype_of<'s>(scope: &mut v8::PinScope<'s, '_>, v: v8::Local<'s, v8::Value>) -> GType {
    match v8::Local::<v8::BigInt>::try_from(v) {
        Ok(b) => b.u64_value().0 as GType,
        Err(_) => v.number_value(scope).unwrap_or(0.0) as GType,
    }
}

fn array<'s>(scope: &mut v8::PinScope<'s, '_>, v: Option<v8::Local<'s, v8::Value>>) -> Vec<v8::Local<'s, v8::Value>> {
    let Some(a) = v.and_then(|v| v8::Local::<v8::Array>::try_from(v).ok()) else {
        return Vec::new();
    };
    (0..a.length()).filter_map(|i| a.get_index(scope, i)).collect()
}

/// Vtable slots for `[[method, structConstructor, field], ...]`: C functions calling
/// the instance's method.
fn slots<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    proto: v8::Local<'s, v8::Object>,
    list: Vec<v8::Local<'s, v8::Value>>,
) -> Result<Vec<gobj::Slot>, String> {
    let mut out = Vec::new();
    for item in list {
        let item = array(scope, Some(item));
        let [method, record, field] = [item.first(), item.get(1), item.get(2)].map(|v| v.copied());
        let (Some(method), Some(record), Some(field)) = (method, record, field) else {
            return Err("invalid vtable slot".into());
        };
        let ty = interop::type_from_value(scope, st, record).ok_or("not a struct constructor")?;
        let layout = st.record(&ty)?;
        let field = field.to_rust_string_lossy(scope);
        let f = layout.fields.iter().find(|f| f.name == field).ok_or_else(|| format!("no field {field}"))?;
        let Type::FunctionPointer(sig) = &f.ty else {
            return Err(format!("{field} is not a function pointer"));
        };
        let name = method.to_rust_string_lossy(scope);
        let function = proto
            .get(scope, method)
            .and_then(|f| v8::Local::<v8::Function>::try_from(f).ok())
            .ok_or_else(|| format!("{name} is not a method"))?;
        let code = signals::method_closure(scope, st, function, sig, name == "dispose")?;
        out.push(gobj::Slot { offset: f.offset, code });
    }
    Ok(out)
}

/// `natives.gobjectRegister(cls, description)`: registers the GType of a JS class.
fn register<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let st = state(scope);
    match register_class(scope, &st, args.get(0), args.get(1)) {
        Ok(gtype) => rv.set(v8::Number::new(scope, gtype as f64).into()),
        Err(e) => throw_error(scope, &e),
    }
}

fn register_class<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    cls: v8::Local<'s, v8::Value>,
    desc: v8::Local<'s, v8::Value>,
) -> Result<GType, String> {
    let cls = v8::Local::<v8::Function>::try_from(cls).map_err(|_| "expected a class")?;
    let desc = desc.to_object(scope).ok_or("expected a class description")?;
    let parent = str_arg(scope, desc, "parent").map(|v| gtype_of(scope, v)).unwrap_or(0);
    let name = str_arg(scope, desc, "name").map(|v| v.to_rust_string_lossy(scope)).unwrap_or_default();
    let base = str_arg(scope, desc, "base").ok_or("no base")?;
    let base = interop::type_from_value(scope, st, base).ok_or("the base isn't a struct constructor")?;
    let root = str_arg(scope, desc, "root").is_some_and(|v| v.is_true());
    if root {
        class_proto(scope, st, parent).ok_or("the parent class has no prototype")?;
    }
    let class = st.platform.gobjects.classes.borrow().len() as u32;
    let key = v8::String::new(scope, "prototype").unwrap();
    let proto = cls.get(scope, key.into()).and_then(|p| p.to_object(scope)).ok_or("the class has no prototype")?;
    let mut def = ClassDef::new(host(st), class, root);
    let list = str_arg(scope, desc, "vfuncs");
    let list = array(scope, list);
    def.vfuncs = slots(scope, st, proto, list)?;
    let list = str_arg(scope, desc, "interfaces");
    for iface in array(scope, list) {
        let item = array(scope, Some(iface));
        let gtype = item.first().map(|v| gtype_of(scope, *v)).unwrap_or(0);
        let list = array(scope, item.get(1).copied());
        def.interfaces.push(gobj::Interface { gtype, slots: slots(scope, st, proto, list)? });
    }
    let mut props = Vec::new();
    let list = str_arg(scope, desc, "properties");
    for p in array(scope, list) {
        let item = array(scope, Some(p));
        let get = |i: usize| item.get(i).copied();
        let (Some(key), Some(slot)) = (get(0), get(1)) else {
            return Err("invalid property".into());
        };
        let custom = get(2).is_some_and(|v| v.is_true());
        let pspec = get(3).and_then(|v| handles::is(v, Kind::Pointer)).map(handles::address);
        def.properties.push(match pspec {
            Some(pspec) => gobj::Property::Install(pspec),
            None => {
                let name = get(4).map(|v| v.to_rust_string_lossy(scope)).unwrap_or_default();
                gobj::Property::Override(CString::new(name).map_err(|e| e.to_string())?)
            }
        });
        props.push(Prop { key: v8::Global::new(scope, key), slot: v8::Global::new(scope, slot), custom });
    }
    let list = str_arg(scope, desc, "signals");
    for s in array(scope, list) {
        let item = array(scope, Some(s));
        let name = item.first().map(|v| v.to_rust_string_lossy(scope)).unwrap_or_default();
        let flags = item.get(1).and_then(|v| v.uint32_value(scope)).unwrap_or(2);
        let return_type = item.get(2).map(|v| gtype_of(scope, *v)).unwrap_or(gobj::G_TYPE_NONE);
        let params = array(scope, item.get(3).copied()).into_iter().map(|v| gtype_of(scope, v)).collect();
        def.signals.push(gobj::Signal { name: CString::new(name).map_err(|e| e.to_string())?, flags, return_type, params });
    }
    let cname = CString::new(name.clone()).map_err(|e| e.to_string())?;
    let gtype = gobj::register(parent, &cname, def)?;
    let def = gobj::class_def(gtype).ok_or("registration failed")?;
    let template = structs::view(scope, st, &base, 0, None)
        .ok()
        .and_then(|v| v.to_object(scope))
        .filter(|o| o.set_prototype(scope, proto.into()) == Some(true))
        .and_then(|o| handles::clone(scope, o).map(|_| o))
        .map(|o| v8::Global::new(scope, o));
    st.platform.gobjects.classes.borrow_mut().push(Class {
        cls: v8::Global::new(scope, cls),
        proto: v8::Global::new(scope, proto),
        template,
        base,
        gtype,
        def,
        props,
    });
    let key = class_key(scope);
    let index = v8::Integer::new_from_unsigned(scope, class);
    cls.set_private(scope, key, index.into());
    Ok(gtype)
}

/// `natives.gobjectEmit(instance, signal, ...args)`: emits with the signal's GValue types.
fn emit<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let st = state(scope);
    match emit_signal(scope, &st, &args) {
        Ok(v) => rv.set(v),
        Err(e) => throw_error(scope, &e),
    }
}

fn emit_signal<'s>(scope: &mut v8::PinScope<'s, '_>, st: &State, args: &Args<'s>) -> Result<v8::Local<'s, v8::Value>, String> {
    let address = address_of(scope, args.get(0))?;
    if address == 0 {
        return Err("emit needs an instance".into());
    }
    let gtype = gobj::instance_type(address);
    let name = args.get(1).to_rust_string_lossy(scope);
    let key = (gtype, name);
    let cached = st.platform.gobjects.signals.borrow().get(&key).cloned();
    let signal = match cached {
        Some(s) => s,
        None => {
            let c = CString::new(key.1.clone()).map_err(|e| e.to_string())?;
            let s = Rc::new(gobj::signal_info(gtype, &c).ok_or_else(|| format!("unknown signal '{}'", key.1))?);
            st.platform.gobjects.signals.borrow_mut().insert(key, s.clone());
            s
        }
    };
    let mut types = Vec::with_capacity(signal.params.len() + 1);
    types.push(gtype);
    types.extend_from_slice(&signal.params);
    let mut values = Values::with_types(&types);
    unsafe { gobj::write(&mut values.0[0], In::Address(address))? };
    for (i, value) in values.0[1..].iter_mut().enumerate() {
        unsafe { set_value(scope, value, args.get(i as i32 + 2))? };
    }
    if signal.return_type == gobj::G_TYPE_NONE {
        gobj::emit(&values.0, &signal, None);
        return Ok(v8::undefined(scope).into());
    }
    let mut ret = Values::with_types(&[signal.return_type]);
    gobj::emit(&values.0, &signal, Some(&mut ret.0[0]));
    Ok(unsafe { to_js(scope, st, gobj::read(&ret.0[0])) })
}

/// `natives.gobjectSlot(structConstructor, field)`: the field is a function pointer.
fn is_slot<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let st = state(scope);
    let field = args.get(1).to_rust_string_lossy(scope);
    let slot = interop::type_from_value(scope, &st, args.get(0))
        .and_then(|ty| st.record(&ty).ok())
        .is_some_and(|r| r.fields.iter().any(|f| f.name == field && matches!(f.ty, Type::FunctionPointer(_))));
    rv.set(v8::Boolean::new(scope, slot).into());
}

struct HandlerNotify {
    host: &'static Host,
    closure: usize,
    /// the GObject whose JS object holds the handler, else 0
    instance: usize,
}

/// GClosure finalize notifier of a signal handler: disconnected, or its instance finalized.
unsafe extern "C" fn handler_finalized(data: *mut std::ffi::c_void, _closure: *mut std::ffi::c_void) {
    let notify = unsafe { Box::from_raw(data as *mut HandlerNotify) };
    let HandlerNotify { host, closure, instance } = *notify;
    host.run(move |scope, st| {
        if let Some(handlers) = live(scope, st, instance).and_then(|o| handlers(scope, o, false)) {
            let key = v8::Number::new(scope, closure as f64);
            handlers.delete(scope, key.into());
        }
        st.platform.gobjects.connected.borrow_mut().remove(&closure);
        signals::release_handler(st, closure);
    });
}

fn handlers<'s>(scope: &mut v8::PinScope<'s, '_>, object: v8::Local<'s, v8::Object>, create: bool) -> Option<v8::Local<'s, v8::Map>> {
    let key = handlers_key(scope);
    if let Some(map) = object.get_private(scope, key).and_then(|v| v8::Local::<v8::Map>::try_from(v).ok()) {
        return Some(map);
    }
    create.then(|| {
        let map = v8::Map::new(scope);
        object.set_private(scope, key, map.into());
        map
    })
}

/// `natives.gobjectConnect(instance, detailedSignal, handler, data, after)`: the handler id.
fn connect<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let st = state(scope);
    let instance = match address_of(scope, args.get(0)) {
        Ok(a) if a != 0 => a,
        _ => return throw_error(scope, "expected a GObject"),
    };
    let Ok(function) = v8::Local::<v8::Function>::try_from(args.get(2)) else {
        return throw_error(scope, "expected a function");
    };
    let detailed = args.get(1).to_rust_string_lossy(scope);
    let signal = CString::new(detailed.as_str()).ok().and_then(|name| gobj::parse_signal(gobj::instance_type(instance), &name));
    let Some(signal) = signal else {
        let name = detailed.split("::").next().unwrap_or_default();
        return throw_error(scope, &format!("unknown signal '{name}'"));
    };
    let user_data = match address_of(scope, args.get(3)) {
        Ok(a) => a,
        Err(e) => return throw_error(scope, &e),
    };
    let after = args.get(4).boolean_value(scope);
    // the instance's JS object holds the handler, as GLib's closure would hold a C one:
    // a handler capturing its own instance is then collected along with it
    let owner = wrap(scope, &st, instance, false);
    let closure = signals::marshal_handler(scope, &st, function, user_data, owner.is_some());
    if let Some(map) = owner.and_then(|o| handlers(scope, o, true)) {
        let key = v8::Number::new(scope, closure as f64);
        map.set(scope, key.into(), function.into());
    }
    let instance_ref = if owner.is_some() { instance } else { 0 };
    let notify = Box::into_raw(Box::new(HandlerNotify { host: host(&st), closure, instance: instance_ref }));
    st.platform.gobjects.connected.borrow_mut().insert(closure, instance);
    let id = gobj::connect_closure(instance, signal, signals::handler_marshal, closure, handler_finalized, notify as usize, after);
    rv.set(v8::Number::new(scope, id as f64).into());
}

/// `natives.gobjectMethods(typeName)`: [[method, function], ...]
fn methods<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let st = state(scope);
    let name = args.get(0).to_rust_string_lossy(scope);
    let list = gobj::function_prefix(&st.meta, &name).map(|p| gobj::methods(&st, &p, &name)).unwrap_or_default();
    let items: Vec<v8::Local<v8::Value>> = list
        .iter()
        .map(|m| {
            let name = v8::String::new(scope, &m.name).unwrap().into();
            let function = v8::String::new(scope, &m.function).unwrap().into();
            v8::Array::new_with_elements(scope, &[name, function]).into()
        })
        .collect();
    rv.set(v8::Array::new_with_elements(scope, &items).into());
}

/// `natives.gobjectMethod(functionName, boolean)`: the C function as a method, its receiver
/// the first argument (`boolean`: its int result is a gboolean).
fn method<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let st = state(scope);
    let name = args.get(0).to_rust_string_lossy(scope);
    let boolean = args.get(1).is_true();
    match methods::method_function(scope, &st, &name, boolean) {
        Ok(Some(f)) => rv.set(f.into()),
        Ok(None) => rv.set_undefined(),
        Err(e) => throw_error(scope, &e),
    }
}

/// `natives.gobjectProperties(gtype)`: the properties the type installs, as
/// [camelCaseName, pspec, readable, writable, getter, setter, boolean].
fn properties<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let st = state(scope);
    let gtype = gtype_of(scope, args.get(0));
    let items: Vec<v8::Local<v8::Value>> = gobj::properties(&st, gtype)
        .into_iter()
        .map(|p| {
            let name = |n: &Option<String>| -> v8::Local<v8::Value> {
                match n {
                    Some(n) => v8::String::new(scope, n).unwrap().into(),
                    None => v8::null(scope).into(),
                }
            };
            let getter = name(&p.getter);
            let setter = name(&p.setter);
            let item = [
                v8::String::new(scope, &gobj::camel_name(&p.name)).unwrap().into(),
                interop::new_pointer(scope, &st, p.pspec, None).into(),
                v8::Boolean::new(scope, p.readable).into(),
                v8::Boolean::new(scope, p.writable).into(),
                getter,
                setter,
                v8::Boolean::new(scope, p.boolean).into(),
            ];
            v8::Array::new_with_elements(scope, &item).into()
        })
        .collect();
    rv.set(v8::Array::new_with_elements(scope, &items).into());
}

/// `natives.gobjectInterfaces(gtype)`: the interfaces it adds to its parent's.
fn interfaces<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let gtype = gtype_of(scope, args.get(0));
    let items: Vec<v8::Local<v8::Value>> =
        gobj::own_interfaces(gtype).into_iter().map(|t| v8::Number::new(scope, t as f64).into()).collect();
    rv.set(v8::Array::new_with_elements(scope, &items).into());
}

/// `natives.gobjectGet(object, pspec)`
fn get_prop<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let st = state(scope);
    let (Ok(object), Some(pspec)) = (address_of(scope, args.get(0)), handles::is(args.get(1), Kind::Pointer)) else {
        return throw_error(scope, "expected a GObject and a GParamSpec");
    };
    let value = gobj::read_property(object, handles::address(pspec));
    let v = unsafe { to_js(scope, &st, gobj::read(&value.0)) };
    rv.set(v);
}

/// `natives.gobjectSet(object, pspec, value)`
fn set_prop<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, _rv: Rv<'s>) {
    let (Ok(object), Some(pspec)) = (address_of(scope, args.get(0)), handles::is(args.get(1), Kind::Pointer)) else {
        return throw_error(scope, "expected a GObject and a GParamSpec");
    };
    let pspec = handles::address(pspec);
    let mut value = gobj::property_value(pspec);
    match unsafe { set_value(scope, &mut value.0[0], args.get(2)) } {
        Ok(()) => gobj::write_property(object, pspec, &value.0[0]),
        Err(e) => throw_error(scope, &e),
    }
}

/// `natives.gobjectFields(structConstructor)`: the prototype of the struct's views, with
/// its field accessors.
fn fields<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let st = state(scope);
    let proto = interop::type_from_value(scope, &st, args.get(0))
        .and_then(|ty| structs::view(scope, &st, &ty, 0, None).ok())
        .and_then(|v| v.to_object(scope))
        .and_then(|o| o.get_prototype(scope));
    match proto {
        Some(p) => rv.set(p),
        None => throw_error(scope, "expected a struct constructor"),
    }
}

/// `natives.gobjectPointerType()`: an interop type for `GObject *` values, read as their
/// JS objects.
fn pointer_type<'s>(scope: &mut v8::PinScope<'s, '_>, _args: Args<'s>, mut rv: Rv<'s>) {
    let st = state(scope);
    let descriptor = v8::Object::new(scope);
    let key = v8::String::new(scope, "name").unwrap();
    let name = v8::String::new(scope, "GObject*").unwrap();
    descriptor.set(scope, key.into(), name.into());
    interop::tag_type(scope, &st, descriptor, Type::Pointer(Box::new(Type::Struct("GObject".into()))));
    rv.set(descriptor.into());
}

pub fn install<'s>(scope: &mut v8::PinScope<'s, '_>, natives: v8::Local<'s, v8::Object>) {
    let f = v8::Function::new(scope, fields).unwrap();
    let k = v8::String::new(scope, "gobjectFields").unwrap();
    natives.set(scope, k.into(), f.into());
    let f = v8::Function::new(scope, pointer_type).unwrap();
    let k = v8::String::new(scope, "gobjectPointerType").unwrap();
    natives.set(scope, k.into(), f.into());
    for (name, f) in [
        ("gobjectMethods", v8::Function::new(scope, methods)),
        ("gobjectMethod", v8::Function::new(scope, method)),
        ("gobjectProperties", v8::Function::new(scope, properties)),
        ("gobjectInterfaces", v8::Function::new(scope, interfaces)),
        ("gobjectGet", v8::Function::new(scope, get_prop)),
        ("gobjectSet", v8::Function::new(scope, set_prop)),
        ("gobjectConnect", v8::Function::new(scope, connect)),
    ] {
        let k = v8::String::new(scope, name).unwrap();
        natives.set(scope, k.into(), f.unwrap().into());
    }
    let f = v8::Function::new(scope, is_slot).unwrap();
    let k = v8::String::new(scope, "gobjectSlot").unwrap();
    natives.set(scope, k.into(), f.into());
    let f = v8::Function::new(scope, register).unwrap();
    let k = v8::String::new(scope, "gobjectRegister").unwrap();
    natives.set(scope, k.into(), f.into());
    let f = v8::Function::new(scope, emit).unwrap();
    let k = v8::String::new(scope, "gobjectEmit").unwrap();
    natives.set(scope, k.into(), f.into());
}
