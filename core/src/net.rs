//! HTTP and WebSocket transports on threads of their own.

use crate::main_loop::MainLoop;
use std::cell::Cell;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub struct HttpResponse {
    pub status: u16,
    pub status_text: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

fn agent(follow: bool) -> &'static ureq::Agent {
    static FOLLOW: OnceLock<ureq::Agent> = OnceLock::new();
    static MANUAL: OnceLock<ureq::Agent> = OnceLock::new();
    let cell = if follow { &FOLLOW } else { &MANUAL };
    cell.get_or_init(|| {
        // idle timeouts, not a total one: slow downloads keep going while bytes arrive
        ureq::AgentBuilder::new()
            .redirects(if follow { 20 } else { 0 })
            .timeout_connect(Duration::from_secs(30))
            .timeout_read(Duration::from_secs(120))
            .timeout_write(Duration::from_secs(120))
            .build()
    })
}

pub fn http(
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: Option<&[u8]>,
    follow: bool,
) -> Result<HttpResponse, String> {
    if url.starts_with("file://") {
        // app files come from the bundle when one is mounted
        let path = crate::resolve::file_url_to_path(url);
        let body = crate::nsbundle::read(&path)?.to_vec();
        return Ok(HttpResponse {
            status: 200,
            status_text: "OK".into(),
            url: url.into(),
            headers: vec![],
            body,
        });
    }
    let mut request = agent(follow).request(method, url);
    for (k, v) in headers {
        request = request.set(k, v);
    }
    let result = match body {
        Some(b) => request.send_bytes(b),
        None => request.call(),
    };
    let response = match result {
        Ok(r) => r,
        Err(ureq::Error::Status(_, r)) => r,
        Err(e) => return Err(e.to_string()),
    };
    let mut headers = Vec::new();
    for name in response.headers_names() {
        for value in response.all(&name) {
            headers.push((name.clone(), value.to_owned()));
        }
    }
    let (status, status_text, url) = (
        response.status(),
        response.status_text().to_owned(),
        response.get_url().to_owned(),
    );
    let mut body = Vec::new();
    response
        .into_reader()
        .read_to_end(&mut body)
        .map_err(|e| e.to_string())?;
    Ok(HttpResponse {
        status,
        status_text,
        url,
        headers,
        body,
    })
}

pub enum WsCommand {
    Text(String),
    Binary(Vec<u8>),
    Close(u16, String),
}

/// The JS side of a socket: commands for its thread, and a wakeup for that thread's poll().
pub struct WebSocket {
    commands: Sender<WsCommand>,
    wake: UnixStream,
}

pub enum WsEvent {
    Open(String),
    Text(String),
    Binary(Vec<u8>),
    Error(String),
    /// code, reason, whether it closed cleanly
    Close(u16, String, bool),
}

impl WebSocket {
    /// Connects on a thread that calls `emit` with every event, the last being a close.
    pub fn connect(
        url: String,
        protocols: Vec<String>,
        emit: impl Fn(WsEvent) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (wake, woken) = UnixStream::pair()?;
        wake.set_nonblocking(true)?;
        woken.set_nonblocking(true)?;
        let (commands, received) = channel();
        std::thread::Builder::new().spawn(move || {
            let owed = Owed(emit);
            let (code, reason, clean) = ws_run(&owed.0, &url, &protocols, &received, &woken);
            (owed.0)(WsEvent::Close(code, reason, clean));
        })?;
        Ok(WebSocket { commands, wake })
    }

    /// Ignored once the socket's thread has finished: its close event is on the way.
    pub fn send(&self, command: WsCommand) {
        if self.commands.send(command).is_ok() {
            // full: a wakeup is already pending
            let _ = (&self.wake).write(&[1]);
        }
    }
}

type WsSocket = tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>;

/// (code, reason, wasClean) of the close event.
type WsClose = (u16, String, bool);

/// How long close() waits for the server's reply (Firefox's network.websocket.timeout.close).
const WS_CLOSE_TIMEOUT: Duration = Duration::from_secs(20);

fn abnormal() -> WsClose {
    (1006, String::new(), false)
}

fn would_block(e: &tungstenite::Error) -> bool {
    matches!(e, tungstenite::Error::Io(e) if e.kind() == ErrorKind::WouldBlock)
}

/// Waits up to `ms` (-1: forever) for `fd` to be ready for `events`.
fn poll_fds(fds: &mut [libc::pollfd], ms: i32) {
    let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, ms) };
    if n < 0 {
        for f in fds.iter_mut() {
            f.revents = 0;
        }
    }
}

/// Gives queued frames (a close reply) up to `limit` to go out.
fn flush_for(socket: &mut WsSocket, fd: RawFd, limit: Duration) {
    let deadline = Instant::now() + limit;
    loop {
        match socket.flush() {
            Err(e) if would_block(&e) => {}
            _ => return,
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        let mut fds = [libc::pollfd {
            fd,
            events: libc::POLLOUT,
            revents: 0,
        }];
        poll_fds(&mut fds, left.as_millis().clamp(1, i32::MAX as u128) as i32);
    }
}

/// JS is owed exactly one close event, even if the socket's thread panics.
struct Owed<F: Fn(WsEvent)>(F);

impl<F: Fn(WsEvent)> Drop for Owed<F> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            (self.0)(WsEvent::Error("WebSocket thread failed".into()));
            let (code, reason, clean) = abnormal();
            (self.0)(WsEvent::Close(code, reason, clean));
        }
    }
}

/// Runs a connection until it closes; dispatches everything but the close event.
fn ws_run(
    emit: &dyn Fn(WsEvent),
    url: &str,
    protocols: &[String],
    commands: &Receiver<WsCommand>,
    wake: &UnixStream,
) -> WsClose {
    use tungstenite::client::IntoClientRequest;
    use tungstenite::stream::MaybeTlsStream;
    use tungstenite::{Error, Message};

    let error = |e: String| emit(WsEvent::Error(e));
    let connect = || -> Result<_, String> {
        let mut request = url.into_client_request().map_err(|e| e.to_string())?;
        if !protocols.is_empty() {
            let value = protocols
                .join(", ")
                .parse()
                .map_err(|_| "invalid protocol")?;
            request
                .headers_mut()
                .insert("Sec-WebSocket-Protocol", value);
        }
        tungstenite::connect(request).map_err(|e| e.to_string())
    };
    let (mut socket, response) = match connect() {
        Ok(s) => s,
        Err(e) => {
            error(e);
            return abnormal();
        }
    };
    let tcp = match socket.get_ref() {
        MaybeTlsStream::Plain(s) => s,
        MaybeTlsStream::Rustls(s) => s.get_ref(),
        _ => {
            error("unsupported WebSocket stream".into());
            return abnormal();
        }
    };
    // Never block: a write the network can't take yet (a stalled uplink) must not stop
    // reads, or pings go unanswered and the server's FIN/RST is never seen. Writes that
    // would block stay queued in tungstenite and go out when poll() says writable.
    if let Err(e) = tcp.set_nonblocking(true) {
        error(e.to_string());
        return abnormal();
    }
    // small frames (game input, pongs) go out now, as browsers do
    let _ = tcp.set_nodelay(true);
    let fd = tcp.as_raw_fd();
    let protocol = response
        .headers()
        .get("Sec-WebSocket-Protocol")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    emit(WsEvent::Open(protocol));

    let mut detached = false;
    let mut closing: Option<Instant> = None;
    loop {
        // drain wakeups first: a command sent after this is followed by a new wakeup
        let mut sink = [0u8; 64];
        while !detached && matches!((&*wake).read(&mut sink), Ok(n) if n > 0) {}

        // JS -> socket (queued by tungstenite, flushed below)
        loop {
            let queued = match commands.try_recv() {
                Ok(WsCommand::Text(t)) => socket.write(Message::text(t)),
                Ok(WsCommand::Binary(b)) => socket.write(Message::binary(b)),
                Ok(WsCommand::Close(code, reason)) => {
                    closing.get_or_insert_with(|| Instant::now() + WS_CLOSE_TIMEOUT);
                    socket.close(Some(tungstenite::protocol::CloseFrame {
                        code: code.into(),
                        reason: reason.into(),
                    }))
                }
                Err(TryRecvError::Empty) => break,
                // the runtime is gone: close politely, stop listening for commands
                Err(TryRecvError::Disconnected) => {
                    if detached {
                        break;
                    }
                    detached = true;
                    closing.get_or_insert_with(|| Instant::now() + WS_CLOSE_TIMEOUT);
                    socket.close(None)
                }
            };
            match queued {
                Ok(()) => {}
                Err(e) if would_block(&e) => {}
                Err(Error::ConnectionClosed | Error::AlreadyClosed) => {}
                Err(Error::Io(e)) => {
                    error(e.to_string());
                    return abnormal();
                }
                Err(e) => error(e.to_string()),
            }
        }

        // socket -> JS: read until it would block (whole frames may sit in tungstenite's or
        // rustls' buffers, where poll() can't see them)
        loop {
            match socket.read() {
                Ok(Message::Text(t)) => emit(WsEvent::Text(t.to_string())),
                Ok(Message::Binary(b)) => emit(WsEvent::Binary(b.to_vec())),
                Ok(Message::Close(frame)) => {
                    let (code, reason) = frame
                        .map(|f| (u16::from(f.code), f.reason.to_string()))
                        .unwrap_or((1005, String::new()));
                    // tungstenite queued the close reply
                    flush_for(&mut socket, fd, Duration::from_secs(1));
                    return (code, reason, true);
                }
                // pings: tungstenite queues the pong, flushed below
                Ok(_) => {}
                Err(e) if would_block(&e) => break,
                Err(Error::Io(e)) if e.kind() == ErrorKind::Interrupted => {}
                Err(Error::ConnectionClosed | Error::AlreadyClosed) => {
                    return (1000, String::new(), true);
                }
                Err(e) => {
                    error(e.to_string());
                    return abnormal();
                }
            }
        }

        // frames from JS, pongs, close frames
        let want_write = match socket.flush() {
            Ok(()) => false,
            Err(e) if would_block(&e) => true,
            Err(Error::ConnectionClosed | Error::AlreadyClosed) => false,
            Err(Error::Io(e)) => {
                error(e.to_string());
                return abnormal();
            }
            Err(e) => {
                error(e.to_string());
                false
            }
        };

        // a peer that never answers our close frame
        if closing.is_some_and(|deadline| Instant::now() >= deadline) {
            return abnormal();
        }

        let mut fds = [
            libc::pollfd {
                fd,
                events: libc::POLLIN | if want_write { libc::POLLOUT } else { 0 },
                revents: 0,
            },
            libc::pollfd {
                // negative: ignored once the JS side is gone (its end would poll as hung up)
                fd: if detached { -1 } else { wake.as_raw_fd() },
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        poll_fds(&mut fds, 1000);
    }
}

static DEV_BOOT_COMPLETE: AtomicBool = AtomicBool::new(false);

thread_local! {
    static PUMPING: Cell<bool> = const { Cell::new(false) };
}

/// `ns:module` `setDevBootComplete`: stops pumping the loop during URL imports.
pub fn set_dev_boot_complete(done: bool) {
    DEV_BOOT_COMPLETE.store(done, Ordering::Relaxed);
}

/// Until dev boot completes, fetches off-thread and keeps the loop running meanwhile.
fn get_module(main_loop: Option<&MainLoop>, url: &str) -> Result<HttpResponse, String> {
    let main_loop = main_loop.filter(|_| !DEV_BOOT_COMPLETE.load(Ordering::Relaxed) && !PUMPING.get());
    let Some(main_loop) = main_loop else {
        return http("GET", url, &[], None, true);
    };
    let (tx, rx) = channel();
    let (owned, wake) = (url.to_owned(), main_loop.clone());
    std::thread::spawn(move || {
        let _ = tx.send(http("GET", &owned, &[], None, true));
        wake.wake();
    });
    PUMPING.set(true);
    let result = loop {
        match rx.try_recv() {
            Ok(r) => break r,
            Err(TryRecvError::Empty) => {
                main_loop.iterate(true);
            }
            Err(TryRecvError::Disconnected) => break Err(format!("{url}: fetch failed")),
        }
    };
    PUMPING.set(false);
    result
}

/// Blocking GET for URL modules. `main_loop` is this thread's, if it has a runtime.
pub fn fetch_text(main_loop: Option<&MainLoop>, url: &str) -> Result<String, String> {
    let r = get_module(main_loop, url)?;
    // an https module may redirect to http
    crate::resolve::check_remote(&r.url)?;
    if r.status >= 400 {
        return Err(format!("{url}: HTTP {}", r.status));
    }
    String::from_utf8(r.body).map_err(|_| format!("{url}: not UTF-8"))
}
