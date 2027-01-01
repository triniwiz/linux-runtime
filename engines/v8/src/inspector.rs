//! V8's inspector as the engine's js_debugger_* host API, for DevTools.

use nativescript_napi::sys::{js_debugger_host, napi_runtime};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::{c_char, c_void};
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};
use v8::inspector::{
    Channel, ChannelImpl, StringBuffer, StringView, V8Inspector, V8InspectorClient, V8InspectorClientImpl,
    V8InspectorClientTrustLevel, V8InspectorSession,
};

const GROUP: i32 = 1;

enum Event {
    Connected(u64),
    Message(u64, Vec<u8>),
    Disconnected(u64),
}

/// Connections and messages from DevTools, queued for the JS thread to handle in order.
struct Inbox {
    host: js_debugger_host,
    isolate: v8::IsolateHandle,
    events: Mutex<VecDeque<Event>>,
    ready: Condvar,
}
// SAFETY: the host takes calls from any thread
unsafe impl Send for Inbox {}
unsafe impl Sync for Inbox {}

static INBOX: Mutex<Option<Arc<Inbox>>> = Mutex::new(None);

struct Inspector {
    // dropped before the inspector it belongs to
    session: Option<(u64, Rc<V8InspectorSession>)>,
    inspector: V8Inspector,
}

thread_local! {
    static INSPECTOR: RefCell<Option<Inspector>> = const { RefCell::new(None) };
    static PAUSED: Cell<bool> = const { Cell::new(false) };
}

struct Client {
    context: NonNull<v8::Context>,
    inbox: Arc<Inbox>,
}

impl V8InspectorClientImpl for Client {
    /// Blocks the JS thread at a breakpoint and only handles messages from DevTools.
    fn run_message_loop_on_pause(&self, _group: i32) {
        PAUSED.set(true);
        while PAUSED.get() {
            let event = {
                let mut events = self.inbox.events.lock().unwrap();
                while events.is_empty() {
                    events = self.inbox.ready.wait(events).unwrap();
                }
                events.pop_front().unwrap()
            };
            handle(&self.inbox, event);
        }
    }

    fn quit_message_loop_on_pause(&self) {
        PAUSED.set(false);
    }

    fn ensure_default_context_in_group(&self, _group: i32) -> Option<v8::Local<'_, v8::Context>> {
        // SAFETY: the slot of a handle that is never freed
        Some(unsafe { local(self.context) })
    }
}

unsafe fn local<'s>(context: NonNull<v8::Context>) -> v8::Local<'s, v8::Context> {
    std::mem::transmute(context)
}

struct Out {
    inbox: Arc<Inbox>,
    connection: u64,
}

impl Out {
    fn send(&self, message: v8::UniquePtr<StringBuffer>) {
        if let Some(message) = message.as_ref() {
            let (text, host) = (message.string().to_string(), &self.inbox.host);
            unsafe { (host.send)(host.context, self.connection, text.as_ptr().cast(), text.len()) };
        }
    }
}

impl ChannelImpl for Out {
    fn send_response(&self, _id: i32, message: v8::UniquePtr<StringBuffer>) {
        self.send(message);
    }
    fn send_notification(&self, message: v8::UniquePtr<StringBuffer>) {
        self.send(message);
    }
    fn flush_protocol_notifications(&self) {}
}

fn session(connection: u64) -> Option<Rc<V8InspectorSession>> {
    INSPECTOR.with_borrow(|i| {
        let (own, session) = i.as_ref()?.session.as_ref()?;
        (*own == connection).then(|| session.clone())
    })
}

fn handle(inbox: &Arc<Inbox>, event: Event) {
    match event {
        Event::Connected(connection) => INSPECTOR.with_borrow_mut(|i| {
            if let Some(i) = i {
                let channel = Channel::new(Box::new(Out { inbox: inbox.clone(), connection }));
                let session = i.inspector.connect(GROUP, channel, StringView::empty(), V8InspectorClientTrustLevel::FullyTrusted);
                i.session = Some((connection, Rc::new(session)));
            }
        }),
        Event::Message(connection, message) => {
            if let Some(session) = session(connection) {
                session.dispatch_protocol_message(StringView::from(&message[..]));
            }
        }
        Event::Disconnected(connection) => {
            let gone = INSPECTOR.with_borrow_mut(|i| i.as_mut()?.session.take_if(|(own, _)| *own == connection));
            if gone.is_some() {
                PAUSED.set(false);
            }
        }
    }
}

fn handle_all(inbox: &Arc<Inbox>) {
    loop {
        let event = inbox.events.lock().unwrap().pop_front();
        let Some(event) = event else { break };
        handle(inbox, event);
    }
}

unsafe extern "C" fn run_task(data: *mut c_void, cancelled: bool) {
    let inbox = Arc::from_raw(data as *const Inbox);
    if !cancelled {
        handle_all(&inbox);
    }
}

unsafe extern "C" fn interrupt(_: v8::UnsafeRawIsolatePtr, _: *mut c_void) {
    let inbox = INBOX.lock().unwrap().clone();
    if let Some(inbox) = inbox {
        handle_all(&inbox);
    }
}

impl Inbox {
    fn add(self: &Arc<Self>, event: Event) {
        self.events.lock().unwrap().push_back(event);
        self.ready.notify_all();
        let data = Arc::into_raw(self.clone()) as *mut c_void;
        unsafe { (self.host.post)(self.host.context, run_task, data) };
    }
}

#[no_mangle]
unsafe extern "C" fn ns_v8_debugger_start(isolate: *mut v8::RealIsolate, context: NonNull<v8::Context>, host: *const js_debugger_host) -> i32 {
    let mut isolate = v8::Isolate::from_raw_ptr(isolate);
    let js_debugger_host { context: owner, post, send } = *host;
    let inbox = Arc::new(Inbox {
        host: js_debugger_host { context: owner, post, send },
        isolate: isolate.thread_safe_handle(),
        events: Default::default(),
        ready: Default::default(),
    });
    let client = V8InspectorClient::new(Box::new(Client { context, inbox: inbox.clone() }));
    let inspector = V8Inspector::create(&mut isolate, client);
    inspector.context_created(local(context), GROUP, StringView::from(&b"NativeScript"[..]), StringView::empty());
    INSPECTOR.set(Some(Inspector { session: None, inspector }));
    *INBOX.lock().unwrap() = Some(inbox);
    1
}

/// Must run before the isolate is disposed.
pub fn stop() {
    if INSPECTOR.take().is_some() {
        *INBOX.lock().unwrap() = None;
    }
}

struct Session {
    inbox: Arc<Inbox>,
    connection: u64,
}

#[no_mangle]
unsafe extern "C" fn js_debugger_connect(_: napi_runtime, connection: u64) -> *mut c_void {
    let Some(inbox) = INBOX.lock().unwrap().clone() else { return std::ptr::null_mut() };
    inbox.add(Event::Connected(connection));
    Box::into_raw(Box::new(Session { inbox, connection })).cast()
}

#[no_mangle]
unsafe extern "C" fn js_debugger_receive(session: *mut c_void, json: *const c_char, length: usize) {
    let Some(Session { inbox, connection }) = session.cast::<Session>().as_ref() else { return };
    let message = std::slice::from_raw_parts(json.cast::<u8>(), length).to_vec();
    let pauses = message.windows(16).any(|w| w == br#""Debugger.pause""#);
    inbox.add(Event::Message(*connection, message));
    if pauses {
        // the script may never return to the event loop
        inbox.isolate.request_interrupt(interrupt, std::ptr::null_mut());
    }
}

#[no_mangle]
unsafe extern "C" fn js_debugger_disconnect(session: *mut c_void) {
    if !session.is_null() {
        let session = Box::from_raw(session.cast::<Session>());
        session.inbox.add(Event::Disconnected(session.connection));
    }
}
