//! The event loop of a JS thread: a GMainContext, so timers and jobs also run inside
//! `g_main_loop_run`, GTK...

use super::glib::*;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Returns whether to run again after the timer's interval.
type Callback = Box<dyn FnMut() -> bool + Send>;

/// The timers of a GMainContext by due time, all on one source: GLib runs the sources
/// that are due in the order they were added.
struct Timers {
    context: usize,
    queue: Mutex<Queue>,
}

#[repr(C)]
struct TimerSource {
    base: GSource,
    /// [`TIMERS`] holds it longer than the context holds the source
    timers: *const Timers,
}

#[derive(Default)]
struct Queue {
    /// by (microseconds of the monotonic clock, id)
    by_due: BTreeMap<(i64, u64), Timer>,
    due: HashMap<u64, i64>,
    last_id: u64,
    /// (id, whether it was removed) of timers whose callback runs
    running: Vec<(u64, bool)>,
}

struct Timer {
    callback: Callback,
    interval: i64,
}

impl Queue {
    fn insert(&mut self, due: i64, id: u64, timer: Timer) {
        self.due.insert(id, due);
        self.by_due.insert((due, id), timer);
    }
}

/// By GMainContext, until it's finalized.
static TIMERS: Mutex<BTreeMap<usize, Arc<Timers>>> = Mutex::new(BTreeMap::new());

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Timers {
    fn of(context: usize) -> Arc<Self> {
        static FUNCS: GSourceFuncs = GSourceFuncs {
            prepare: Some(prepare),
            check: Some(check),
            dispatch: Some(dispatch),
            finalize: None,
            closure_callback: None,
            closure_marshal: None,
        };
        unsafe fn timers<'a>(source: gpointer) -> &'a Timers {
            unsafe { &*(*(source as *const TimerSource)).timers }
        }
        unsafe extern "C" fn prepare(source: gpointer, timeout: *mut i32) -> gboolean {
            let wait = unsafe { timers(source) }.wait();
            unsafe { *timeout = wait.map_or(-1, |us| us.div_ceil(1000).min(i32::MAX as u64) as i32) };
            (wait == Some(0)) as gboolean
        }
        unsafe extern "C" fn check(source: gpointer) -> gboolean {
            (unsafe { timers(source) }.wait() == Some(0)) as gboolean
        }
        unsafe extern "C" fn dispatch(source: gpointer, _: Option<SourceFunc>, _: gpointer) -> gboolean {
            unsafe { timers(source) }.run();
            1
        }
        unsafe extern "C" fn unused(_: gpointer) -> gboolean {
            1
        }
        unsafe extern "C" fn finalized(context: gpointer) {
            let timers = lock(&TIMERS).remove(&(context as usize));
            drop(timers);
        }
        let mut all = lock(&TIMERS);
        let timers = all.entry(context).or_insert_with(|| {
            let timers = Arc::new(Timers { context, queue: Default::default() });
            // SAFETY: `context` is alive, and holds the source until it's finalized
            unsafe {
                let source = g_source_new(&FUNCS, std::mem::size_of::<TimerSource>() as u32);
                (*(source as *mut TimerSource)).timers = Arc::as_ptr(&timers);
                g_source_set_priority(source, G_PRIORITY_DEFAULT);
                // a callback may run the loop itself
                g_source_set_can_recurse(source, 1);
                g_source_set_callback(source, unused, context as gpointer, Some(finalized));
                g_source_attach(source, context as gpointer);
                g_source_unref(source);
            }
            timers
        });
        timers.clone()
    }

    /// Microseconds until the first timer is due.
    fn wait(&self) -> Option<u64> {
        let first = lock(&self.queue).by_due.first_key_value().map(|((due, _), _)| *due)?;
        // SAFETY: no arguments
        Some((first - unsafe { g_get_monotonic_time() }).max(0) as u64)
    }

    fn add(&self, interval: i64, callback: Callback) -> u64 {
        let mut queue = lock(&self.queue);
        queue.last_id += 1;
        let id = queue.last_id;
        // SAFETY: no arguments
        let due = unsafe { g_get_monotonic_time() } + interval;
        queue.insert(due, id, Timer { callback, interval });
        let first = queue.by_due.first_key_value().is_some_and(|(k, _)| k.1 == id);
        drop(queue);
        // SAFETY: a live context. A loop this thread runs isn't waiting, others may be
        unsafe {
            if first && g_main_context_is_owner(self.context as gpointer) == 0 {
                g_main_context_wakeup(self.context as gpointer);
            }
        }
        id
    }

    fn remove(&self, id: u64) {
        let removed = {
            let mut queue = lock(&self.queue);
            if let Some(running) = queue.running.iter_mut().find(|r| r.0 == id) {
                running.1 = true;
            }
            queue.due.remove(&id).and_then(|due| queue.by_due.remove(&(due, id)))
        };
        // may run a destructor that uses timers
        drop(removed);
    }

    fn take_due(&self, until: (i64, u64)) -> Option<(u64, Timer)> {
        let mut queue = lock(&self.queue);
        let entry = queue.by_due.first_entry().filter(|e| *e.key() <= until)?;
        let ((_, id), timer) = entry.remove_entry();
        queue.due.remove(&id);
        queue.running.push((id, false));
        Some((id, timer))
    }

    /// Runs what's due, not what that adds.
    fn run(&self) {
        // SAFETY: no arguments
        let now = unsafe { g_get_monotonic_time() };
        let until = (now, lock(&self.queue).last_id);
        while let Some((id, mut timer)) = self.take_due(until) {
            let again = (timer.callback)();
            let mut queue = lock(&self.queue);
            let removed = match queue.running.iter().rposition(|r| r.0 == id) {
                Some(i) => queue.running.remove(i).1,
                None => true,
            };
            if again && !removed {
                queue.insert(now + timer.interval.max(1), id, timer);
            } else {
                drop(queue);
                drop(timer);
            }
        }
    }
}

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
        // far enough to never fire, instead of overflowing
        let interval = delay.as_micros().min(1 << 52) as i64;
        Timers::of(self.0).add(interval, callback)
    }

    pub fn remove_timer(&self, id: u64) {
        let timers = lock(&TIMERS).get(&self.0).cloned();
        if let Some(timers) = timers {
            timers.remove(id);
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
    fn overdue_timers_run_in_the_order_they_were_due() {
        let main = new();
        let order = Arc::new(Mutex::new(Vec::new()));
        let push = |name: &'static str| {
            let order = order.clone();
            move || {
                order.lock().unwrap().push(name);
                false
            }
        };
        main.add_timer(Duration::from_millis(5), Box::new(push("last")));
        main.add_timer(Duration::from_millis(1), Box::new(push("first")));
        main.add_timer(Duration::from_millis(1), Box::new(push("second")));
        let removed = main.add_timer(Duration::ZERO, Box::new(push("removed")));
        main.remove_timer(removed);
        std::thread::sleep(Duration::from_millis(10));
        assert!(main.iterate(false));
        assert_eq!(*order.lock().unwrap(), ["first", "second", "last"]);
        assert!(!main.iterate(false));
    }

    #[test]
    fn timers_run_in_a_loop_a_timer_runs() {
        let main = new();
        let count = Arc::new(AtomicU32::new(0));
        let (nested, seen, inner) = (main.clone(), count.clone(), count.clone());
        main.add_timer(
            Duration::ZERO,
            Box::new(move || {
                while inner.load(Ordering::SeqCst) == 0 {
                    nested.iterate(true);
                }
                false
            }),
        );
        main.add_timer(
            Duration::from_millis(2),
            Box::new(move || {
                seen.fetch_add(1, Ordering::SeqCst);
                false
            }),
        );
        main.iterate(true);
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_context_drops_its_timers() {
        let main = new();
        let count = Arc::new(AtomicU32::new(0));
        let held = count.clone();
        main.add_timer(Duration::from_secs(60), Box::new(move || held.load(Ordering::SeqCst) != 0));
        let context = main.context();
        drop(main);
        assert_eq!(Arc::strong_count(&count), 1);
        assert!(!lock(&TIMERS).contains_key(&context));
    }

    #[test]
    fn a_timer_from_another_thread_wakes_it() {
        let main = new();
        let count = Arc::new(AtomicU32::new(0));
        let (remote, seen) = (main.clone(), count.clone());
        main.add_timer(Duration::from_secs(60), Box::new(|| false));
        let start = std::time::Instant::now();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            remote.add_timer(
                Duration::from_millis(1),
                Box::new(move || {
                    seen.fetch_add(1, Ordering::SeqCst);
                    false
                }),
            );
        });
        while count.load(Ordering::SeqCst) == 0 {
            main.iterate(true);
        }
        assert!(start.elapsed() < Duration::from_secs(30));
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
