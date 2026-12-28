//! V8 objects that forward to an ArkTS object or function.

use super::*;

/// Internal field with the object's id in `Bridge::imported`.
const ID: i32 = 0;
/// Marks the wrappers, next to the id.
const MARK: i32 = 1;
static MARKER: u64 = 0;

fn marker() -> *mut c_void {
    &MARKER as *const u64 as *mut c_void
}

/// The index in `SYMBOLS` of a symbol V8 and ArkTS both have.
fn well_known(scope: &mut v8::PinScope, key: v8::Local<v8::Name>) -> Option<usize> {
    let symbols = [v8::Symbol::get_iterator(scope), v8::Symbol::get_async_iterator(scope), v8::Symbol::get_to_primitive(scope)];
    symbols.iter().position(|s| key.strict_equals((*s).into()))
}

/// Function.prototype's own members stay V8's.
fn is_function_member<'s>(scope: &mut v8::PinScope<'s, '_>, holder: v8::Local<'s, v8::Object>, key: Name<'s>) -> bool {
    let base = holder.get_prototype(scope).filter(|p| p.is_function());
    let base = base.and_then(|p| v8::Local::<v8::Object>::try_from(p).ok());
    base.is_some_and(|p| p.has_own_property(scope, key) == Some(true))
}

pub(super) struct Access {
    pub bridge: Rc<Bridge>,
    pub object: Value,
    pub key: Value,
}

pub(super) fn access<'s>(scope: &mut v8::PinScope<'s, '_>, holder: v8::Local<'s, v8::Object>, bridge: Rc<Bridge>, key: v8::Local<'s, v8::Name>) -> Option<Access> {
    let object = bridge.wrapped(scope, holder)?;
    let key = if let Ok(name) = v8::Local::<v8::String>::try_from(key) {
        bridge.string(scope, name).ok()?
    } else {
        bridge.symbol(well_known(scope, key)?)?
    };
    Some(Access { bridge, object, key })
}

pub(super) fn bridge_of(scope: &v8::PinScope) -> Option<Rc<Bridge>> {
    state(scope).platform.arkts.borrow().clone()
}

pub(super) type Name<'s> = v8::Local<'s, v8::Name>;
pub(super) type PropertyArgs<'s> = v8::PropertyCallbackArguments<'s>;

pub(super) fn getter<'s>(scope: &mut v8::PinScope<'s, '_>, key: Name<'s>, args: PropertyArgs<'s>, mut rv: v8::ReturnValue<'_, v8::Value>) -> v8::Intercepted {
    let Some(bridge) = bridge_of(scope) else { return v8::Intercepted::kNo };
    let ark = bridge.clone();
    let _ark = ark.scope();
    if key.strict_equals(v8::Symbol::get_has_instance(scope).into()) {
        if let Some(f) = v8::Function::builder(has_instance).data(args.holder().into()).build(scope) {
            rv.set(f.into());
            return v8::Intercepted::kYes;
        }
    }
    if is_function_member(scope, args.holder(), key) {
        return v8::Intercepted::kNo;
    }
    let Some(a) = access(scope, args.holder(), bridge, key) else { return v8::Intercepted::kNo };
    let value = unsafe { get!(a.bridge, get_property(a.object, a.key)) };
    let result = match value {
        Some(v) if a.bridge.kind(v) == kind::UNDEFINED => return v8::Intercepted::kNo,
        Some(v) => a.bridge.to_v8(scope, v),
        None => Err(a.bridge.rethrow(scope, "reading an ArkTS property")),
    };
    match result {
        Ok(v) => rv.set(v),
        Err(e) => fail(scope, e),
    }
    v8::Intercepted::kYes
}

fn setter<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    key: Name<'s>,
    value: v8::Local<'s, v8::Value>,
    args: PropertyArgs<'s>,
    _rv: v8::ReturnValue<'_, v8::Boolean>,
) -> v8::Intercepted {
    let Some(bridge) = bridge_of(scope) else { return v8::Intercepted::kNo };
    let ark = bridge.clone();
    let _ark = ark.scope();
    let Some(a) = access(scope, args.holder(), bridge, key) else { return v8::Intercepted::kNo };
    let result = a.bridge.to_ark(scope, value).and_then(|v| {
        match unsafe { (a.bridge.api.set_property)(a.bridge.env, a.object, a.key, v) } {
            0 => Ok(()),
            _ => Err(a.bridge.rethrow(scope, "setting an ArkTS property")),
        }
    });
    if let Err(e) = result {
        fail(scope, e);
    }
    v8::Intercepted::kYes
}

pub(super) fn query<'s>(scope: &mut v8::PinScope<'s, '_>, key: Name<'s>, args: PropertyArgs<'s>, mut rv: v8::ReturnValue<'_, v8::Integer>) -> v8::Intercepted {
    let Some(bridge) = bridge_of(scope) else { return v8::Intercepted::kNo };
    let ark = bridge.clone();
    let _ark = ark.scope();
    let has = access(scope, args.holder(), bridge, key).and_then(|a| unsafe { get!(a.bridge, has_property(a.object, a.key)) });
    if has != Some(true) {
        return v8::Intercepted::kNo;
    }
    rv.set_int32(v8::PropertyAttribute::NONE.as_u32() as i32);
    v8::Intercepted::kYes
}

pub(super) fn deleter<'s>(scope: &mut v8::PinScope<'s, '_>, key: Name<'s>, args: PropertyArgs<'s>, mut rv: v8::ReturnValue<'_, v8::Boolean>) -> v8::Intercepted {
    let Some(bridge) = bridge_of(scope) else { return v8::Intercepted::kNo };
    let ark = bridge.clone();
    let _ark = ark.scope();
    let Some(a) = access(scope, args.holder(), bridge, key) else { return v8::Intercepted::kNo };
    rv.set_bool(unsafe { get!(a.bridge, delete_property(a.object, a.key)) }.unwrap_or(false));
    v8::Intercepted::kYes
}

pub(super) fn enumerator<'s>(scope: &mut v8::PinScope<'s, '_>, args: PropertyArgs<'s>, mut rv: v8::ReturnValue<'_, v8::Array>) {
    let Some(bridge) = bridge_of(scope) else { return };
    let _ark = bridge.scope();
    let Some(object) = bridge.wrapped(scope, args.holder()) else { return };
    let names = match bridge.keys(object) {
        Some(names) => bridge.to_v8(scope, names),
        None => Err(bridge.rethrow(scope, "listing an ArkTS object")),
    };
    let names = match names {
        Ok(names) => names,
        Err(e) => return fail(scope, e),
    };
    if let Ok(names) = v8::Local::<v8::Array>::try_from(names) {
        rv.set(names);
    }
}

pub(super) fn index_key<'s>(scope: &mut v8::PinScope<'s, '_>, index: u32) -> Name<'s> {
    v8::String::new(scope, &index.to_string()).unwrap().into()
}

pub(super) fn index_getter<'s>(scope: &mut v8::PinScope<'s, '_>, index: u32, args: PropertyArgs<'s>, rv: v8::ReturnValue<'_, v8::Value>) -> v8::Intercepted {
    let key = index_key(scope, index);
    getter(scope, key, args, rv)
}

fn index_setter<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    index: u32,
    value: v8::Local<'s, v8::Value>,
    args: PropertyArgs<'s>,
    rv: v8::ReturnValue<'_, v8::Boolean>,
) -> v8::Intercepted {
    let key = index_key(scope, index);
    setter(scope, key, value, args, rv)
}

/// Calls or constructs the ArkTS function whose wrapper is the callback data.
fn call<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, rv: Rv<'s>) {
    let construct = args.is_construct_call();
    with_bridge(scope, rv, |scope, bridge| {
        let _ark = bridge.scope();
        let callee = v8::Local::<v8::Object>::try_from(args.data()).ok();
        let function = callee.and_then(|c| bridge.wrapped(scope, c)).ok_or_else(|| "not an ArkTS function".to_owned())?;
        let values = (0..args.length()).map(|i| bridge.to_ark(scope, args.get(i))).collect::<Outcome<Vec<_>>>()?;
        if construct {
            if let Ok(target) = v8::Local::<v8::Function>::try_from(args.new_target()) {
                let id = callee.and_then(|c| bridge.wrapper_id(scope, c));
                if bridge.wrapper_id(scope, target.into()) != id {
                    if let Some(class) = bridge.class(scope, target)? {
                        return bridge.construct(scope, function, class, &values);
                    }
                }
            }
            return match unsafe { get!(bridge, new_instance(function, values.len(), values.as_ptr())) } {
                Some(v) => bridge.to_v8(scope, v),
                None => Err(bridge.rethrow(scope, "the ArkTS constructor")),
            };
        }
        let this = match (bridge.wrapped(scope, args.this()), v8::Local::<v8::Function>::try_from(args.this())) {
            (Some(this), _) => this,
            // statics inherited by a JS class
            (None, Ok(f)) => bridge.class(scope, f)?.map_or_else(|| bridge.undefined(), |c| bridge.class_value(c)),
            _ => bridge.undefined(),
        };
        bridge.call(scope, function, this, &values)
    });
}

/// `value instanceof ArkTSClass`
fn has_instance<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, rv: Rv<'s>) {
    with_bridge(scope, rv, |scope, bridge| {
        let _ark = bridge.scope();
        let class = v8::Local::<v8::Object>::try_from(args.data()).ok();
        let id = class.and_then(|c| bridge.wrapper_id(scope, c));
        if bridge.wrapper_id(scope, args.this()) != id {
            let is = extend::in_prototype_chain(scope, args.get(0), args.this());
            return Ok(v8::Boolean::new(scope, is).into());
        }
        let class = class.and_then(|c| bridge.wrapped(scope, c));
        let object = v8::Local::<v8::Object>::try_from(args.get(0)).ok().and_then(|o| bridge.wrapped(scope, o));
        let is = match (object, class) {
            (Some(object), Some(class)) => unsafe { get!(bridge, instance_of(object, class)) }.unwrap_or(false),
            _ => false,
        };
        Ok(v8::Boolean::new(scope, is).into())
    });
}

pub(super) fn template(scope: &mut v8::PinScope) -> v8::Global<v8::ObjectTemplate> {
    let template = v8::ObjectTemplate::new(scope);
    template.set_internal_field_count(2);
    template.set_named_property_handler(
        v8::NamedPropertyHandlerConfiguration::new()
            .getter(getter)
            .setter(setter)
            .query(query)
            .deleter(deleter)
            .enumerator(enumerator),
    );
    template.set_indexed_property_handler(
        v8::IndexedPropertyHandlerConfiguration::new().getter(index_getter).setter(index_setter),
    );
    v8::Global::new(scope, template)
}

impl Bridge {
    /// The id in `imported` of a wrapper, ArkTS function or class extending one.
    pub(super) fn wrapper_id<'s>(&self, scope: &mut v8::PinScope<'s, '_>, object: v8::Local<'s, v8::Object>) -> Option<u64> {
        let holder = if object.is_function() {
            let key = v8::Local::new(scope, &self.wrapper_key);
            v8::Local::<v8::Object>::try_from(object.get_private(scope, key)?).ok()?
        } else {
            object
        };
        if holder.internal_field_count() != 2 {
            return None;
        }
        let field = |i| unsafe { holder.get_aligned_pointer_from_internal_field(i, 0) };
        (field(MARK) == marker()).then(|| field(ID) as u64 >> 1)
    }

    /// The ArkTS value behind a wrapper.
    pub(crate) fn wrapped<'s>(&self, scope: &mut v8::PinScope<'s, '_>, object: v8::Local<'s, v8::Object>) -> Option<Value> {
        let id = self.wrapper_id(scope, object)?;
        let reference = self.imported.borrow().get(&id)?.value;
        Some(self.deref(reference))
    }

    /// A function calling the ArkTS one. Its prototype is `holder`, for the statics.
    fn callable<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        value: Value,
        holder: v8::Local<'s, v8::Object>,
    ) -> Option<v8::Local<'s, v8::Object>> {
        let function = v8::Function::builder(call).data(holder.into()).build(scope)?;
        if let Some(name) = self.named(value, c"name").filter(|n| self.kind(*n) == kind::STRING) {
            if let Ok(name) = self.to_v8(scope, name).and_then(|n| n.to_string(scope).ok_or(Failure::Pending)) {
                function.set_name(name);
            }
        }
        let base = function.get_prototype(scope)?;
        holder.set_prototype(scope, base);
        function.set_prototype(scope, holder.into());
        let key = v8::Local::new(scope, &self.wrapper_key);
        function.set_private(scope, key, holder.into());
        Some(function.into())
    }

    /// The V8 object of an ArkTS object or function: the same one while it's alive.
    pub(crate) fn wrap<'s>(&self, scope: &mut v8::PinScope<'s, '_>, value: Value, callable: bool) -> Outcome<v8::Local<'s, v8::Object>> {
        match self.id_of(value) {
            Some(id) if id < 0.0 => {
                if let Some(function) = self.original(scope, -id as u64) {
                    return Ok(function.into());
                }
            }
            Some(id) => {
                let existing = self.imported.borrow().get(&(id as u64)).and_then(|i| i.wrapper.to_local(scope));
                if let Some(object) = existing {
                    return Ok(object);
                }
            }
            None => {}
        }
        if !callable {
            if let Some(class) = self.under_construction(value) {
                return self.new_instance(scope, value, class);
            }
        }
        let (id, holder) = self.holder(scope, &self.object_template)?;
        let object = if callable { self.callable(scope, value, holder).ok_or(Failure::Pending)? } else { holder };
        self.import(scope, id, value, object, Role::Plain)?;
        Ok(object)
    }

    /// An object from `template` carrying a new id.
    pub(super) fn holder<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        template: &v8::Global<v8::ObjectTemplate>,
    ) -> Outcome<(u64, v8::Local<'s, v8::Object>)> {
        let holder = v8::Local::new(scope, template).new_instance(scope).ok_or(Failure::Pending)?;
        let id = self.next();
        // aligned pointers have a zero low bit
        holder.set_aligned_pointer_in_internal_field(ID, (id << 1) as usize as *mut c_void, 0);
        holder.set_aligned_pointer_in_internal_field(MARK, marker(), 0);
        Ok((id, holder))
    }

    /// Ties `object` to the ArkTS `value` as `id`.
    pub(super) fn import(&self, scope: &mut v8::PinScope, id: u64, value: Value, object: v8::Local<v8::Object>, role: Role) -> Outcome<()> {
        let reference = unsafe { get!(self, create_reference(value, 1)) }.ok_or_else(|| "referencing an ArkTS object failed".to_owned())?;
        let collected = self.collected.clone();
        let wrapper = v8::Weak::with_guaranteed_finalizer(scope, object, Box::new(move || collected.borrow_mut().push(id)));
        self.imported.borrow_mut().insert(id, Imported { value: reference, wrapper, role, pin: None });
        // externals can't be keys: they get a new wrapper each time
        if self.kind(value) != kind::EXTERNAL {
            self.set_id(value, id as f64);
        }
        Ok(())
    }
}
