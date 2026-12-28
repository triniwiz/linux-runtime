//! Frames on the display's vsync, or a 60 Hz timer without one.

use crate::main_loop::MainLoop;
use std::cell::{Cell, OnceCell};
use std::ffi::{c_char, c_int, c_longlong, c_void};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const FALLBACK_NS: i64 = 16_666_667;

/// Called on the loop's thread with the frame's monotonic time.
pub type Frame = fn(i64);

#[derive(Default)]
pub struct Frames {
    requested: Cell<bool>,
    /// a vsync callback or timer is on its way
    scheduled: Cell<bool>,
    vsync: OnceCell<Option<VSync>>,
    last_ns: Cell<i64>,
}

impl Frames {
    /// Calls `frame` for the next frame, once however often it's requested.
    pub fn request(&self, main_loop: &MainLoop, frame: Frame) {
        if self.requested.replace(true) || self.scheduled.replace(true) {
            return;
        }
        if let Some(vsync) = self.vsync.get_or_init(VSync::new) {
            if vsync.request(main_loop.clone(), frame) {
                return;
            }
        }
        let now = monotonic_ns();
        // fixed cadence, so late wakeups don't drift
        let due = (self.last_ns.get() + FALLBACK_NS).max(now);
        main_loop.add_timer(
            Duration::from_nanos((due - now) as u64),
            Box::new(move || {
                frame(due);
                false
            }),
        );
    }

    /// For `Frame` callbacks: whether the frame is still wanted.
    pub fn arrived(&self, time_ns: i64) -> bool {
        self.scheduled.set(false);
        self.last_ns.set(time_ns);
        self.requested.replace(false)
    }

    /// Whether a frame is pending (keeps the loop alive).
    pub fn pending(&self) -> bool {
        self.requested.get()
    }

    pub fn cancel(&self) {
        self.requested.set(false);
    }
}

type VSyncCallback = unsafe extern "C" fn(c_longlong, *mut c_void);

struct Api {
    create: unsafe extern "C" fn(*const c_char, u32) -> *mut c_void,
    destroy: unsafe extern "C" fn(*mut c_void),
    request: unsafe extern "C" fn(*mut c_void, VSyncCallback, *mut c_void) -> c_int,
}

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| unsafe {
        let library = libc::dlopen(c"libnative_vsync.so".as_ptr(), libc::RTLD_NOW);
        if library.is_null() {
            return None;
        }
        let sym = |name: &std::ffi::CStr| Some(libc::dlsym(library, name.as_ptr())).filter(|s| !s.is_null());
        Some(Api {
            create: std::mem::transmute::<*mut c_void, _>(sym(c"OH_NativeVSync_Create")?),
            destroy: std::mem::transmute::<*mut c_void, _>(sym(c"OH_NativeVSync_Destroy")?),
            request: std::mem::transmute::<*mut c_void, _>(sym(c"OH_NativeVSync_RequestFrame")?),
        })
    })
    .as_ref()
}

struct VSync {
    api: &'static Api,
    handle: *mut c_void,
}

impl VSync {
    fn new() -> Option<Self> {
        let api = api()?;
        let name = c"nativescript";
        // SAFETY: the name outlives the call
        let handle = unsafe { (api.create)(name.as_ptr(), name.count_bytes() as u32) };
        (!handle.is_null()).then_some(VSync { api, handle })
    }

    fn request(&self, main_loop: MainLoop, frame: Frame) -> bool {
        let data = Box::into_raw(Box::new((main_loop, frame))) as *mut c_void;
        // SAFETY: on success the callback runs once and frees `data`
        let ok = unsafe { (self.api.request)(self.handle, on_vsync, data) } == 0;
        if !ok {
            drop(unsafe { Box::from_raw(data as *mut (MainLoop, Frame)) });
        }
        ok
    }
}

impl Drop for VSync {
    fn drop(&mut self) {
        // SAFETY: created by `new`
        unsafe { (self.api.destroy)(self.handle) };
    }
}

/// Runs on the vsync thread.
unsafe extern "C" fn on_vsync(time_ns: c_longlong, data: *mut c_void) {
    let (main_loop, frame) = *unsafe { Box::from_raw(data as *mut (MainLoop, Frame)) };
    main_loop.post(move || frame(time_ns));
}

fn monotonic_ns() -> i64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: valid timespec
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    t.tv_sec as i64 * 1_000_000_000 + t.tv_nsec as i64
}

/// Monotonic nanoseconds to performance.now() milliseconds, which count from `start`.
pub fn to_now_ms(ns: i64, start: Instant) -> f64 {
    static ORIGIN: OnceLock<i64> = OnceLock::new();
    let origin = *ORIGIN.get_or_init(|| monotonic_ns() - start.elapsed().as_nanos() as i64);
    (ns - origin) as f64 / 1e6
}
