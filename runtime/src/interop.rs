//! The `interop` global: Pointer, Reference, types, alloc/free, sizeof...

use crate::ffi;
use crate::handles::{self, Kind};
use crate::marshal::{self, CallCx, Mem};
use crate::state::{state, State};
use crate::structs;
use crate::throw_error;
use nativescript_metadata::Type;
use std::ffi::{c_void, CStr};

/// V8 private symbols used to tag interop objects (invisible to JS).
pub mod keys {
    use nativescript_metadata::Type;
    use std::cell::{OnceCell, RefCell};
    use std::collections::HashMap;

    /// Private symbols, created once per isolate.
    #[derive(Default)]
    pub struct Keys {
        fixed: [OnceCell<v8::Global<v8::Private>>; 8],
        closures: RefCell<HashMap<Vec<Type>, v8::Global<v8::Private>>>,
        fields: RefCell<HashMap<String, v8::Global<v8::Private>>>,
    }

    fn key<'s>(scope: &v8::PinScope<'s, '_, ()>, name: &str) -> v8::Local<'s, v8::Private> {
        let name = v8::String::new(scope, name).unwrap();
        v8::Private::for_api(scope, Some(name))
    }

    fn keys<'a>(scope: &'a v8::PinScope<'_, '_, ()>) -> Option<&'a Keys> {
        scope
            .get_slot::<std::rc::Rc<crate::state::State>>()
            .map(|st| &st.keys)
    }

    fn fixed<'s>(
        scope: &v8::PinScope<'s, '_, ()>,
        index: usize,
        name: &str,
    ) -> v8::Local<'s, v8::Private> {
        let Some(cell) = keys(scope).map(|k| &k.fixed[index]) else {
            return key(scope, name);
        };
        if let Some(g) = cell.get() {
            return v8::Local::new(scope, g);
        }
        let k = key(scope, name);
        let _ = cell.set(v8::Global::new(scope, k));
        k
    }

    fn named<'s, K: std::hash::Hash + Eq + ?Sized + ToOwned>(
        scope: &v8::PinScope<'s, '_, ()>,
        map: impl Fn(&Keys) -> &RefCell<HashMap<K::Owned, v8::Global<v8::Private>>>,
        id: &K,
        name: impl FnOnce() -> String,
    ) -> v8::Local<'s, v8::Private>
    where
        K::Owned: std::hash::Hash + Eq + std::borrow::Borrow<K>,
    {
        let Some(map) = keys(scope).map(map) else {
            return key(scope, &name());
        };
        if let Some(g) = map.borrow().get(id) {
            return v8::Local::new(scope, g);
        }
        let k = key(scope, &name());
        map.borrow_mut()
            .insert(id.to_owned(), v8::Global::new(scope, k));
        k
    }

    /// Keeps memory backing a Pointer / Reference alive (ArrayBuffer)
    pub fn owner<'s>(scope: &v8::PinScope<'s, '_, ()>) -> v8::Local<'s, v8::Private> {
        fixed(scope, 0, "ns#owner")
    }
    /// Integer index into `State::types` (type descriptors, struct constructors, struct values)
    pub fn type_tag<'s>(scope: &v8::PinScope<'s, '_, ()>) -> v8::Local<'s, v8::Private> {
        fixed(scope, 1, "ns#type")
    }
    /// Value of a Reference that has no storage yet
    pub fn pending<'s>(scope: &v8::PinScope<'s, '_, ()>) -> v8::Local<'s, v8::Private> {
        fixed(scope, 2, "ns#pending")
    }
    /// Extra memory kept alive by a Reference (e.g. a C string it points to)
    pub fn keep<'s>(scope: &v8::PinScope<'s, '_, ()>) -> v8::Local<'s, v8::Private> {
        fixed(scope, 3, "ns#keep")
    }
    /// Memory for a string stored in a struct field
    pub fn keep_field<'s>(
        scope: &v8::PinScope<'s, '_, ()>,
        field: &str,
    ) -> v8::Local<'s, v8::Private> {
        named(scope, |k| &k.fields, field, || format!("ns#keep:{field}"))
    }
    /// BigInt address of a native function
    pub fn function_address<'s>(scope: &v8::PinScope<'s, '_, ()>) -> v8::Local<'s, v8::Private> {
        fixed(scope, 4, "ns#fnaddr")
    }
    /// Metadata offset of a C function wrapper
    pub fn function_meta<'s>(scope: &v8::PinScope<'s, '_, ()>) -> v8::Local<'s, v8::Private> {
        fixed(scope, 5, "ns#fnmeta")
    }
    /// Index of a JS GObject class in `State::gobjects`
    pub fn gobject_class<'s>(scope: &v8::PinScope<'s, '_, ()>) -> v8::Local<'s, v8::Private> {
        fixed(scope, 6, "ns#gclass")
    }
    /// Map of a GObject's JS object: closure data address to its signal handler
    pub fn handlers<'s>(scope: &v8::PinScope<'s, '_, ()>) -> v8::Local<'s, v8::Private> {
        fixed(scope, 7, "ns#handlers")
    }
    /// BigInt address of the closure state created for a JS function and signature
    pub fn closure<'s>(
        scope: &v8::PinScope<'s, '_, ()>,
        signature: &[Type],
    ) -> v8::Local<'s, v8::Private> {
        named(
            scope,
            |k| &k.closures,
            signature,
            || format!("ns#closure:{signature:?}"),
        )
    }
}

fn private_value<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    v: v8::Local<'s, v8::Value>,
    key: v8::Local<'s, v8::Private>,
) -> Option<v8::Local<'s, v8::Value>> {
    if !v.is_object() {
        return None;
    }
    let object = v8::Local::<v8::Object>::try_from(v).ok()?;
    let value = object.get_private(scope, key)?;
    (!value.is_undefined()).then_some(value)
}

fn bigint_usize(v: v8::Local<v8::Value>) -> Option<usize> {
    v8::Local::<v8::BigInt>::try_from(v)
        .ok()
        .map(|b| b.u64_value().0 as usize)
}

/// Address held by an `interop.Pointer`.
#[inline]
pub fn pointer_address<'s>(
    _scope: &mut v8::PinScope<'s, '_>,
    v: v8::Local<'s, v8::Value>,
) -> Option<usize> {
    handles::is(v, Kind::Pointer).map(handles::address)
}

pub fn new_pointer<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    address: usize,
    owner: Option<v8::Local<'s, v8::Value>>,
) -> v8::Local<'s, v8::Object> {
    let factory = if owner.is_some() { &st.owned_pointers } else { &st.pointers };
    factory
        .borrow()
        .as_ref()
        .expect("interop not installed")
        .make(scope, address, owner)
        .unwrap()
}

#[inline]
pub fn is_reference<'s>(_scope: &mut v8::PinScope<'s, '_>, v: v8::Local<'s, v8::Value>) -> bool {
    handles::is(v, Kind::Reference).is_some()
}

/// Storage address of a Reference, if it has storage.
#[inline]
pub fn reference_storage<'s>(
    _scope: &mut v8::PinScope<'s, '_>,
    v: v8::Local<'s, v8::Value>,
) -> Option<usize> {
    handles::is(v, Kind::Reference)
        .map(handles::address)
        .filter(|a| *a != 0)
}

fn reference_type<'s>(
    _scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    v: v8::Local<'s, v8::Value>,
) -> Option<Type> {
    let o = handles::is(v, Kind::Reference)?;
    st.type_at(handles::type_index(o)?)
}

/// Storage of a Reference passed for a `pointee*` argument, allocated on first use.
pub fn reference_ensure_storage<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    v: v8::Local<'s, v8::Value>,
    pointee: &Type,
) -> Result<usize, String> {
    if let Some(addr) = reference_storage(scope, v) {
        return Ok(addr);
    }
    let ty = match reference_type(scope, st, v) {
        Some(t) => t,
        None if !pointee.is_void() => pointee.clone(),
        None => return Err("a Reference passed as void* needs a type: new interop.Reference(interop.types.int32, 0)".into()),
    };
    let object = v8::Local::<v8::Object>::try_from(v).unwrap();
    let pending_key = keys::pending(scope);
    let pending = object
        .get_private(scope, pending_key)
        .filter(|p| !p.is_undefined());
    allocate_reference_storage(scope, st, object, &ty)?;
    if let Some(value) = pending {
        reference_write(scope, st, object, value)?;
    }
    reference_storage(scope, v).ok_or_else(|| "failed to allocate reference storage".into())
}

fn allocate_reference_storage<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    object: v8::Local<'s, v8::Object>,
    ty: &Type,
) -> Result<(), String> {
    let size = st.layout(ty)?.size.max(1);
    let buffer = v8::ArrayBuffer::new(scope, size);
    let address = buffer.data().map(|p| p.as_ptr() as usize).unwrap_or(0);
    set_reference_storage(scope, st, object, ty, address, Some(buffer.into()));
    Ok(())
}

fn set_reference_storage<'s>(
    _scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    object: v8::Local<'s, v8::Object>,
    ty: &Type,
    address: usize,
    owner: Option<v8::Local<'s, v8::Value>>,
) {
    handles::set_type(object, Some(st.register_type(ty)));
    handles::set_address(object, address);
    if let Some(owner) = owner {
        handles::set_owner(object, owner);
    }
}

fn reference_write<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    object: v8::Local<'s, v8::Object>,
    value: v8::Local<'s, v8::Value>,
) -> Result<(), String> {
    let Some(address) = reference_storage(scope, object.into()) else {
        let key = keys::pending(scope);
        object.set_private(scope, key, value);
        return Ok(());
    };
    let ty = reference_type(scope, st, object.into()).ok_or("reference without type")?;
    if ty == Type::CString && value.is_string() {
        // the C string must live as long as the reference
        let mut bytes = value.to_rust_string_lossy(scope).into_bytes();
        bytes.push(0);
        let store = v8::ArrayBuffer::new_backing_store_from_vec(bytes).make_shared();
        let buffer = v8::ArrayBuffer::with_backing_store(scope, &store);
        let ptr = buffer.data().map(|p| p.as_ptr() as usize).unwrap_or(0);
        unsafe { (address as *mut usize).write_unaligned(ptr) };
        let key = keys::keep(scope);
        object.set_private(scope, key, buffer.into());
        return Ok(());
    }
    let mut cx = CallCx::default();
    unsafe { marshal::write(scope, st, &ty, value, address as *mut u8, &mut cx) }
}

/// Address of a native function wrapper (C function global or function pointer).
pub fn native_function_address<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    f: v8::Local<'s, v8::Function>,
) -> Option<usize> {
    let key = keys::function_address(scope);
    if let Some(addr) = private_value(scope, f.into(), key).and_then(bigint_usize) {
        return Some(addr);
    }
    let key = keys::function_meta(scope);
    let id = private_value(scope, f.into(), key)?.number_value(scope)?;
    ffi::function_for(st, id as u64).ok().map(|f| f.address)
}

/// Type described by an `interop.types.*` value, a struct constructor or a struct value.
pub fn type_from_value<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    v: v8::Local<'s, v8::Value>,
) -> Option<Type> {
    if let Some((o, Kind::Struct)) = handles::of(v) {
        return st.type_at(handles::type_index(o)?);
    }
    let key = keys::type_tag(scope);
    let index = private_value(scope, v, key)?.uint32_value(scope)?;
    st.type_at(index)
}

pub fn tag_type<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    object: v8::Local<'s, v8::Object>,
    ty: Type,
) {
    let tag = v8::Integer::new_from_unsigned(scope, st.register_type(&ty));
    let key = keys::type_tag(scope);
    object.set_private(scope, key, tag.into());
}

fn this_pointer<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    args: &v8::FunctionCallbackArguments<'s>,
) -> Option<usize> {
    // GObjects of JS classes are struct views that inherit interop.Pointer's methods
    let addr = match handles::of(args.this().into()) {
        Some((o, Kind::Pointer | Kind::Struct)) => Some(handles::address(o)),
        _ => None,
    };
    if addr.is_none() {
        throw_error(scope, "not an interop.Pointer");
    }
    addr
}

fn address_from_value<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    v: v8::Local<'s, v8::Value>,
) -> Result<usize, String> {
    let _ = scope;
    crate::fast::address_of(v).ok_or_else(|| "expected a number, bigint or Pointer".into())
}

fn set_method<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    target: v8::Local<'s, v8::Template>,
    name: &str,
    callback: impl v8::MapFnTo<v8::FunctionCallback>,
) {
    let f = v8::FunctionTemplate::new(scope, callback);
    let key = v8::String::new(scope, name).unwrap();
    target.set(key.into(), f.into());
}

/// Method whose result V8 can box itself: optimized code calls `fast` directly.
fn set_fast_method<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    target: v8::Local<'s, v8::Template>,
    name: &str,
    callback: impl v8::MapFnTo<v8::FunctionCallback>,
    fast: &'static [v8::fast_api::CFunction],
) {
    let f = v8::FunctionTemplate::builder(callback).build_fast(scope, fast);
    let key = v8::String::new(scope, name).unwrap();
    target.set(key.into(), f.into());
}

fn set_function<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    target: v8::Local<'s, v8::Object>,
    name: &str,
    callback: impl v8::MapFnTo<v8::FunctionCallback>,
) {
    let f = v8::Function::new(scope, callback).unwrap();
    let key = v8::String::new(scope, name).unwrap();
    f.set_name(key);
    target.set(scope, key.into(), f.into());
}

type Args<'s> = v8::FunctionCallbackArguments<'s>;
type Rv<'s> = v8::ReturnValue<'s, v8::Value>;

fn pointer_ctor<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let address = match address_from_value(scope, args.get(0)) {
        Ok(a) => a,
        Err(e) => return throw_error(scope, &e),
    };
    if args.is_construct_call() {
        handles::init(scope, args.this(), Kind::Pointer, address, None, None);
    } else {
        let st = state(scope);
        rv.set(new_pointer(scope, &st, address, None).into());
    }
}

fn offset_pointer<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>, sign: i64) {
    let Some(this) = handles::is(args.this().into(), Kind::Pointer) else {
        return throw_error(scope, "not an interop.Pointer");
    };
    let delta = match marshal::to_i64(scope, args.get(0), &Type::Long) {
        Ok(d) => d,
        Err(e) => return throw_error(scope, &e),
    };
    let address = (handles::address(this) as i64).wrapping_add(sign * delta) as usize;
    let owner = handles::owner(scope, this);
    let p = new_pointer(scope, state_of(&args), address, owner);
    rv.set(p.into());
}

/// Runtime state passed as the method's data (no isolate slot lookup).
fn state_of<'a>(args: &Args) -> &'a State {
    let ext = v8::Local::<v8::External>::try_from(args.data()).expect("method data");
    unsafe { &*(ext.value() as *const State) }
}

fn pointer_add<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, rv: Rv<'s>) {
    offset_pointer(scope, args, rv, 1)
}

fn pointer_subtract<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, rv: Rv<'s>) {
    offset_pointer(scope, args, rv, -1)
}

fn pointer_to_number<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    if let Some(addr) = this_pointer(scope, &args) {
        rv.set(v8::Number::new(scope, addr as f64).into());
    }
}

fn pointer_to_bigint<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    if let Some(addr) = this_pointer(scope, &args) {
        rv.set(v8::BigInt::new_from_u64(scope, addr as u64).into());
    }
}

fn pointer_to_hex<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    if let Some(addr) = this_pointer(scope, &args) {
        rv.set(
            v8::String::new(scope, &format!("{addr:#x}"))
                .unwrap()
                .into(),
        );
    }
}

fn pointer_to_string<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    if let Some(addr) = this_pointer(scope, &args) {
        rv.set(
            v8::String::new(scope, &format!("<Pointer: {addr:#x}>"))
                .unwrap()
                .into(),
        );
    }
}

fn pointer_equals<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let Some(addr) = this_pointer(scope, &args) else {
        return;
    };
    let other = address_from_value(scope, args.get(0)).ok();
    rv.set(v8::Boolean::new(scope, other == Some(addr)).into());
}

fn pointer_template<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
) -> v8::Local<'s, v8::FunctionTemplate> {
    let tmpl = v8::FunctionTemplate::new(scope, pointer_ctor);
    tmpl.instance_template(scope)
        .set_internal_field_count(handles::POINTER_FIELDS);
    let name = v8::String::new(scope, "Pointer").unwrap();
    tmpl.set_class_name(name);
    let proto: v8::Local<v8::Template> = tmpl.prototype_template(scope).into();
    let data = v8::External::new(scope, st as *const State as *mut std::ffi::c_void);
    let add = v8::FunctionTemplate::builder(pointer_add)
        .data(data.into())
        .build(scope);
    let subtract = v8::FunctionTemplate::builder(pointer_subtract)
        .data(data.into())
        .build(scope);
    for (name, f) in [("add", add), ("subtract", subtract)] {
        let key = v8::String::new(scope, name).unwrap();
        proto.set(key.into(), f.into());
    }
    let fast = |name| crate::fast::pointer_method(name).unwrap();
    set_fast_method(
        scope,
        proto,
        "toNumber",
        pointer_to_number,
        fast("toNumber"),
    );
    set_fast_method(
        scope,
        proto,
        "toBigInt",
        pointer_to_bigint,
        fast("toBigInt"),
    );
    set_fast_method(scope, proto, "equals", pointer_equals, fast("equals"));
    set_method(scope, proto, "toHexString", pointer_to_hex);
    set_method(scope, proto, "toString", pointer_to_string);
    tmpl
}

fn reference_ctor<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, _rv: Rv<'s>) {
    if !args.is_construct_call() {
        return throw_error(scope, "interop.Reference must be called with new");
    }
    let st = state(scope);
    let this = args.this();
    handles::init(scope, this, Kind::Reference, 0, None, None);

    let first = args.get(0);
    let result = match type_from_value(scope, &st, first) {
        // new Reference(type, Pointer) wraps existing memory
        Some(ty) if pointer_address(scope, args.get(1)).is_some() => {
            let addr = pointer_address(scope, args.get(1)).unwrap();
            set_reference_storage(scope, &st, this, &ty, addr, None);
            Ok(())
        }
        // new Reference(type, value?)
        Some(ty) => allocate_reference_storage(scope, &st, this, &ty).and_then(|_| {
            if args.length() > 1 {
                reference_write(scope, &st, this, args.get(1))
            } else {
                Ok(())
            }
        }),
        // new Reference(value): the type comes from the parameter it's passed to
        None => {
            let key = keys::pending(scope);
            this.set_private(scope, key, first);
            Ok(())
        }
    };
    if let Err(e) = result {
        throw_error(scope, &e);
    }
}

fn reference_get<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let st = state(scope);
    let this: v8::Local<v8::Value> = args.this().into();
    match reference_storage(scope, this) {
        Some(addr) => {
            let Some(ty) = reference_type(scope, &st, this) else {
                return;
            };
            match unsafe {
                marshal::read(scope, &st, &ty, addr as *const u8, Mem::Live(Some(this)))
            } {
                Ok(v) => rv.set(v),
                Err(e) => throw_error(scope, &e),
            }
        }
        None => {
            let key = keys::pending(scope);
            if let Some(v) = private_value(scope, this, key) {
                rv.set(v);
            }
        }
    }
}

fn reference_set<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, _rv: Rv<'s>) {
    let st = state(scope);
    if let Err(e) = reference_write(scope, &st, args.this(), args.get(0)) {
        throw_error(scope, &e);
    }
}

fn reference_template<'s>(scope: &mut v8::PinScope<'s, '_>) -> v8::Local<'s, v8::FunctionTemplate> {
    let tmpl = v8::FunctionTemplate::new(scope, reference_ctor);
    tmpl.instance_template(scope)
        .set_internal_field_count(handles::FIELDS);
    let name = v8::String::new(scope, "Reference").unwrap();
    tmpl.set_class_name(name);
    let proto = tmpl.prototype_template(scope);
    let key = v8::String::new(scope, "value").unwrap();
    let getter = v8::FunctionTemplate::new(scope, reference_get);
    let setter = v8::FunctionTemplate::new(scope, reference_set);
    proto.set_accessor_property(
        key.into(),
        Some(getter),
        Some(setter),
        v8::PropertyAttribute::NONE,
    );
    tmpl
}

/// Calls `__nsGObject[name](...args)`, the GObject subclassing hooks of the prelude:
/// `Ok(None)` without a prelude, `Err` when the hook threw.
pub(crate) fn gobject_hook<'s>(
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

fn struct_ctor<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let st = state(scope);
    let Some(ty) = args.data().uint32_value(scope).and_then(|i| st.type_at(i)) else {
        return;
    };
    if let Some(target) = subclass_target(scope, &args) {
        match crate::gobject::construct(scope, &st, target, args.get(0)) {
            Ok(Some(v)) => return rv.set(v),
            Ok(None) => {}
            Err(e) if e.is_empty() => return,
            Err(e) => return throw_error(scope, &e),
        }
    } else if args.new_target().is_function() {
        match crate::gobject::construct_native(scope, &st, &ty, args.get(0)) {
            Ok(Some(v)) => return rv.set(v),
            Ok(None) => {}
            Err(e) => return throw_error(scope, &e),
        }
    }
    // owned, zeroed memory initialized from a plain object / struct / Pointer
    let result = (|| {
        let (buffer, addr) = structs::allocate(scope, &st, &ty)?;
        let init = args.get(0);
        if !init.is_undefined() {
            let mut cx = CallCx::default();
            unsafe { marshal::write(scope, &st, &ty, init, addr as *mut u8, &mut cx)? };
        }
        structs::view(scope, &st, &ty, addr, Some(buffer.into()))
    })();
    match result {
        Ok(v) => rv.set(v),
        Err(e) => throw_error(scope, &e),
    }
}

/// Constructor for struct / union globals: `new tm({ tm_year: 100 })` returns a
/// plain object with every field, `args.data()` holds the type index.
pub fn struct_constructor<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    name: &str,
    ty: Type,
) -> Option<v8::Local<'s, v8::Function>> {
    let index = st.register_type(&ty);
    let data = v8::Integer::new_from_unsigned(scope, index);
    let f = v8::Function::builder(struct_ctor)
        .data(data.into())
        .build(scope)?;
    let name = v8::String::new(scope, name).unwrap();
    f.set_name(name);
    tag_type(scope, st, f.into(), ty);
    let extend = v8::Function::builder(struct_extend).build(scope)?;
    let key = v8::String::new(scope, "extend").unwrap();
    f.define_own_property(scope, key.into(), extend.into(), v8::PropertyAttribute::DONT_ENUM);
    Some(f)
}

/// `GtkButton.extend(name?, members)`
fn struct_extend<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let mut list = vec![args.this().into()];
    list.extend((0..args.length()).map(|i| args.get(i)));
    match gobject_hook(scope, "extend", &list) {
        Ok(Some(v)) => rv.set(v),
        Ok(None) => throw_error(scope, "GObject subclassing needs the runtime's prelude"),
        Err(()) => {}
    }
}

fn interop_alloc<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let size = args.get(0).integer_value(scope).unwrap_or(0).max(0) as usize;
    let st = state(scope);
    let buffer = v8::ArrayBuffer::new(scope, size.max(1));
    let addr = buffer.data().map(|p| p.as_ptr() as usize).unwrap_or(0);
    rv.set(new_pointer(scope, &st, addr, Some(buffer.into())).into());
}

fn interop_free<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, _rv: Rv<'s>) {
    let v = args.get(0);
    let Some(addr) = pointer_address(scope, v) else {
        return throw_error(scope, "interop.free expects a Pointer");
    };
    // memory from interop.alloc is garbage collected
    let owned = handles::is(v, Kind::Pointer)
        .and_then(|o| handles::owner(scope, o))
        .is_some();
    if !owned {
        unsafe { libc::free(addr as *mut c_void) };
    }
}

fn interop_sizeof<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let st = state(scope);
    let v = args.get(0);
    let size = if let Some(ty) = type_from_value(scope, &st, v) {
        match st.layout(&ty) {
            Ok(l) => l.size,
            Err(e) => return throw_error(scope, &e),
        }
    } else if pointer_address(scope, v).is_some()
        || is_reference(scope, v)
        || v.is_function()
        || v.is_string()
    {
        std::mem::size_of::<usize>()
    } else {
        return throw_error(scope, "interop.sizeof expects a type, struct or Pointer");
    };
    rv.set(v8::Number::new(scope, size as f64).into());
}

/// `interop.adopt(pointer, free?)`: a Pointer to the same memory that the garbage
/// collector frees when it is collected, with `free` (default `free`, e.g. `g_free`,
/// `g_object_unref`). The call runs at the next checkpoint, outside GC.
fn interop_adopt<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let st = state(scope);
    let v = args.get(0);
    if v.is_null_or_undefined() {
        return rv.set_null();
    }
    let Some(addr) = pointer_address(scope, v) else {
        return throw_error(scope, "interop.adopt expects a Pointer");
    };
    if addr == 0 {
        return rv.set_null();
    }
    if let Some(o) = handles::is(v, Kind::Pointer) {
        if handles::owner(scope, o).is_some() {
            return throw_error(
                scope,
                "interop.adopt: the memory is already freed by the garbage collector",
            );
        }
    }
    let free = match v8::Local::<v8::Function>::try_from(args.get(1)) {
        Ok(f) => match native_function_address(scope, &st, f) {
            Some(a) => a,
            None => {
                return throw_error(
                    scope,
                    "the free function must be a native function such as free, g_free or g_object_unref",
                )
            }
        },
        Err(_) if args.get(1).is_null_or_undefined() => libc::free as *const () as usize,
        Err(_) => return throw_error(scope, "interop.adopt: free must be a native function"),
    };
    // the owner lives as long as the pointer; its finalizer queues the free
    let owner = v8::Object::new(scope);
    let id = st.next_adopted.get();
    st.next_adopted.set(id + 1);
    let collected = st.adopted_collected.clone();
    // SAFETY: the runtime's isolate, on its thread
    let isolate = unsafe { &mut *st.isolate.get() };
    let weak = v8::Weak::with_finalizer(
        isolate,
        owner,
        Box::new(move |_| collected.borrow_mut().push((id, free, addr))),
    );
    st.adopted.borrow_mut().insert(id, weak);
    rv.set(new_pointer(scope, &st, addr, Some(owner.into())).into());
}

/// Frees the adopted pointers collected since the last call.
pub fn drain_adopted(st: &State) {
    loop {
        let collected = std::mem::take(&mut *st.adopted_collected.borrow_mut());
        if collected.is_empty() {
            return;
        }
        for (id, free, addr) in collected {
            st.adopted.borrow_mut().remove(&id);
            // SAFETY: a native function taking the pointer, as passed to interop.adopt
            let free: unsafe extern "C" fn(*mut c_void) = unsafe { std::mem::transmute(free) };
            unsafe { free(addr as *mut c_void) };
        }
    }
}

fn interop_handleof<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let st = state(scope);
    let v = args.get(0);
    if pointer_address(scope, v).is_some() {
        return rv.set(v);
    }
    let addr = if let Some(addr) = reference_storage(scope, v) {
        Some(addr)
    } else if let Some(addr) = structs::address(scope, v) {
        Some(addr)
    } else if let Ok(f) = v8::Local::<v8::Function>::try_from(v) {
        native_function_address(scope, &st, f)
    } else if let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(v) {
        Some(view.data() as usize)
    } else if let Ok(buffer) = v8::Local::<v8::ArrayBuffer>::try_from(v) {
        buffer.data().map(|p| p.as_ptr() as usize)
    } else {
        None
    };
    match addr {
        Some(addr) => rv.set(new_pointer(scope, &st, addr, Some(v)).into()),
        None => rv.set_null(),
    }
}

fn interop_string_from_cstring<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    args: Args<'s>,
    mut rv: Rv<'s>,
) {
    // const char* results are already strings
    if args.get(0).is_string() {
        return rv.set(args.get(0));
    }
    let addr = match address_from_value(scope, args.get(0)) {
        Ok(a) => a,
        Err(e) => return throw_error(scope, &e),
    };
    if addr == 0 {
        return rv.set_null();
    }
    let bytes: &[u8] = unsafe {
        if args.get(1).is_number() {
            let len = args.get(1).integer_value(scope).unwrap_or(0).max(0) as usize;
            std::slice::from_raw_parts(addr as *const u8, len)
        } else {
            CStr::from_ptr(addr as *const libc::c_char).to_bytes()
        }
    };
    let s = if bytes.is_ascii() {
        v8::String::new_from_one_byte(scope, bytes, v8::NewStringType::Normal)
    } else {
        v8::String::new_from_utf8(scope, bytes, v8::NewStringType::Normal)
    };
    match s {
        Some(s) => rv.set(s.into()),
        None => throw_error(scope, "interop.stringFromCString: string too long"),
    }
}

/// `interop.callback(fn, { returns, args })`: C function pointer calling `fn`
/// with an explicit signature (for untyped callbacks such as GCallback).
/// `{ returns, args }` of `interop.callback`.
pub fn signature_from_spec<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    spec: v8::Local<'s, v8::Value>,
) -> Result<Vec<Type>, String> {
    let spec = spec
        .to_object(scope)
        .filter(|_| spec.is_object())
        .ok_or("expected { returns, args }")?;
    let key = v8::String::new(scope, "returns").unwrap();
    let returns = spec.get(scope, key.into()).unwrap();
    let ret = if returns.is_undefined() {
        Type::Void
    } else {
        type_from_value(scope, st, returns).ok_or("invalid return type")?
    };
    let mut signature = vec![ret];
    let key = v8::String::new(scope, "args").unwrap();
    let list = spec.get(scope, key.into()).unwrap();
    if let Ok(list) = v8::Local::<v8::Array>::try_from(list) {
        for i in 0..list.length() {
            let t = list.get_index(scope, i).unwrap();
            signature.push(
                type_from_value(scope, st, t)
                    .ok_or_else(|| format!("invalid type for argument {}", i + 1))?,
            );
        }
    }
    Ok(signature)
}

fn interop_callback<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let st = state(scope);
    let Ok(function) = v8::Local::<v8::Function>::try_from(args.get(0)) else {
        return throw_error(scope, "interop.callback expects a function");
    };
    let result = signature_from_spec(scope, &st, args.get(1))
        .and_then(|signature| ffi::closure_for(scope, &st, function, &signature));
    match result {
        Ok(addr) => rv.set(new_pointer(scope, &st, addr, Some(function.into())).into()),
        Err(e) => throw_error(scope, &e),
    }
}

/// `interop.cstring(str)`: C string that lives as long as the returned Pointer.
fn interop_cstring<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let st = state(scope);
    let mut bytes = args.get(0).to_rust_string_lossy(scope).into_bytes();
    if bytes.contains(&0) {
        return throw_error(scope, "string contains a NUL character");
    }
    bytes.push(0);
    let store = v8::ArrayBuffer::new_backing_store_from_vec(bytes).make_shared();
    let buffer = v8::ArrayBuffer::with_backing_store(scope, &store);
    let addr = buffer.data().map(|p| p.as_ptr() as usize).unwrap_or(0);
    rv.set(new_pointer(scope, &st, addr, Some(buffer.into())).into());
}

/// `interop.release(fn)`: frees the C callbacks created for `fn` once C won't
/// call them anymore. Returns how many were released.
fn interop_release<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let st = state(scope);
    let Ok(function) = v8::Local::<v8::Function>::try_from(args.get(0)) else {
        return throw_error(scope, "interop.release expects a function");
    };
    let released = ffi::release_closures(scope, &st, function);
    rv.set(v8::Integer::new(scope, released as i32).into());
}

/// `interop.bufferFromData(ptr, length, free?)`: zero-copy ArrayBuffer; `free` (e.g. g_free) runs on GC.
fn interop_buffer_from_data<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let st = state(scope);
    let Some(addr) = pointer_address(scope, args.get(0)) else {
        return throw_error(
            scope,
            "interop.bufferFromData expects a Pointer and a length",
        );
    };
    let len = args.get(1).integer_value(scope).unwrap_or(0).max(0) as usize;
    let free = match v8::Local::<v8::Function>::try_from(args.get(2)) {
        Ok(f) => match native_function_address(scope, &st, f) {
            Some(a) => a,
            None => {
                return throw_error(
                    scope,
                    "the free function must be a native function such as free or g_free",
                )
            }
        },
        Err(_) => 0,
    };
    unsafe extern "C" fn release(data: *mut c_void, _: usize, free: *mut c_void) {
        if !free.is_null() {
            let free: unsafe extern "C" fn(*mut c_void) = std::mem::transmute(free);
            free(data);
        }
    }
    let store = unsafe {
        v8::ArrayBuffer::new_backing_store_from_ptr(
            addr as *mut c_void,
            len,
            release,
            free as *mut c_void,
        )
    }
    .make_shared();
    rv.set(v8::ArrayBuffer::with_backing_store(scope, &store).into());
}

pub fn install<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    global: v8::Local<'s, v8::Object>,
) {
    let interop = v8::Object::new(scope);

    let pointer_tmpl = pointer_template(scope, st);
    let pointer = pointer_tmpl.get_function(scope).unwrap();
    let instances = pointer_tmpl.instance_template(scope);
    *st.pointers.borrow_mut() = Some(handles::Factory::new(
        scope,
        instances,
        Kind::Pointer,
        None,
    ));
    let owned = v8::ObjectTemplate::new(scope);
    owned.set_internal_field_count(handles::FIELDS);
    let mut owned = handles::Factory::new(scope, owned, Kind::Pointer, None);
    let key = v8::String::new(scope, "prototype").unwrap();
    let proto = pointer.get(scope, key.into()).and_then(|p| p.to_object(scope)).unwrap();
    owned.set_prototype(scope, proto);
    *st.owned_pointers.borrow_mut() = Some(owned);
    let key = v8::String::new(scope, "Pointer").unwrap();
    interop.set(scope, key.into(), pointer.into());

    let reference = reference_template(scope).get_function(scope).unwrap();
    let key = v8::String::new(scope, "Reference").unwrap();
    interop.set(scope, key.into(), reference.into());

    // interop.types
    let types = v8::Object::new(scope);
    let void_ptr = Type::Pointer(Box::new(Type::Void));
    for (name, ty) in [
        ("void", Type::Void),
        ("bool", Type::Bool),
        ("int8", Type::Char),
        ("uint8", Type::UChar),
        ("int16", Type::Short),
        ("uint16", Type::UShort),
        ("int32", Type::Int),
        ("uint32", Type::UInt),
        ("int64", Type::LongLong),
        ("uint64", Type::ULongLong),
        ("long", Type::Long),
        ("ulong", Type::ULong),
        ("float", Type::Float),
        ("double", Type::Double),
        ("longdouble", Type::LongDouble),
        ("unichar", Type::Unichar),
        ("UTF8CString", Type::CString),
        ("pointer", void_ptr),
    ] {
        let descriptor = v8::Object::new(scope);
        let n = v8::String::new(scope, name).unwrap();
        let name_key = v8::String::new(scope, "name").unwrap();
        descriptor.set(scope, name_key.into(), n.into());
        tag_type(scope, st, descriptor, ty);
        types.set(scope, n.into(), descriptor.into());
    }
    let key = v8::String::new(scope, "types").unwrap();
    interop.set(scope, key.into(), types.into());

    set_function(scope, interop, "alloc", interop_alloc);
    set_function(scope, interop, "free", interop_free);
    set_function(scope, interop, "adopt", interop_adopt);
    set_function(scope, interop, "sizeof", interop_sizeof);
    set_function(scope, interop, "handleof", interop_handleof);
    set_function(
        scope,
        interop,
        "stringFromCString",
        interop_string_from_cstring,
    );
    set_function(scope, interop, "bufferFromData", interop_buffer_from_data);
    set_function(scope, interop, "callback", interop_callback);
    set_function(scope, interop, "cstring", interop_cstring);
    set_function(scope, interop, "release", interop_release);

    let key = v8::String::new(scope, "interop").unwrap();
    global.set(scope, key.into(), interop.into());
}
