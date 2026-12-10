//! Interop object internal fields, Smis: [0] kind | (type index + 1) << 2, [1] and [2]
//! the address's low and high halves, [3] owner. Aligned pointer fields would cost a
//! cppgc allocation per write since V8 15.

use crate::tagged;

pub const FIELDS: usize = 4;
/// Pointers without an owner leave out field 3: each embedder field takes 16 bytes,
/// copied whenever one is made (two per call of a C callback taking pointers).
pub const POINTER_FIELDS: usize = 3;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Pointer = 1,
    Reference = 2,
    Struct = 3,
}

extern "C" {
    fn v8__Object__GetInternalField(this: *const v8::Object, index: i32) -> *const usize;
    fn v8__Object__SetInternalField(this: *const v8::Object, index: i32, data: *const usize);
}

#[inline]
fn get(o: v8::Local<v8::Object>, i: usize) -> u32 {
    if tagged::raw_fields() {
        return unsafe { tagged::object_field(&o, i) };
    }
    unsafe { api_field(&o, i) }
}

#[inline]
fn set(o: v8::Local<v8::Object>, i: usize, v: u32) {
    if tagged::raw_fields() {
        return unsafe { tagged::set_object_field(&o, i, v) };
    }
    unsafe { set_api_field(&o, i, v) }
}

/// Field `i` read through the V8 API (a handle in the current scope).
pub(crate) unsafe fn api_field(o: &v8::Object, i: usize) -> u32 {
    let slot = unsafe { v8__Object__GetInternalField(o, i as i32) };
    if slot.is_null() {
        return 0;
    }
    tagged::smi_value(unsafe { *slot })
}

unsafe fn set_api_field(o: &v8::Object, i: usize, v: u32) {
    // SetInternalField reads the value from the handle slot it is given
    let slot = tagged::smi_value_word(v);
    unsafe { v8__Object__SetInternalField(o, i as i32, &slot) };
}

#[inline]
pub fn of(v: v8::Local<v8::Value>) -> Option<(v8::Local<v8::Object>, Kind)> {
    if !v.is_object() {
        return None;
    }
    let o = v8::Local::<v8::Object>::try_from(v).ok()?;
    let fields = o.internal_field_count();
    if fields != FIELDS && fields != POINTER_FIELDS {
        return None;
    }
    let kind = match get(o, 0) & 3 {
        1 => Kind::Pointer,
        2 if fields == FIELDS => Kind::Reference,
        3 if fields == FIELDS => Kind::Struct,
        _ => return None,
    };
    Some((o, kind))
}

#[inline]
pub fn is(v: v8::Local<v8::Value>, kind: Kind) -> Option<v8::Local<v8::Object>> {
    of(v).filter(|(_, k)| *k == kind).map(|(o, _)| o)
}

pub fn init<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    o: v8::Local<'s, v8::Object>,
    kind: Kind,
    address: usize,
    type_index: Option<u32>,
    owner: Option<v8::Local<'s, v8::Value>>,
) {
    set(o, 0, kind as u32 | type_bits(type_index));
    set_address(o, address);
    if o.internal_field_count() == FIELDS {
        let owner = owner.unwrap_or_else(|| v8::undefined(scope).into());
        o.set_internal_field(3, owner.into());
    } else {
        debug_assert!(owner.is_none(), "an owner needs a pointer with {FIELDS} fields");
    }
}

#[inline]
pub fn address(o: v8::Local<v8::Object>) -> usize {
    (get(o, 1) as u64 | (get(o, 2) as u64) << 32) as usize
}

#[inline]
pub fn set_address(o: v8::Local<v8::Object>, address: usize) {
    set(o, 1, address as u64 as u32);
    set(o, 2, ((address as u64) >> 32) as u32);
}

#[inline]
pub fn type_index(o: v8::Local<v8::Object>) -> Option<u32> {
    (get(o, 0) >> 2).checked_sub(1)
}

fn type_bits(type_index: Option<u32>) -> u32 {
    let bits = type_index.map_or(0, |i| i + 1);
    assert!(bits < 1 << 30, "too many interop types");
    bits << 2
}

pub fn set_type(o: v8::Local<v8::Object>, type_index: Option<u32>) {
    set(o, 0, get(o, 0) & 3 | type_bits(type_index));
}

/// Raw internal field `i` (a Smi) for other kinds of objects with internal fields.
pub fn field(o: v8::Local<v8::Object>, i: usize) -> u32 {
    get(o, i)
}

pub fn set_field(o: v8::Local<v8::Object>, i: usize, v: u32) {
    set(o, i, v)
}

pub fn owner<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    o: v8::Local<'s, v8::Object>,
) -> Option<v8::Local<'s, v8::Value>> {
    if o.internal_field_count() != FIELDS {
        return None;
    }
    let data = o.get_internal_field(scope, 3)?;
    let v = v8::Local::<v8::Value>::try_from(data).ok()?;
    (!v.is_undefined()).then_some(v)
}

pub fn set_owner<'s>(o: v8::Local<'s, v8::Object>, owner: v8::Local<'s, v8::Value>) {
    debug_assert_eq!(o.internal_field_count(), FIELDS);
    o.set_internal_field(3, owner.into());
}

extern "C" {
    // v8::Object::Clone(v8::Isolate*); Local<T> is trivial_abi, returned in a register
    #[link_name = "_ZN2v86Object5CloneEPNS_7IsolateE"]
    fn v8_object_clone(
        this: *const v8::Object,
        isolate: v8::UnsafeRawIsolatePtr,
    ) -> *const v8::Object;
}

/// Shallow copy, internal fields included.
#[inline]
pub fn clone<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    o: v8::Local<'s, v8::Object>,
) -> Option<v8::Local<'s, v8::Object>> {
    unsafe { clone_slot(scope, &*o) }
}

/// [`clone`] of the object in a handle slot (a Local's or a Global's).
#[inline]
unsafe fn clone_slot<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    slot: *const v8::Object,
) -> Option<v8::Local<'s, v8::Object>> {
    unsafe {
        let p = v8_object_clone(slot, scope.as_raw_isolate_ptr());
        std::mem::transmute::<*const v8::Object, Option<v8::Local<'s, v8::Object>>>(p)
    }
}

/// Instances of one interop template, copied from a prototype instance: several times
/// cheaper than `ObjectTemplate::NewInstance`.
pub struct Factory {
    template: v8::Global<v8::ObjectTemplate>,
    _prototype: Option<v8::Global<v8::Object>>,
    /// handle slot of `_prototype`, stable while it lives
    proto_slot: *const v8::Object,
    kind: Kind,
    type_index: Option<u32>,
    /// prototype of instances made from the template, when not the template's
    instance_proto: Option<v8::Global<v8::Object>>,
}

impl Factory {
    pub fn new<'s>(
        scope: &mut v8::PinScope<'s, '_>,
        template: v8::Local<'s, v8::ObjectTemplate>,
        kind: Kind,
        type_index: Option<u32>,
    ) -> Self {
        let prototype = template.new_instance(scope).and_then(|o| {
            init(scope, o, kind, 0, type_index, None);
            // a copy must not share field storage with its source (e.g. a V8 sandbox build)
            let copy = clone(scope, o)?;
            set_address(copy, 1);
            (address(o) == 0 && address(copy) == 1 && of(copy.into()).map(|c| c.1) == Some(kind))
                .then(|| v8::Global::new(scope, o))
        });
        let proto_slot = prototype.as_ref().map_or(std::ptr::null(), |p| {
            // SAFETY: the Global belongs to this isolate and lives as long as the factory
            unsafe { v8::Handle::get_unchecked(p) as *const v8::Object }
        });
        Factory {
            template: v8::Global::new(scope, template),
            _prototype: prototype,
            proto_slot,
            kind,
            type_index,
            instance_proto: None,
        }
    }

    /// Gives the instances `proto` as their prototype.
    pub fn set_prototype<'s>(&mut self, scope: &mut v8::PinScope<'s, '_>, proto: v8::Local<'s, v8::Object>) {
        if let Some(p) = &self._prototype {
            // copies take the prototype instance's map
            v8::Local::new(scope, p).set_prototype(scope, proto.into());
        }
        self.instance_proto = Some(v8::Global::new(scope, proto));
    }

    /// Handle slot of the prototype instance (null without one).
    pub fn prototype_slot(&self) -> *const usize {
        self.proto_slot as *const usize
    }

    /// [`Self::make`] without a scope, for API callbacks: a handle in the callback's
    /// handle scope, or `None` without a prototype instance or raw field writes.
    #[inline]
    pub unsafe fn make_in_callback(
        &self,
        isolate: v8::UnsafeRawIsolatePtr,
        address: usize,
    ) -> Option<*const v8::Object> {
        if self.proto_slot.is_null() || !tagged::raw_fields() {
            return None;
        }
        let o = unsafe { v8_object_clone(self.proto_slot, isolate) };
        if o.is_null() {
            return None;
        }
        unsafe { tagged::set_object_address(&*o, address) };
        Some(o)
    }

    #[inline]
    pub fn make<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        address: usize,
        owner: Option<v8::Local<'s, v8::Value>>,
    ) -> Option<v8::Local<'s, v8::Object>> {
        if !self.proto_slot.is_null() {
            let o = unsafe { clone_slot(scope, self.proto_slot) }?;
            set_address(o, address);
            if let Some(owner) = owner {
                set_owner(o, owner);
            }
            return Some(o);
        }
        let o = v8::Local::new(scope, &self.template).new_instance(scope)?;
        if let Some(proto) = &self.instance_proto {
            let proto = v8::Local::new(scope, proto);
            o.set_prototype(scope, proto.into());
        }
        init(scope, o, self.kind, address, self.type_index, owner);
        Some(o)
    }
}
