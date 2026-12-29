//! The event loop of a JS thread: timers and jobs posted from any thread. A host loop can
//! drive it by watching [`MainLoop::fd`] and calling [`MainLoop::iterate`].

use std::cell::{OnceCell, RefCell};
use std::collections::BTreeMap;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Returns whether to run again after the timer's interval.
type Callback = Box<dyn FnMut() -> bool + Send>;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Due(Instant, u64);

struct Source {
    callback: Callback,
    interval: Duration,
}

#[derive(Default)]
struct Sources {
    by_due: BTreeMap<Due, Source>,
    last_id: u64,
    /// removed while its callback runs
    running: Vec<(u64, bool)>,
    guest: Option<Instant>,
}

/// Another event loop on our thread, which runs with ours.
pub trait Guest {
    /// Readable while it has events.
    fn fd(&self) -> RawFd;
    /// Runs what's due. Returns how long it can wait for events, None for as long as it takes.
    fn run(&self) -> Option<Duration>;
}

struct Inner {
    sources: Mutex<Sources>,
    epoll: OwnedFd,
    timer: OwnedFd,
}

#[derive(Clone)]
pub struct MainLoop(Arc<Inner>);

static MAIN: OnceLock<MainLoop> = OnceLock::new();

thread_local! {
    static CURRENT: OnceCell<MainLoop> = const { OnceCell::new() };
    static GUEST: RefCell<Option<Rc<dyn Guest>>> = const { RefCell::new(None) };
}

fn owned(fd: RawFd, what: &str) -> OwnedFd {
    assert!(fd >= 0, "{what}: {}", std::io::Error::last_os_error());
    // SAFETY: a new descriptor nothing else owns
    unsafe { OwnedFd::from_raw_fd(fd) }
}

fn is_main_thread() -> bool {
    // SAFETY: no arguments
    unsafe { libc::getpid() as libc::c_long == libc::syscall(libc::SYS_gettid) }
}

impl MainLoop {
    fn new() -> Self {
        // SAFETY: plain descriptor creation
        let (epoll, timer) = unsafe {
            (
                owned(libc::epoll_create1(libc::EPOLL_CLOEXEC), "epoll_create1"),
                owned(
                    libc::timerfd_create(libc::CLOCK_MONOTONIC, libc::TFD_CLOEXEC | libc::TFD_NONBLOCK),
                    "timerfd_create",
                ),
            )
        };
        let main = MainLoop(Arc::new(Inner { sources: Default::default(), epoll, timer }));
        main.control(libc::EPOLL_CTL_ADD, main.0.timer.as_raw_fd());
        main
    }

    /// This thread's loop, created on first use.
    pub fn current() -> Self {
        CURRENT.with(|c| {
            c.get_or_init(|| match is_main_thread() {
                true => MAIN.get_or_init(Self::new).clone(),
                false => Self::new(),
            })
            .clone()
        })
    }

    /// The loop to post to while a callback runs: this one, as nothing else runs loops inside it.
    pub fn innermost(&self) -> Self {
        self.clone()
    }

    /// Readable while work is due.
    pub fn fd(&self) -> RawFd {
        self.0.epoll.as_raw_fd()
    }

    pub fn is(&self, other: &MainLoop) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Arms the timer for the earliest source; a due one makes it fire at once.
    fn arm(&self, sources: &Sources) {
        let first = sources.by_due.first_key_value().map(|(due, _)| due.0);
        let wait = match first.into_iter().chain(sources.guest).min() {
            Some(due) => due.saturating_duration_since(Instant::now()).max(Duration::from_nanos(1)),
            None => Duration::ZERO,
        };
        let spec = libc::itimerspec {
            it_interval: libc::timespec { tv_sec: 0, tv_nsec: 0 },
            it_value: libc::timespec { tv_sec: wait.as_secs() as _, tv_nsec: wait.subsec_nanos() as _ },
        };
        // SAFETY: valid descriptor and spec
        unsafe { libc::timerfd_settime(self.0.timer.as_raw_fd(), 0, &spec, std::ptr::null_mut()) };
    }

    fn control(&self, operation: i32, fd: RawFd) {
        let mut event = libc::epoll_event { events: libc::EPOLLIN as u32, u64: 0 };
        // SAFETY: both descriptors are open
        let status = unsafe { libc::epoll_ctl(self.fd(), operation, fd, &mut event) };
        assert!(status == 0, "epoll_ctl: {}", std::io::Error::last_os_error());
    }

    pub fn host(&self, guest: Rc<dyn Guest>) {
        self.control(libc::EPOLL_CTL_ADD, guest.fd());
        GUEST.set(Some(guest));
        self.wake();
    }

    pub fn evict(&self) {
        if let Some(guest) = GUEST.take() {
            self.control(libc::EPOLL_CTL_DEL, guest.fd());
            self.0.sources.lock().unwrap().guest = None;
        }
    }

    fn insert(&self, sources: &mut Sources, due: Due, source: Source) {
        sources.by_due.insert(due, source);
        if sources.by_due.first_key_value().is_some_and(|(first, _)| *first == due) {
            self.arm(sources);
        }
    }

    /// Runs `callback` after `delay`, then every `delay` while it returns true.
    pub fn add_timer(&self, delay: Duration, callback: Callback) -> u64 {
        let mut sources = self.0.sources.lock().unwrap();
        sources.last_id += 1;
        let id = sources.last_id;
        // far enough to never fire, instead of overflowing
        let due = Instant::now() + delay.min(Duration::from_secs(1 << 32));
        self.insert(&mut sources, Due(due, id), Source { callback, interval: delay });
        id
    }

    pub fn remove_timer(&self, id: u64) {
        let removed = {
            let mut sources = self.0.sources.lock().unwrap();
            if let Some(running) = sources.running.iter_mut().find(|r| r.0 == id) {
                running.1 = true;
            }
            let due = sources.by_due.keys().find(|d| d.1 == id).copied();
            due.and_then(|d| sources.by_due.remove(&d))
        };
        drop(removed);
    }

    /// Runs `job` on the loop's thread, never inline.
    pub fn post(&self, job: impl FnOnce() + Send + 'static) {
        let mut job = Some(job);
        self.add_timer(
            Duration::ZERO,
            Box::new(move || {
                if let Some(job) = job.take() {
                    job();
                }
                false
            }),
        );
    }

    pub fn wake(&self) {
        self.post(|| {});
    }

    fn wait(&self) {
        let mut fd = libc::pollfd { fd: self.fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: one valid pollfd; EINTR only makes an iteration run nothing
        unsafe { libc::poll(&mut fd, 1, -1) };
    }

    fn take_due(&self, until: Due) -> Option<(Due, Source)> {
        let mut sources = self.0.sources.lock().unwrap();
        let entry = sources.by_due.first_entry().filter(|e| *e.key() <= until)?;
        let entry = entry.remove_entry();
        sources.running.push((entry.0 .1, false));
        Some(entry)
    }

    /// Runs what's due, not what that adds. Returns whether anything ran.
    pub fn iterate(&self, block: bool) -> bool {
        if block {
            self.wait();
        }
        let until = Due(Instant::now(), self.0.sources.lock().unwrap().last_id);
        let mut ran = false;
        while let Some((due, mut source)) = self.take_due(until) {
            ran = true;
            let again = (source.callback)();
            let mut sources = self.0.sources.lock().unwrap();
            let at = sources.running.iter().rposition(|r| r.0 == due.1);
            let removed = at.is_none_or(|i| sources.running.remove(i).1);
            if again && !removed {
                let next = (due.0 + source.interval).max(Instant::now());
                sources.by_due.insert(Due(next, due.1), source);
            }
        }
        let guest = GUEST.take().map(|guest| {
            let wait = guest.run();
            GUEST.set(Some(guest));
            wait
        });
        let mut sources = self.0.sources.lock().unwrap();
        sources.guest = guest.flatten().map(|wait| Instant::now() + wait);
        let mut expirations = 0u64;
        // SAFETY: reads 8 bytes; nonblocking
        unsafe { libc::read(self.0.timer.as_raw_fd(), (&mut expirations as *mut u64).cast(), 8) };
        self.arm(&sources);
        ran
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::mpsc::channel;

    #[test]
    fn runs_in_order_of_time() {
        let main = MainLoop::new();
        let (tx, rx) = channel();
        for (delay, value) in [(200, 'c'), (0, 'a'), (100, 'b')] {
            let tx = tx.clone();
            main.add_timer(Duration::from_millis(delay), Box::new(move || tx.send(value).is_err()));
        }
        let mut order = String::new();
        while order.len() < 3 {
            main.iterate(true);
            order.extend(rx.try_iter());
        }
        assert_eq!(order, "abc");
    }

    #[test]
    fn wakes_from_another_thread() {
        let main = MainLoop::new();
        let (tx, rx) = channel();
        let remote = main.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            remote.post(move || tx.send(()).unwrap());
        });
        while rx.try_recv().is_err() {
            main.iterate(true);
        }
    }

    #[test]
    fn a_guest_runs_with_it() {
        struct Pipe(RawFd, RawFd, Cell<u32>);
        impl Guest for Pipe {
            fn fd(&self) -> RawFd {
                self.0
            }
            fn run(&self) -> Option<Duration> {
                self.2.set(self.2.get() + 1);
                let mut byte = 0u8;
                // SAFETY: a nonblocking pipe
                unsafe { libc::read(self.0, (&mut byte as *mut u8).cast(), 1) };
                (self.2.get() == 1).then_some(Duration::from_millis(20))
            }
        }
        let mut fds = [0; 2];
        // SAFETY: room for two descriptors
        assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK) }, 0);
        let main = MainLoop::new();
        let guest = Rc::new(Pipe(fds[0], fds[1], Cell::new(0)));
        main.host(guest.clone());
        main.iterate(true);
        assert_eq!(guest.2.get(), 1);
        // a later timer of ours doesn't delay it
        main.add_timer(Duration::from_secs(60), Box::new(|| false));
        let start = Instant::now();
        main.iterate(true);
        assert!(guest.2.get() == 2 && start.elapsed() < Duration::from_secs(1));
        // SAFETY: the pipe's open end
        unsafe { libc::write(guest.1, [1u8].as_ptr().cast(), 1) };
        main.iterate(true);
        assert_eq!(guest.2.get(), 3);
        main.evict();
        main.wake();
        main.iterate(true);
        assert_eq!(guest.2.get(), 3);
    }

    #[test]
    fn a_job_added_by_a_job_waits() {
        let main = MainLoop::new();
        let count = Arc::new(AtomicU32::new(0));
        let (inner, seen) = (main.clone(), count.clone());
        main.post(move || {
            seen.fetch_add(1, Ordering::SeqCst);
            let seen = seen.clone();
            inner.post(move || {
                seen.fetch_add(1, Ordering::SeqCst);
            });
        });
        main.iterate(true);
        assert_eq!(count.load(Ordering::SeqCst), 1);
        main.iterate(true);
        assert_eq!(count.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_repeating_timer_removes_itself() {
        let main = MainLoop::new();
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
    }
}
