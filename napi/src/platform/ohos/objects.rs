//! The C libraries have no object system whose classes JS could wrap or extend.

use crate::js::Js;
use crate::state::State;
use crate::sys::*;
use nativescript_metadata::Type;

pub struct Token;

pub fn collected(_token: std::rc::Rc<Token>) {}

pub fn read_pointer(_st: &State, _ty: &Type, _address: usize) -> Option<napi_value> {
    None
}

pub fn instance(_st: &State, _address: usize, _dispose: bool) -> Option<napi_value> {
    None
}

pub fn enter_dispose(_st: &State, _address: usize) {}

pub fn leave_dispose(_st: &State, _address: usize) {}

pub fn construct(
    _st: &State,
    _info: napi_callback_info,
    _index: u32,
    _ty: &Type,
    _this: napi_value,
    _props: napi_value,
) -> Result<Option<napi_value>, String> {
    Ok(None)
}

pub fn extend_constructor(_js: Js, _constructor: napi_value) {}
