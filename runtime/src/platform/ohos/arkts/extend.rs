//! JS classes extending ArkTS ones. Each has an ArkTS class whose methods run the JS ones, and
//! its instances are ArkTS objects of that class. Their V8 objects have the JS fields.

use super::object::*;
use super::*;

const COLLECTED: &str = "the JavaScript part of this object was collected: keep a reference to it";

type BoolResult<'a> = v8::ReturnValue<'a, v8::Boolean>;

/// Assigns a property ArkTS has. False for a field of the JS class only.
fn assign<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    object: v8::Local<'s, v8::Object>,
    key: Name<'s>,
    value: v8::Local<'s, v8::Value>,
) -> Outcome<bool> {
    let Some(bridge) = bridge_of(scope) else { return Ok(false) };
    let ark = bridge.clone();
    let _ark = ark.scope();
    let Some(a) = access(scope, object, bridge, key) else { return Ok(false) };
    if unsafe { get!(ark, has_property(a.object, a.key)) } != Some(true) {
        return Ok(false);
    }
    let own = v8::Local::<v8::Function>::try_from(value).ok().filter(|f| ark.wrapped(scope, (*f).into()).is_none());
    let converted = match own {
        // weak: it often refers to the object
        Some(f) => ark.export(Target::Field(v8::Weak::new(scope, f)))?.1,
        None => ark.to_ark(scope, value)?,
    };
    if unsafe { (ark.api.set_property)(ark.env, a.object, a.key, converted) } != 0 {
        return Err(ark.rethrow(scope, "setting an ArkTS property"));
    }
    if own.is_some() || object.get_real_named_property_attributes(scope, key).is_some() {
        let getter = v8::Function::builder(field).data(value).build(scope).ok_or(Failure::Pending)?;
        let setter = v8::Function::builder(set_field).data(key.into()).build(scope).ok_or(Failure::Pending)?;
        let mut accessor = v8::PropertyDescriptor::new_from_get_set(getter.into(), setter.into());
        accessor.set_configurable(true);
        accessor.set_enumerable(true);
        object.define_property(scope, key, &accessor).ok_or(Failure::Pending)?;
    }
    Ok(true)
}

fn field<'s>(_: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    rv.set(args.data());
}

fn set_field<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, _: Rv<'s>) {
    if let Ok(key) = v8::Local::<v8::Name>::try_from(args.data()) {
        if let Err(e) = assign(scope, args.this(), key, args.get(0)) {
            fail(scope, e);
        }
    }
}

fn intercepted(scope: &mut v8::PinScope, result: Outcome<bool>) -> v8::Intercepted {
    match result {
        Ok(false) => v8::Intercepted::kNo,
        Ok(true) => v8::Intercepted::kYes,
        Err(e) => {
            fail(scope, e);
            v8::Intercepted::kYes
        }
    }
}

/// Whether the JS class or V8 has `key`: a field, or a member of a prototype.
fn is_js<'s>(scope: &mut v8::PinScope<'s, '_>, object: v8::Local<'s, v8::Object>, key: Name<'s>) -> bool {
    object.get_real_named_property_attributes(scope, key).is_some()
}

fn js_getter<'s>(scope: &mut v8::PinScope<'s, '_>, key: Name<'s>, args: PropertyArgs<'s>, rv: v8::ReturnValue<'_, v8::Value>) -> v8::Intercepted {
    if is_js(scope, args.holder(), key) {
        return v8::Intercepted::kNo;
    }
    getter(scope, key, args, rv)
}

fn js_query<'s>(scope: &mut v8::PinScope<'s, '_>, key: Name<'s>, args: PropertyArgs<'s>, rv: v8::ReturnValue<'_, v8::Integer>) -> v8::Intercepted {
    if is_js(scope, args.holder(), key) {
        return v8::Intercepted::kNo;
    }
    query(scope, key, args, rv)
}

fn js_deleter<'s>(scope: &mut v8::PinScope<'s, '_>, key: Name<'s>, args: PropertyArgs<'s>, rv: BoolResult) -> v8::Intercepted {
    if is_js(scope, args.holder(), key) {
        return v8::Intercepted::kNo;
    }
    deleter(scope, key, args, rv)
}

/// Whether assigning `key` is up to V8: for a field, or an accessor of a prototype.
fn assigned_by_js<'s>(scope: &mut v8::PinScope<'s, '_>, object: v8::Local<'s, v8::Object>, key: Name<'s>) -> bool {
    if object.has_real_named_property(scope, key) == Some(true) {
        return true;
    }
    if !is_js(scope, object, key) {
        return false;
    }
    let mut current = object.get_prototype(scope).and_then(|p| v8::Local::<v8::Object>::try_from(p).ok());
    while let Some(o) = current {
        if o.has_real_named_property(scope, key) == Some(true) {
            let descriptor = o.get_own_property_descriptor(scope, key);
            let descriptor = descriptor.and_then(|d| v8::Local::<v8::Object>::try_from(d).ok());
            let value = v8::String::new(scope, "value").unwrap();
            return descriptor.is_some_and(|d| d.has_own_property(scope, value.into()) != Some(true));
        }
        current = o.get_prototype(scope).and_then(|p| v8::Local::<v8::Object>::try_from(p).ok());
    }
    false
}

fn setter<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    key: Name<'s>,
    value: v8::Local<'s, v8::Value>,
    args: PropertyArgs<'s>,
    _: BoolResult,
) -> v8::Intercepted {
    if assigned_by_js(scope, args.holder(), key) {
        return v8::Intercepted::kNo;
    }
    let result = assign(scope, args.holder(), key, value);
    intercepted(scope, result)
}

fn index_setter<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    index: u32,
    value: v8::Local<'s, v8::Value>,
    args: PropertyArgs<'s>,
    rv: BoolResult,
) -> v8::Intercepted {
    let key = index_key(scope, index);
    setter(scope, key, value, args, rv)
}

/// Class fields.
fn definer<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    key: Name<'s>,
    descriptor: &v8::PropertyDescriptor,
    args: PropertyArgs<'s>,
    _: BoolResult,
) -> v8::Intercepted {
    if !descriptor.has_value() {
        return v8::Intercepted::kNo;
    }
    let value = v8::Local::new(scope, descriptor.value());
    let result = assign(scope, args.holder(), key, value);
    intercepted(scope, result)
}

pub(super) fn template(scope: &mut v8::PinScope) -> v8::Global<v8::ObjectTemplate> {
    let template = v8::ObjectTemplate::new(scope);
    template.set_internal_field_count(2);
    template.set_named_property_handler(
        v8::NamedPropertyHandlerConfiguration::new()
            .getter(js_getter)
            .setter(setter)
            .query(js_query)
            .deleter(js_deleter)
            .enumerator(enumerator)
            .definer(definer),
    );
    template.set_indexed_property_handler(
        v8::IndexedPropertyHandlerConfiguration::new()
            .getter(index_getter)
            .setter(index_setter),
    );
    v8::Global::new(scope, template)
}

/// arktsMethods(methods): a prototype with them for `super`. They aren't real properties, which
/// `is_js` would take for the JS class's.
pub(super) fn methods<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    fn method<'s>(scope: &mut v8::PinScope<'s, '_>, key: Name<'s>, args: PropertyArgs<'s>, mut rv: v8::ReturnValue<'_, v8::Value>) -> v8::Intercepted {
        let value = v8::Local::<v8::Object>::try_from(args.data()).ok().and_then(|m| m.get(scope, key.into()));
        match value.filter(|v| !v.is_undefined()) {
            Some(v) => {
                rv.set(v);
                v8::Intercepted::kYes
            }
            None => v8::Intercepted::kNo,
        }
    }
    let template = v8::ObjectTemplate::new(scope);
    template.set_named_property_handler(
        v8::NamedPropertyHandlerConfiguration::new().getter(method).data(args.get(0)),
    );
    if let Some(object) = template.new_instance(scope) {
        rv.set(object.into());
    }
}

/// `value instanceof class` as V8 does it.
pub(super) fn in_prototype_chain<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    value: v8::Local<'s, v8::Value>,
    class: v8::Local<'s, v8::Object>,
) -> bool {
    let key = v8::String::new(scope, "prototype").unwrap();
    let Some(prototype) = class.get(scope, key.into()).filter(|p| p.is_object()) else { return false };
    let mut current = v8::Local::<v8::Object>::try_from(value).ok().and_then(|o| o.get_prototype(scope));
    while let Some(p) = current {
        if p.strict_equals(prototype) {
            return true;
        }
        current = v8::Local::<v8::Object>::try_from(p).ok().and_then(|o| o.get_prototype(scope));
    }
    false
}

/// arktsGlobal(): ArkTS's globalThis
pub(super) fn global<'s>(scope: &mut v8::PinScope<'s, '_>, _: Args<'s>, rv: Rv<'s>) {
    with_bridge(scope, rv, |scope, bridge| {
        let _ark = bridge.scope();
        let global = unsafe { get!(bridge, get_global()) }.ok_or_else(|| "no ArkTS global".to_owned())?;
        Ok(bridge.wrap(scope, global, false)?.into())
    });
}

/// arktsDefine(class, isStatic, key, value, get, set): a member of the class's ArkTS side
pub(super) fn define<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, rv: Rv<'s>) {
    with_bridge(scope, rv, |scope, bridge| {
        let _ark = bridge.scope();
        let failed = || Failure::Message("defining an ArkTS member failed".into());
        let class = v8::Local::<v8::Object>::try_from(args.get(0)).map_err(|_| failed())?;
        let is_static = args.get(1).is_true();
        let key = v8::Local::<v8::Name>::try_from(args.get(2)).map_err(|_| failed())?;
        let undefined = v8::undefined(scope).into();
        // symbols ArkTS doesn't share
        let Some(a) = access(scope, class, bridge_of(scope).ok_or_else(failed)?, key) else { return Ok(undefined) };
        let target = if is_static { a.object } else { bridge.named(a.object, c"prototype").ok_or_else(failed)? };
        let mut members = [None; 3];
        for (i, member) in members.iter_mut().enumerate() {
            let Ok(function) = v8::Local::<v8::Function>::try_from(args.get(i as i32 + 3)) else { continue };
            let target = Target::Method { function: v8::Global::new(scope, function), is_static };
            *member = Some(bridge.export(target)?.1);
        }
        if bridge.define(target, a.key, members).is_none() {
            return Err(bridge.rethrow(scope, "defining an ArkTS member"));
        }
        Ok(undefined)
    });
}

/// arktsRelease(object): drops what `Bridge::pin` holds
pub(super) fn release<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, rv: Rv<'s>) {
    with_bridge(scope, rv, |scope, bridge| {
        if let Ok(object) = v8::Local::<v8::Object>::try_from(args.get(0)) {
            if let Some(id) = bridge.wrapper_id(scope, object) {
                if let Some(i) = bridge.imported.borrow_mut().get_mut(&id).filter(|i| i.role == Role::Instance) {
                    i.pin = None;
                }
            }
        }
        Ok(v8::undefined(scope).into())
    });
}

impl Bridge {
    pub(super) fn class_value(&self, class: u64) -> Value {
        let reference = self.imported.borrow().get(&class).map(|c| c.value);
        reference.map_or_else(|| self.undefined(), |r| self.deref(r))
    }

    /// The id of the ArkTS class of `class`, made on first use. None unless it extends one.
    pub(super) fn class<'s>(&self, scope: &mut v8::PinScope<'s, '_>, class: v8::Local<'s, v8::Function>) -> Outcome<Option<u64>> {
        if let Some(id) = self.wrapper_id(scope, class.into()) {
            return Ok(Some(id));
        }
        let object: v8::Local<v8::Object> = class.into();
        let Some(base) = object.get_prototype(scope).and_then(|p| v8::Local::<v8::Function>::try_from(p).ok()) else {
            return Ok(None);
        };
        let Some(base_id) = self.class(scope, base)? else { return Ok(None) };
        let base_role = self.imported.borrow().get(&base_id).map(|b| b.role);

        let (id, holder) = self.holder(scope, &self.object_template)?;
        let export = self.next();
        let name = class.get_name(scope).to_rust_string_lossy(scope);
        let value = self.ark.class(&name, export, invoked);
        let value = value.ok_or_else(|| "creating an ArkTS class failed".to_owned())?;
        let target = Rc::new(Target::Class(v8::Global::new(scope, class)));
        self.exported.borrow_mut().insert(export, Exported { target, reference: null_mut() });
        self.import(scope, id, value, object, Role::Class)?;
        if let Some(i) = self.imported.borrow_mut().get_mut(&id) {
            i.pin = Some(v8::Global::new(scope, object));
        }
        let key = v8::Local::new(scope, &self.wrapper_key);
        class.set_private(scope, key, holder.into());

        let global = scope.get_current_context().global(scope);
        let hook = v8::String::new(scope, "__nsArktsExtend").unwrap();
        let hook = global.get(scope, hook.into()).ok_or(Failure::Pending)?;
        let hook = v8::Local::<v8::Function>::try_from(hook).map_err(|_| "no ArkTS host".to_owned())?;
        let is_arkts = v8::Boolean::new(scope, base_role == Some(Role::Plain));
        if hook.call(scope, global.into(), &[class.into(), base.into(), is_arkts.into()]).is_none() {
            class.delete_private(scope, key);
            return Err(Failure::Pending);
        }
        Ok(Some(id))
    }

    /// `super(...)` of a JS class: runs the ArkTS constructor for an instance of `class`.
    pub(super) fn construct<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        base: Value,
        class: u64,
        values: &[Value],
    ) -> Outcome<v8::Local<'s, v8::Value>> {
        self.constructing.borrow_mut().push(class);
        let object = self.ark.construct(base, values, self.class_value(class));
        let result = match object {
            Some(object) => self.to_v8(scope, object),
            None => Err(self.rethrow(scope, "the ArkTS constructor")),
        };
        self.constructing.borrow_mut().pop();
        result
    }

    /// The class of `value` while its ArkTS constructor runs.
    pub(super) fn under_construction(&self, value: Value) -> Option<u64> {
        let classes = self.constructing.borrow().clone();
        classes.into_iter().rev().find(|c| unsafe { get!(self, instance_of(value, self.class_value(*c))) } == Some(true))
    }

    pub(super) fn new_instance<'s>(&self, scope: &mut v8::PinScope<'s, '_>, value: Value, class: u64) -> Outcome<v8::Local<'s, v8::Object>> {
        let (id, object) = self.holder(scope, &self.instance_template)?;
        let constructor = self.imported.borrow().get(&class).and_then(|c| c.wrapper.to_local(scope)).ok_or(Failure::Pending)?;
        let key = v8::String::new(scope, "prototype").unwrap();
        let prototype = constructor.get(scope, key.into()).ok_or(Failure::Pending)?;
        object.set_prototype(scope, prototype);
        self.import(scope, id, value, object, Role::Instance)?;
        Ok(object)
    }

    /// The JS object ArkTS calls a method on.
    pub(super) fn instance<'s>(&self, scope: &mut v8::PinScope<'s, '_>, value: Value) -> Outcome<v8::Local<'s, v8::Object>> {
        let object = self.wrap(scope, value, false)?;
        let id = self.wrapper_id(scope, object);
        let role = id.and_then(|id| self.imported.borrow().get(&id).map(|i| i.role));
        if role != Some(Role::Instance) {
            return Err(Failure::Message(COLLECTED.into()));
        }
        Ok(object)
    }

    /// ArkTS may keep `object` from now on: so must we, as V8 can't see that.
    pub(super) fn pin<'s>(&self, scope: &mut v8::PinScope<'s, '_>, object: v8::Local<'s, v8::Object>) {
        let Some(id) = self.wrapper_id(scope, object) else { return };
        if let Some(i) = self.imported.borrow_mut().get_mut(&id) {
            if i.role == Role::Instance && i.pin.is_none() {
                i.pin = Some(v8::Global::new(scope, object));
            }
        }
    }
}
