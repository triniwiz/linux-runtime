//! GLib main loop primitives.

use std::ffi::c_void;

#[allow(non_camel_case_types)]
pub type gboolean = i32;
#[allow(non_camel_case_types)]
pub type gpointer = *mut c_void;
pub type SourceFunc = unsafe extern "C" fn(gpointer) -> gboolean;

pub const G_PRIORITY_DEFAULT: i32 = 0;

#[repr(C)]
pub struct GSourceFuncs {
    pub prepare: Option<unsafe extern "C" fn(gpointer, *mut i32) -> gboolean>,
    pub check: Option<unsafe extern "C" fn(gpointer) -> gboolean>,
    pub dispatch: Option<unsafe extern "C" fn(gpointer, Option<SourceFunc>, gpointer) -> gboolean>,
    pub finalize: Option<unsafe extern "C" fn(gpointer)>,
    pub closure_callback: Option<SourceFunc>,
    pub closure_marshal: Option<unsafe extern "C" fn()>,
}

/// The start of every source: only its size matters here.
#[repr(C)]
pub struct GSource {
    callback_data: gpointer,
    callback_funcs: gpointer,
    source_funcs: gpointer,
    ref_count: u32,
    context: gpointer,
    priority: i32,
    flags: u32,
    source_id: u32,
    poll_fds: gpointer,
    prev: gpointer,
    next: gpointer,
    name: gpointer,
    private: gpointer,
}

extern "C" {
    pub fn g_main_context_default() -> gpointer;
    pub fn g_main_context_new() -> gpointer;
    pub fn g_main_context_ref(context: gpointer) -> gpointer;
    pub fn g_main_context_unref(context: gpointer);
    pub fn g_main_context_get_thread_default() -> gpointer;
    pub fn g_main_context_push_thread_default(context: gpointer);
    pub fn g_main_context_pop_thread_default(context: gpointer);
    pub fn g_main_context_iteration(context: gpointer, may_block: gboolean) -> gboolean;
    pub fn g_main_context_wakeup(context: gpointer);
    pub fn g_main_context_is_owner(context: gpointer) -> gboolean;
    pub fn g_timeout_source_new(interval: u32) -> gpointer;
    pub fn g_source_new(funcs: *const GSourceFuncs, size: u32) -> gpointer;
    pub fn g_idle_source_new() -> gpointer;
    pub fn g_source_set_callback(
        source: gpointer,
        func: SourceFunc,
        data: gpointer,
        notify: Option<unsafe extern "C" fn(gpointer)>,
    );
    pub fn g_source_set_can_recurse(source: gpointer, can_recurse: gboolean);
    pub fn g_get_monotonic_time() -> i64;
    pub fn g_source_set_priority(source: gpointer, priority: i32);
    pub fn g_source_attach(source: gpointer, context: gpointer) -> u32;
    pub fn g_source_destroy(source: gpointer);
    pub fn g_source_unref(source: gpointer);
    pub fn g_main_current_source() -> gpointer;
    pub fn g_main_context_find_source_by_id(context: gpointer, id: u32) -> gpointer;
    pub fn g_source_get_context(source: gpointer) -> gpointer;
    pub fn g_unix_signal_add_full(
        priority: i32,
        signum: i32,
        handler: SourceFunc,
        data: gpointer,
        notify: Option<unsafe extern "C" fn(gpointer)>,
    ) -> u32;
}

/// Runs `f` on the default main context each time `signum` arrives (e.g. SIGUSR1 for livesync).
pub fn on_signal(signum: i32, f: fn()) {
    unsafe extern "C" fn run(data: gpointer) -> gboolean {
        let f: fn() = std::mem::transmute(data);
        f();
        1
    }
    unsafe { g_unix_signal_add_full(G_PRIORITY_DEFAULT, signum, run, f as gpointer, None) };
}

/// The GMainContext JS runs on for this thread: the process default on the
/// main thread (GTK needs it there), a new thread-default context elsewhere.
pub struct MainContext {
    pub context: usize,
    pushed: bool,
}

impl MainContext {
    pub fn main_loop(&self) -> super::main_loop::MainLoop {
        super::main_loop::MainLoop::of(self.context)
    }

    pub fn for_current_thread() -> Self {
        unsafe {
            // the syscall, not gettid(): that wrapper needs glibc 2.30 and releases target 2.28
            let is_main = libc::getpid() as libc::c_long == libc::syscall(libc::SYS_gettid);
            let existing = g_main_context_get_thread_default();
            if !existing.is_null() {
                return MainContext {
                    context: g_main_context_ref(existing) as usize,
                    pushed: false,
                };
            }
            if is_main {
                return MainContext {
                    context: g_main_context_ref(g_main_context_default()) as usize,
                    pushed: false,
                };
            }
            let context = g_main_context_new();
            g_main_context_push_thread_default(context);
            MainContext {
                context: context as usize,
                pushed: true,
            }
        }
    }
}

impl Drop for MainContext {
    fn drop(&mut self) {
        unsafe {
            if self.pushed {
                g_main_context_pop_thread_default(self.context as gpointer);
            }
            g_main_context_unref(self.context as gpointer);
        }
    }
}
