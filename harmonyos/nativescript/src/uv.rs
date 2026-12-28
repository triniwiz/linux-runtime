//! Runs our main loop from the libuv loop ArkTS lives on.

use std::ffi::{c_int, c_void};

type PollCallback = unsafe extern "C" fn(*mut c_void, c_int, c_int);
type AsyncCallback = unsafe extern "C" fn(*mut c_void);

const UV_ASYNC: c_int = 1;
const UV_POLL: c_int = 8;
const UV_READABLE: c_int = 1;

unsafe extern "C" fn woken(_: *mut c_void) {}

/// Calls `ready` whenever `fd` is readable.
///
/// # Safety
/// `uv` is the uv_loop_t of this thread.
pub unsafe fn watch(uv: *mut c_void, fd: c_int, ready: PollCallback) -> Result<(), String> {
    let library = libc::dlopen(c"libuv.so".as_ptr(), libc::RTLD_NOW);
    let library = if library.is_null() { libc::RTLD_DEFAULT } else { library };
    macro_rules! symbol {
        ($name:literal, $ty:ty) => {{
            let symbol = libc::dlsym(library, $name.as_ptr());
            if symbol.is_null() {
                return Err(format!("libuv has no {:?}", $name));
            }
            std::mem::transmute::<*mut c_void, $ty>(symbol)
        }};
    }
    let handle_size = symbol!(c"uv_handle_size", unsafe extern "C" fn(c_int) -> usize);
    let poll_init = symbol!(c"uv_poll_init", unsafe extern "C" fn(*mut c_void, *mut c_void, c_int) -> c_int);
    let poll_start = symbol!(c"uv_poll_start", unsafe extern "C" fn(*mut c_void, c_int, PollCallback) -> c_int);
    let async_init = symbol!(c"uv_async_init", unsafe extern "C" fn(*mut c_void, *mut c_void, AsyncCallback) -> c_int);
    let async_send = symbol!(c"uv_async_send", unsafe extern "C" fn(*mut c_void) -> c_int);

    // both live as long as the process
    let poll = libc::calloc(1, handle_size(UV_POLL));
    if poll_init(uv, poll, fd) != 0 || poll_start(poll, UV_READABLE, ready) != 0 {
        return Err("watching the main loop failed".into());
    }
    // the app's thread only waits on uv's own fd: a turn of the loop registers ours there
    let wake = libc::calloc(1, handle_size(UV_ASYNC));
    if async_init(uv, wake, woken) != 0 || async_send(wake) != 0 {
        return Err("waking the ArkTS loop failed".into());
    }
    Ok(())
}
