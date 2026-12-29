//! The C libraries have no object system whose classes JS could wrap or extend.

use crate::state::State;
use nativescript_metadata::Type;

type Object<'s> = v8::Local<'s, v8::Object>;

#[inline]
pub fn pointee(_ty: &Type) -> Option<&str> {
    None
}

pub fn is_object_type(_st: &State, _name: &str) -> bool {
    false
}

pub fn read_pointer<'s>(_scope: &mut v8::PinScope<'s, '_>, _st: &State, _ty: &Type, _address: usize) -> Option<Object<'s>> {
    None
}

pub fn live_slot(_st: &State, _address: usize) -> Option<*const v8::Object> {
    None
}

pub fn instance<'s>(_scope: &mut v8::PinScope<'s, '_>, _st: &State, _address: usize, _dispose: bool) -> Option<Object<'s>> {
    None
}

pub fn enter_dispose(_st: &State, _address: usize) {}

pub fn leave_dispose(_st: &State, _address: usize) {}

pub fn construct<'s>(
    _scope: &mut v8::PinScope<'s, '_>,
    _st: &State,
    _ty: &Type,
    _args: &v8::FunctionCallbackArguments<'s>,
) -> Result<Option<v8::Local<'s, v8::Value>>, String> {
    Ok(None)
}

pub fn extend_constructor<'s>(_scope: &mut v8::PinScope<'s, '_>, _constructor: v8::Local<'s, v8::Function>) -> Option<()> {
    Some(())
}
