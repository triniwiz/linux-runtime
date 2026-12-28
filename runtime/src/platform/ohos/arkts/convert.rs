//! Values between V8 and ArkTS.

use super::*;
use std::ffi::c_int;

/// (napi_typedarray_type, element size)
fn typed_array_kind(view: v8::Local<v8::TypedArray>) -> Option<(c_int, usize)> {
    Some(match () {
        _ if view.is_int8_array() => (0, 1),
        _ if view.is_uint8_array() => (1, 1),
        _ if view.is_uint8_clamped_array() => (2, 1),
        _ if view.is_int16_array() => (3, 2),
        _ if view.is_uint16_array() => (4, 2),
        _ if view.is_int32_array() => (5, 4),
        _ if view.is_uint32_array() => (6, 4),
        _ if view.is_float32_array() => (7, 4),
        _ if view.is_float64_array() => (8, 8),
        _ if view.is_big_int64_array() => (9, 8),
        _ if view.is_big_uint64_array() => (10, 8),
        _ => return None,
    })
}

fn typed_array<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    kind: c_int,
    buffer: v8::Local<'s, v8::ArrayBuffer>,
) -> Option<v8::Local<'s, v8::Value>> {
    let bytes = buffer.byte_length();
    macro_rules! view {
        ($ty:ident, $size:literal) => {
            v8::$ty::new(scope, buffer, 0, bytes / $size)?.into()
        };
    }
    Some(match kind {
        0 => view!(Int8Array, 1),
        1 => view!(Uint8Array, 1),
        2 => view!(Uint8ClampedArray, 1),
        3 => view!(Int16Array, 2),
        4 => view!(Uint16Array, 2),
        5 => view!(Int32Array, 4),
        6 => view!(Uint32Array, 4),
        7 => view!(Float32Array, 4),
        8 => view!(Float64Array, 8),
        9 => view!(BigInt64Array, 8),
        10 => view!(BigUint64Array, 8),
        _ => return None,
    })
}

type Seen<'s> = Vec<(v8::Local<'s, v8::Object>, Value)>;

fn settle<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, resolved: bool) {
    let Some(bridge) = state(scope).platform.arkts.borrow().clone() else { return };
    let deferred = crate::tagged::external_value(args.data());
    let _ark = bridge.scope();
    let value = bridge.to_ark(scope, args.get(0)).unwrap_or_else(|_| bridge.undefined());
    unsafe {
        match resolved {
            true => (bridge.api.resolve_deferred)(bridge.env, deferred, value),
            false => (bridge.api.reject_deferred)(bridge.env, deferred, value),
        }
    };
}

fn resolve_deferred<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, _: Rv<'s>) {
    settle(scope, args, true);
}

fn reject_deferred<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, _: Rv<'s>) {
    settle(scope, args, false);
}

impl Bridge {
    pub(crate) fn to_ark<'s>(&self, scope: &mut v8::PinScope<'s, '_>, value: v8::Local<'s, v8::Value>) -> Outcome<Value> {
        self.write(scope, value, &mut Vec::new())
    }

    fn made(&self, value: Option<Value>) -> Outcome<Value> {
        value.ok_or_else(|| Failure::Message("creating an ArkTS value failed".into()))
    }

    pub(crate) fn string(&self, scope: &mut v8::PinScope, text: v8::Local<v8::String>) -> Outcome<Value> {
        let mut units = vec![0u16; text.length()];
        text.write_v2(scope, 0, &mut units, v8::WriteFlags::empty());
        self.made(self.utf16(units))
    }

    fn write<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        value: v8::Local<'s, v8::Value>,
        seen: &mut Seen<'s>,
    ) -> Outcome<Value> {
        if value.is_undefined() {
            return Ok(self.undefined());
        }
        if value.is_null() {
            return self.made(unsafe { get!(self, get_null()) });
        }
        if value.is_boolean() {
            return self.made(unsafe { get!(self, get_boolean(value.is_true())) });
        }
        if let Ok(n) = v8::Local::<v8::Number>::try_from(value) {
            return self.made(unsafe { get!(self, create_double(n.value())) });
        }
        if let Ok(s) = v8::Local::<v8::String>::try_from(value) {
            return self.string(scope, s);
        }
        if let Ok(b) = v8::Local::<v8::BigInt>::try_from(value) {
            let mut words = vec![0; b.word_count()];
            let (negative, words) = b.to_words_array(&mut words);
            return self.made(unsafe { get!(self, create_bigint(negative as c_int, words.len(), words.as_ptr())) });
        }
        let Ok(object) = v8::Local::<v8::Object>::try_from(value) else {
            return Err(Failure::Message("symbols can't be passed to ArkTS".into()));
        };
        if let Some(value) = self.wrapped(scope, object) {
            self.pin(scope, object);
            return Ok(value);
        }
        if let Some((_, value)) = seen.iter().find(|(o, _)| o.strict_equals(object.into())) {
            return Ok(*value);
        }
        if let Ok(f) = v8::Local::<v8::Function>::try_from(value) {
            return self.function(scope, f);
        }
        if let Ok(p) = v8::Local::<v8::Promise>::try_from(value) {
            return self.promise(scope, p);
        }
        if let Ok(d) = v8::Local::<v8::Date>::try_from(value) {
            return self.made(unsafe { get!(self, create_date(d.value_of())) });
        }
        if let Ok(b) = v8::Local::<v8::ArrayBuffer>::try_from(value) {
            let data = b.data().map_or(null_mut(), |p| p.as_ptr());
            return self.made(unsafe { self.buffer(data, b.byte_length()) });
        }
        if let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(value) {
            let (data, length) = (view.data(), view.byte_length());
            let buffer = self.made(unsafe { self.buffer(data, length) })?;
            return self.made(unsafe {
                match v8::Local::<v8::TypedArray>::try_from(value).ok().and_then(typed_array_kind) {
                    Some((kind, size)) => get!(self, create_typedarray(kind, length / size, buffer, 0)),
                    None => get!(self, create_dataview(length, buffer, 0)),
                }
            });
        }
        if value.is_native_error() {
            return self.error(scope, object);
        }
        if let Ok(array) = v8::Local::<v8::Array>::try_from(value) {
            let result = self.made(unsafe { get!(self, create_array(array.length() as usize)) })?;
            seen.push((object, result));
            for i in 0..array.length() {
                let item = array.get_index(scope, i).ok_or(Failure::Pending)?;
                let item = self.write(scope, item, seen)?;
                unsafe { (self.api.set_element)(self.env, result, i, item) };
            }
            return Ok(result);
        }
        self.record(scope, object, seen)
    }

    /// Copies an object: its enumerable properties, and the methods of its class. Functions keep
    /// it as `this`.
    fn record<'s>(&self, scope: &mut v8::PinScope<'s, '_>, object: v8::Local<'s, v8::Object>, seen: &mut Seen<'s>) -> Outcome<Value> {
        let result = self.made(unsafe { get!(self, create_object()) })?;
        seen.push((object, result));
        let object_prototype = v8::Object::new(scope).get_prototype(scope);
        let mut done: Vec<v8::Local<v8::Value>> = Vec::new();
        let mut source = Some(object);
        while let Some(current) = source {
            let own = current.strict_equals(object.into());
            let names = if own {
                current.get_own_property_names(scope, Default::default())
            } else {
                let all = v8::GetPropertyNamesArgsBuilder::new().property_filter(v8::PropertyFilter::SKIP_SYMBOLS).build();
                current.get_own_property_names(scope, all)
            };
            let names = names.ok_or(Failure::Pending)?;
            for i in 0..names.length() {
                let key = names.get_index(scope, i).ok_or(Failure::Pending)?;
                if done.iter().any(|k| k.strict_equals(key)) {
                    continue;
                }
                if !own && key.to_rust_string_lossy(scope) == "constructor" {
                    continue;
                }
                let value = object.get(scope, key).ok_or(Failure::Pending)?;
                let value = match v8::Local::<v8::Function>::try_from(value) {
                    Ok(function) if self.wrapped(scope, function.into()).is_none() => {
                        let target = Target::Call {
                            function: v8::Global::new(scope, function),
                            this: Some(v8::Global::new(scope, object)),
                        };
                        self.export(target)?.1
                    }
                    _ if !own => continue,
                    _ => self.write(scope, value, seen)?,
                };
                done.push(key);
                let key = key.to_string(scope).ok_or(Failure::Pending)?;
                let key = self.string(scope, key)?;
                unsafe { (self.api.set_property)(self.env, result, key, value) };
            }
            source = current
                .get_prototype(scope)
                .filter(|p| object_prototype.is_none_or(|o| !p.strict_equals(o)))
                .and_then(|p| v8::Local::<v8::Object>::try_from(p).ok());
        }
        Ok(result)
    }

    fn error<'s>(&self, scope: &mut v8::PinScope<'s, '_>, error: v8::Local<'s, v8::Object>) -> Outcome<Value> {
        let mut property = |name: &str| {
            let key = v8::String::new(scope, name).unwrap();
            let value = error.get(scope, key.into()).ok_or(Failure::Pending)?;
            self.to_ark(scope, value)
        };
        let (message, code, stack) = (property("message")?, property("code")?, property("stack")?);
        self.made(self.ark.error(message, code, stack))
    }

    /// The same ArkTS function each time, so listeners can be removed again.
    fn function<'s>(&self, scope: &mut v8::PinScope<'s, '_>, function: v8::Local<'s, v8::Function>) -> Outcome<Value> {
        let key = v8::Local::new(scope, &self.export_key);
        if let Some(id) = function.get_private(scope, key).and_then(|v| v8::Local::<v8::Number>::try_from(v).ok()) {
            if let Some(value) = self.exported_value(id.value() as u64) {
                return Ok(value);
            }
        }
        if let Some(class) = self.class(scope, function)? {
            return Ok(self.class_value(class));
        }
        let target = Target::Call { function: v8::Global::new(scope, function), this: None };
        let (id, value) = self.export(target)?;
        let id = v8::Number::new(scope, id as f64);
        function.set_private(scope, key, id.into());
        Ok(value)
    }

    fn promise<'s>(&self, scope: &mut v8::PinScope<'s, '_>, promise: v8::Local<'s, v8::Promise>) -> Outcome<Value> {
        let mut deferred = null_mut();
        let result = self.made(unsafe { get!(self, create_promise(&mut deferred)) })?;
        let data = v8::External::new(scope, deferred);
        let resolve = v8::Function::builder(resolve_deferred).data(data.into()).build(scope);
        let reject = v8::Function::builder(reject_deferred).data(data.into()).build(scope);
        let (Some(resolve), Some(reject)) = (resolve, reject) else {
            return Err(Failure::Pending);
        };
        promise.then2(scope, resolve, reject).ok_or(Failure::Pending)?;
        Ok(result)
    }

    pub(crate) fn to_v8<'s>(&self, scope: &mut v8::PinScope<'s, '_>, value: Value) -> Outcome<v8::Local<'s, v8::Value>> {
        let failed = || Failure::Message("reading an ArkTS value failed".into());
        unsafe {
            Ok(match self.kind(value) {
                kind::UNDEFINED => v8::undefined(scope).into(),
                kind::NULL => v8::null(scope).into(),
                kind::BOOLEAN => v8::Boolean::new(scope, get!(self, get_bool(value)).ok_or_else(failed)?).into(),
                kind::NUMBER => v8::Number::new(scope, get!(self, get_double(value)).ok_or_else(failed)?).into(),
                kind::STRING => self.read_string(scope, value).ok_or_else(failed)?.into(),
                kind::BIGINT => {
                    let (negative, words) = self.read_bigint(value);
                    v8::BigInt::new_from_words(scope, negative, &words).ok_or_else(failed)?.into()
                }
                kind::SYMBOL => return Err(Failure::Message("ArkTS symbols can't be read".into())),
                kind::FUNCTION => self.wrap(scope, value, true)?.into(),
                kind::EXTERNAL => self.wrap(scope, value, false)?.into(),
                _ => return self.read_object(scope, value),
            })
        }
    }

    unsafe fn read_string<'s>(&self, scope: &mut v8::PinScope<'s, '_>, value: Value) -> Option<v8::Local<'s, v8::String>> {
        v8::String::new_from_two_byte(scope, &self.read_utf16(value), v8::NewStringType::Normal)
    }

    unsafe fn read_object<'s>(&self, scope: &mut v8::PinScope<'s, '_>, value: Value) -> Outcome<v8::Local<'s, v8::Value>> {
        let copy = |scope: &mut v8::PinScope<'s, '_>, data: *mut c_void, length: usize| {
            let buffer = v8::ArrayBuffer::new(scope, length);
            if let (Some(target), false) = (buffer.data(), data.is_null()) {
                std::ptr::copy_nonoverlapping(data as *const u8, target.as_ptr() as *mut u8, length);
            }
            buffer
        };
        if get!(self, is_array(value)) == Some(true) {
            let length = get!(self, get_array_length(value)).unwrap_or(0);
            let mut items = Vec::with_capacity(length as usize);
            for i in 0..length {
                let item = get!(self, get_element(value, i)).ok_or_else(|| self.rethrow(scope, "reading an array"))?;
                items.push(self.to_v8(scope, item)?);
            }
            return Ok(v8::Array::new_with_elements(scope, &items).into());
        }
        if get!(self, is_promise(value)) == Some(true) {
            return self.await_promise(scope, value);
        }
        if let Some(Bytes { data, length, view }) = self.bytes(value) {
            let buffer = copy(scope, data, length);
            return match view {
                View::Buffer => Ok(buffer.into()),
                View::Data => Ok(v8::DataView::new(scope, buffer, 0, length).into()),
                View::Typed(kind) => typed_array(scope, kind, buffer).ok_or(Failure::Pending),
            };
        }
        if get!(self, is_date(value)) == Some(true) {
            let time = get!(self, get_date(value)).unwrap_or(f64::NAN);
            return Ok(v8::Date::new(scope, time).ok_or(Failure::Pending)?.into());
        }
        if get!(self, is_error(value)) == Some(true) {
            return self.read_error(scope, value);
        }
        Ok(self.wrap(scope, value, false)?.into())
    }

    /// An Error with the ArkTS one's message, `code` and `name`, and its stack as `arktsStack`.
    unsafe fn read_error<'s>(&self, scope: &mut v8::PinScope<'s, '_>, value: Value) -> Outcome<v8::Local<'s, v8::Value>> {
        let message = match self.named(value, c"message") {
            Some(m) if self.kind(m) == kind::STRING => self.read_string(scope, m),
            _ => None,
        };
        let message = message.unwrap_or_else(|| v8::String::empty(scope));
        let error = v8::Exception::error(scope, message);
        let object = v8::Local::<v8::Object>::try_from(error).map_err(|_| Failure::Pending)?;
        for (to, v) in self.error_properties(value) {
            let v = self.to_v8(scope, v)?;
            let key = v8::String::new(scope, to).unwrap();
            object.create_data_property(scope, key.into(), v);
        }
        Ok(error)
    }

    fn await_promise<'s>(&self, scope: &mut v8::PinScope<'s, '_>, promise: Value) -> Outcome<v8::Local<'s, v8::Value>> {
        let resolver = v8::PromiseResolver::new(scope).ok_or(Failure::Pending)?;
        let then = self.named(promise, c"then").ok_or_else(|| "not an ArkTS promise".to_owned())?;
        let callback = |reject| {
            let resolver = v8::Global::new(scope, resolver);
            self.export(Target::Settle { resolver, reject }).map(|(_, f)| f)
        };
        let args = [callback(false)?, callback(true)?];
        self.call_function(then, promise, &args)
            .ok_or_else(|| self.rethrow(scope, "awaiting an ArkTS promise"))?;
        Ok(resolver.get_promise(scope).into())
    }

    pub(super) fn run<'s>(&self, scope: &mut v8::PinScope<'s, '_>, target: &Target, received: &Received, construct: bool) -> Outcome<Value> {
        let args = &received.args;
        match target {
            Target::Method { function, is_static } => {
                let this = match is_static {
                    true => self.to_v8(scope, received.this)?,
                    false => self.instance(scope, received.this)?.into(),
                };
                let args = args.iter().map(|a| self.to_v8(scope, *a)).collect::<Outcome<Vec<_>>>()?;
                let function = v8::Local::new(scope, function);
                let result = function.call(scope, this, &args).ok_or(Failure::Pending)?;
                self.to_ark(scope, result)
            }
            Target::Field(function) => {
                let function = function.to_local(scope).ok_or_else(|| "the function's object was collected".to_owned())?;
                let this = self.to_v8(scope, received.this)?;
                let args = args.iter().map(|a| self.to_v8(scope, *a)).collect::<Outcome<Vec<_>>>()?;
                let result = function.call(scope, this, &args).ok_or(Failure::Pending)?;
                self.to_ark(scope, result)
            }
            Target::Class(class) => {
                if !construct {
                    return Err(Failure::Message("a class can only be called with 'new'".into()));
                }
                let args = args.iter().map(|a| self.to_v8(scope, *a)).collect::<Outcome<Vec<_>>>()?;
                let class = v8::Local::new(scope, class);
                let object = class.new_instance(scope, &args).ok_or(Failure::Pending)?;
                self.to_ark(scope, object.into())
            }
            Target::Call { function, this } => {
                let args = args.iter().map(|a| self.to_v8(scope, *a)).collect::<Outcome<Vec<_>>>()?;
                let function = v8::Local::new(scope, function);
                let this = match this {
                    Some(this) => v8::Local::new(scope, this).into(),
                    None => v8::undefined(scope).into(),
                };
                let result = function.call(scope, this, &args).ok_or(Failure::Pending)?;
                self.to_ark(scope, result)
            }
            Target::Settle { resolver, reject } => {
                let value = match args.first() {
                    Some(v) => self.to_v8(scope, *v)?,
                    None => v8::undefined(scope).into(),
                };
                let resolver = v8::Local::new(scope, resolver);
                if *reject {
                    resolver.reject(scope, value);
                } else {
                    resolver.resolve(scope, value);
                }
                Ok(self.undefined())
            }
        }
    }
}
