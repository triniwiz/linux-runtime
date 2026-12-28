//! The event loop of a JS thread: a GMainContext, so timers and jobs also run inside
//! `g_main_loop_run`, GTK...

use super::glib::*;
use std::time::Duration;

/// Returns whether to run again after the timer's interval.
type Callback = Box<dyn FnMut() -> bool + Send>;

/// Holds a reference to its GMainContext.
pub struct MainLoop(usize);

impl Clone for MainLoop {
    fn clone(&self) -> Self {
        Self::of(self.0)
    }
}

impl Drop for MainLoop {
    fn drop(&mut self) {
        // SAFETY: the reference `of` took
        unsafe { g_main_context_unref(self.0 as gpointer) };
    }
}

impl MainLoop {
    /// `context` is a live GMainContext.
    pub(super) fn of(context: usize) -> Self {
        // SAFETY: see above
        MainLoop(unsafe { g_main_context_ref(context as gpointer) } as usize)
    }

    /// The loop of this thread's default context, the process's if it has none.
    pub fn current() -> Self {
        // SAFETY: no arguments; both return borrowed contexts
        let context = unsafe {
            let own = g_main_context_get_thread_default();
            if own.is_null() { g_main_context_default() } else { own }
        };
        Self::of(context as usize)
    }

    /// The process's default context, which the main thread's loop is.
    pub fn main() -> Self {
        // SAFETY: a static context
        Self::of(unsafe { g_main_context_default() } as usize)
    }

    /// The loop dispatching right now, which differs from this one when native code runs its own.
    pub fn innermost(&self) -> Self {
        // SAFETY: the current source is alive while it's dispatched
        unsafe {
            let source = g_main_current_source();
            let context = if source.is_null() { source } else { g_source_get_context(source) };
            if context.is_null() { self.clone() } else { Self::of(context as usize) }
        }
    }

    /// The GMainContext.
    pub fn context(&self) -> usize {
        self.0
    }

    /// Runs `callback` after `delay`, then every `delay` while it returns true.
    pub fn add_timer(&self, delay: Duration, callback: Callback) -> u64 {
        unsafe extern "C" fn run(data: gpointer) -> gboolean {
            (*(data as *mut Callback))() as gboolean
        }
        unsafe extern "C" fn free(data: gpointer) {
            drop(Box::from_raw(data as *mut Callback));
        }
        let interval = delay.as_nanos().div_ceil(1_000_000).min(u32::MAX as u128) as u32;
        // SAFETY: the source owns the callback and `free`s it with itself
        unsafe {
            let source = g_timeout_source_new(interval);
            g_source_set_priority(source, G_PRIORITY_DEFAULT);
            g_source_set_callback(source, run, Box::into_raw(Box::new(callback)) as gpointer, Some(free));
            let id = g_source_attach(source, self.0 as gpointer);
            g_source_unref(source);
            id.into()
        }
    }

    pub fn remove_timer(&self, id: u64) {
        // SAFETY: a source of this context, or null once it's gone
        unsafe {
            let source = g_main_context_find_source_by_id(self.0 as gpointer, id as u32);
            if !source.is_null() {
                g_source_destroy(source);
            }
        }
    }

    /// Runs `job` on the loop's thread, never inline (as g_main_context_invoke may).
    pub fn post(&self, job: impl FnOnce() + Send + 'static) {
        unsafe extern "C" fn run<F: FnOnce()>(data: gpointer) -> gboolean {
            Box::from_raw(data as *mut F)();
            0
        }
        fn runner<F: FnOnce()>(_: &F) -> SourceFunc {
            run::<F>
        }
        let func = runner(&job);
        let data = Box::into_raw(Box::new(job)) as gpointer;
        // SAFETY: `run` takes the job back, once
        unsafe {
            let source = g_idle_source_new();
            g_source_set_priority(source, G_PRIORITY_DEFAULT);
            // a job its loop never ran leaks: this thread may not be the one to drop it on
            g_source_set_callback(source, func, data, None);
            g_source_attach(source, self.0 as gpointer);
            g_source_unref(source);
        }
    }

    pub fn wake(&self) {
        // SAFETY: a live context
        unsafe { g_main_context_wakeup(self.0 as gpointer) };
    }

    /// Runs what's due. Returns whether anything ran.
    pub fn iterate(&self, block: bool) -> bool {
        // SAFETY: a live context
        unsafe { g_main_context_iteration(self.0 as gpointer, block as gboolean) != 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, Mutex};

    fn new() -> MainLoop {
        // SAFETY: the loop takes over the reference
        MainLoop(unsafe { g_main_context_new() } as usize)
    }

    #[test]
    fn a_repeating_timer_removes_itself() {
        let main = new();
        let id = Arc::new(Mutex::new(0));
        let count = Arc::new(AtomicU32::new(0));
        let (own, inner, seen) = (id.clone(), main.clone(), count.clone());
        *id.lock().unwrap() = main.add_timer(
            Duration::from_millis(1),
            Box::new(move || {
                if seen.fetch_add(1, Ordering::SeqCst) == 2 {
                    inner.remove_timer(*own.lock().unwrap());
                }
                true
            }),
        );
        while count.load(Ordering::SeqCst) < 3 {
            main.iterate(true);
        }
        std::thread::sleep(Duration::from_millis(5));
        assert!(!main.iterate(false));
        assert_eq!(Arc::strong_count(&count), 1);
        main.remove_timer(*id.lock().unwrap());
    }

    #[test]
    fn a_job_from_another_thread_wakes_it() {
        let main = new();
        let count = Arc::new(AtomicU32::new(0));
        let (remote, seen) = (main.clone(), count.clone());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            remote.post(move || {
                seen.fetch_add(1, Ordering::SeqCst);
            });
        });
        while count.load(Ordering::SeqCst) == 0 {
            main.iterate(true);
        }
    }

    #[test]
    fn jobs_go_to_a_nested_loop() {
        let (outer, inner) = (new(), new());
        let count = Arc::new(AtomicU32::new(0));
        let (nested, own, seen) = (inner.clone(), outer.clone(), count.clone());
        outer.post(move || {
            let (own, seen) = (own.clone(), seen.clone());
            let outer = own.clone();
            nested.post(move || own.innermost().post(move || {
                seen.fetch_add(1, Ordering::SeqCst);
            }));
            nested.iterate(false);
            nested.iterate(false);
            assert_ne!(outer.innermost().context(), nested.context());
        });
        outer.iterate(false);
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }
}
