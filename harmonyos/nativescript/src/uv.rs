//! Runs our main loop from the libuv loop ArkTS lives on.

use nativescript_core::platform::uv::{handle, symbol, AsyncCallback, ASYNC, POLL};
use std::ffi::{c_int, c_void};

type PollCallback = unsafe extern "C" fn(*mut c_void, c_int, c_int);

const READABLE: c_int = 1;

unsafe extern "C" fn woken(_: *mut c_void) {}

/// Calls `ready` whenever `fd` is readable.
///
/// # Safety
/// `uv` is the uv_loop_t of this thread.
pub unsafe fn watch(uv: *mut c_void, fd: c_int, ready: PollCallback) -> Result<(), String> {
    let poll_init: unsafe extern "C" fn(*mut c_void, *mut c_void, c_int) -> c_int = symbol(c"uv_poll_init")?;
    let poll_start: unsafe extern "C" fn(*mut c_void, c_int, PollCallback) -> c_int = symbol(c"uv_poll_start")?;
    let async_init: unsafe extern "C" fn(*mut c_void, *mut c_void, AsyncCallback) -> c_int = symbol(c"uv_async_init")?;
    let async_send: unsafe extern "C" fn(*mut c_void) -> c_int = symbol(c"uv_async_send")?;

    // both live as long as the process
    let poll = handle(POLL)?;
    if poll_init(uv, poll, fd) != 0 || poll_start(poll, READABLE, ready) != 0 {
        return Err("watching the main loop failed".into());
    }
    // the app's thread only waits on uv's own fd: a turn of the loop registers ours there
    let wake = handle(ASYNC)?;
    if async_init(uv, wake, woken) != 0 || async_send(wake) != 0 {
        return Err("waking the ArkTS loop failed".into());
    }
    Ok(())
}
