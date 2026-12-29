//! libuv, whose loop ArkTS lives on.

use std::ffi::{c_int, c_void, CStr};

pub type AsyncCallback = unsafe extern "C" fn(*mut c_void);

/// A zeroed handle of a uv_handle_type.
///
/// # Safety
/// `kind` is a uv_handle_type.
pub unsafe fn handle(kind: c_int) -> Result<*mut c_void, String> {
    let size: unsafe extern "C" fn(c_int) -> usize = symbol(c"uv_handle_size")?;
    Ok(libc::calloc(1, size(kind)))
}

pub const ASYNC: c_int = 1;
pub const POLL: c_int = 8;

/// # Safety
/// `F` is the type of the function `name`.
pub unsafe fn symbol<F: Copy>(name: &CStr) -> Result<F, String> {
    const { assert!(size_of::<F>() == size_of::<*mut c_void>()) };
    let library = libc::dlopen(c"libuv.so".as_ptr(), libc::RTLD_NOW);
    let library = if library.is_null() { libc::RTLD_DEFAULT } else { library };
    let symbol = libc::dlsym(library, name.as_ptr());
    if symbol.is_null() {
        return Err(format!("libuv has no {name:?}"));
    }
    Ok(std::mem::transmute_copy(&symbol))
}
