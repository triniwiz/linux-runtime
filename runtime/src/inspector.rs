//! Chrome DevTools Protocol over V8's inspector (`--inspect`), and the natives of `ns:inspector`.

use crate::event_loop::{post, post_state, with_js, with_js_final};
use crate::state::State;
use nativescript_core::main_loop::MainLoop;
use nativescript_core::platform::TITLE;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use v8::inspector::{
    Channel, ChannelImpl, Inspectable, InspectableImpl, StringBuffer, StringView, V8Inspector,
    V8InspectorClient, V8InspectorClientImpl, V8InspectorClientTrustLevel, V8InspectorSession,
};

type Args<'s> = v8::FunctionCallbackArguments<'s>;
type Rv<'s> = v8::ReturnValue<'s, v8::Value>;

const GROUP: i32 = 1;
/// Id of the commands the runtime sends a session itself; their answers stay here.
const OWN_COMMAND: i32 = i32::MIN;

/// Frontend connections, numbered from 1 and never reused.
static CONNECTIONS: AtomicU64 = AtomicU64::new(0);

/// Messages from the DevTools frontend, read by the JS thread.
#[derive(Default)]
struct Inbox {
    /// (connection, message)
    queue: Mutex<VecDeque<(u64, String)>>,
    ready: Condvar,
    connected: AtomicBool,
}

/// Domains V8 doesn't implement. Never borrowed while JS runs.
#[derive(Default)]
struct Domains {
    /// `__registerDomainDispatcher` domains and the function their commands go to
    legacy: HashSet<String>,
    legacy_dispatch: Option<v8::Global<v8::Function>>,
    /// ns:inspector's, once it loaded
    router: Option<v8::Global<v8::Object>>,
    /// enabled by the frontend before the router attached
    remembered: HashSet<String>,
    /// per domain, a mark unique to the frontend's last enable or disable
    marks: HashMap<String, u64>,
    last_mark: u64,
    /// the frontend's own `Debugger.setSkipAllPauses`
    skip_all_pauses: bool,
}

struct Subtype {
    id: u64,
    prototype: v8::Global<v8::Object>,
    name: String,
    describe: Option<v8::Global<v8::Function>>,
}

#[derive(Default)]
struct Subtypes {
    /// newest last: the newest registration on a prototype wins
    list: Vec<Subtype>,
    last_id: u64,
    /// a value a describe function logs is described by its constructor's name
    describing: bool,
}

pub struct Inspector {
    // the session must drop before the inspector
    session: Option<Rc<V8InspectorSession>>,
    connection: u64,
    domains: RefCell<Domains>,
    subtypes: Rc<RefCell<Subtypes>>,
    inspector: V8Inspector,
    inbox: Arc<Inbox>,
    outbox: Arc<Mutex<Option<Sender<String>>>>,
    waiting: Rc<Cell<bool>>,
    paused: Rc<Cell<bool>>,
}

struct Client {
    state: *const State,
    /// leaked Global slot of the main context, usable as a Local
    context: std::ptr::NonNull<v8::Context>,
    paused: Rc<Cell<bool>>,
    waiting: Rc<Cell<bool>>,
    subtypes: Rc<RefCell<Subtypes>>,
}

impl V8InspectorClientImpl for Client {
    /// Blocks the JS thread at a breakpoint, serving DevTools messages only.
    fn run_message_loop_on_pause(&self, _group: i32) {
        let st = unsafe { &*self.state };
        self.paused.set(true);
        while self.paused.get() {
            let Some(inbox) = st
                .inspector
                .borrow()
                .as_ref()
                .filter(|i| i.session.is_some())
                .map(|i| i.inbox.clone())
            else {
                break;
            };
            let message = {
                let mut queue = inbox.queue.lock().unwrap();
                loop {
                    if let Some(m) = queue.pop_front() {
                        break Some(m);
                    }
                    if !inbox.connected.load(Ordering::SeqCst) {
                        break None;
                    }
                    queue = inbox
                        .ready
                        .wait_timeout(queue, Duration::from_millis(100))
                        .unwrap()
                        .0;
                }
            };
            match message {
                Some((connection, m)) => dispatch(st, connection, &m),
                None => break,
            }
        }
        self.paused.set(false);
    }

    fn quit_message_loop_on_pause(&self) {
        self.paused.set(false);
    }

    fn run_if_waiting_for_debugger(&self, _group: i32) {
        self.waiting.set(false);
    }

    fn ensure_default_context_in_group(&self, _group: i32) -> Option<v8::Local<'_, v8::Context>> {
        Some(unsafe {
            std::mem::transmute::<std::ptr::NonNull<v8::Context>, v8::Local<'_, v8::Context>>(
                self.context,
            )
        })
    }

    fn resource_name_to_url(&self, name: &StringView) -> Option<v8::UniquePtr<StringBuffer>> {
        let url = file_url(&name.to_string())?;
        Some(StringBuffer::create(StringView::from(url.as_bytes())))
    }

    /// Called for every object V8 mirrors, preview properties included, so it runs no JS.
    fn value_subtype<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        value: v8::Local<'s, v8::Value>,
    ) -> Option<v8::UniquePtr<StringBuffer>> {
        let subtypes = self.subtypes.borrow();
        let (index, _) = match_subtype(scope, &subtypes.list, value)?;
        let name = &subtypes.list[index].name;
        Some(StringBuffer::create(StringView::from(name.as_bytes())))
    }

    fn description_for_value_subtype<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        value: v8::Local<'s, v8::Value>,
    ) -> Option<v8::UniquePtr<StringBuffer>> {
        let (describe, instance) = {
            let subtypes = self.subtypes.borrow();
            let (index, instance) = match_subtype(scope, &subtypes.list, value)?;
            let describe = (!subtypes.describing)
                .then(|| subtypes.list[index].describe.clone())
                .flatten();
            (describe, instance)
        };
        let mut text = None;
        if let Some(describe) = describe.filter(|_| !scope.is_execution_terminating()) {
            // as in Chrome, where labels are native, building a mirror never pauses
            let st = unsafe { &*self.state };
            let skipped = skip_all_pauses(st, true);
            self.subtypes.borrow_mut().describing = true;
            {
                v8::tc_scope!(let tc, scope);
                let f = v8::Local::new(tc, &describe);
                let recv = v8::undefined(tc).into();
                text = f
                    .call(tc, recv, &[instance.into()])
                    .and_then(|v| v8::Local::<v8::String>::try_from(v).ok())
                    .filter(|s| s.length() > 0)
                    .map(|s| s.to_rust_string_lossy(tc));
            }
            self.subtypes.borrow_mut().describing = false;
            if skipped {
                skip_all_pauses(st, false);
            }
        }
        let text = match text {
            Some(text) => v8::String::new(scope, &text)?,
            None => instance.get_constructor_name(),
        };
        // the frontend reads a node's description as `name#id.class` and shows only its start
        const MAX_DESCRIPTION: usize = 1000;
        let mut units = vec![0u16; text.length().min(MAX_DESCRIPTION)];
        text.write_v2(scope, 0, &mut units, v8::WriteFlags::empty());
        if units.len() < text.length() && units.last().is_some_and(|u| (0xD800..0xDC00).contains(u))
        {
            units.pop();
        }
        Some(StringBuffer::create(StringView::from(&units[..])))
    }
}

fn file_url(name: &str) -> Option<String> {
    name.starts_with('/')
        .then(|| nativescript_core::resolve::path_to_file_url(std::path::Path::new(name)))
}

/// The registration `value` (a Proxy: its target) belongs to, and that object. Runs no JS.
fn match_subtype<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    list: &[Subtype],
    value: v8::Local<'s, v8::Value>,
) -> Option<(usize, v8::Local<'s, v8::Object>)> {
    if list.is_empty() || !value.is_object() {
        return None;
    }
    let mut current = value;
    while let Ok(proxy) = v8::Local::<v8::Proxy>::try_from(current) {
        current = proxy.get_target(scope);
    }
    let object = v8::Local::<v8::Object>::try_from(current).ok()?;
    let mut level = object.get_prototype(scope);
    let mut found = None;
    while let Some(prototype) = level.and_then(|l| v8::Local::<v8::Object>::try_from(l).ok()) {
        found = list.iter().rposition(|s| s.prototype == prototype);
        if found.is_some() {
            break;
        }
        level = prototype.get_prototype(scope);
    }
    let index = found?;
    // as in Chrome, a class's prototype is not one of its instances
    (!is_constructor_prototype(scope, object)).then_some((index, object))
}

/// The own data property `name`, read without running JS (no trap, no getter).
fn own_data<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    object: v8::Local<'s, v8::Object>,
    name: &str,
) -> Option<v8::Local<'s, v8::Value>> {
    if object.is_proxy() {
        return None;
    }
    let key = v8::String::new(scope, name)?.into();
    if !object.has_real_named_property(scope, key)? {
        return None;
    }
    let descriptor = object.get_own_property_descriptor(scope, key)?;
    let descriptor = v8::Local::<v8::Object>::try_from(descriptor).ok()?;
    let value = v8::String::new(scope, "value")?;
    if !descriptor.has_real_named_property(scope, value.into())? {
        return None;
    }
    descriptor.get(scope, value.into())
}

fn is_constructor_prototype<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    object: v8::Local<'s, v8::Object>,
) -> bool {
    v8::tc_scope!(let tc, scope);
    let Some(constructor) = own_data(tc, object, "constructor")
        .and_then(|c| v8::Local::<v8::Function>::try_from(c).ok())
    else {
        return false;
    };
    own_data(tc, constructor.into(), "prototype").is_some_and(|p| p == object)
}

struct Out(Arc<Mutex<Option<Sender<String>>>>);

impl Out {
    fn send(&self, message: v8::UniquePtr<StringBuffer>) {
        let Some(message) = message.as_ref() else {
            return;
        };
        if let Some(tx) = self.0.lock().unwrap().as_ref() {
            let _ = tx.send(message.string().to_string());
        }
    }
}

impl ChannelImpl for Out {
    fn send_response(&self, call_id: i32, message: v8::UniquePtr<StringBuffer>) {
        if call_id != OWN_COMMAND {
            self.send(message);
        }
    }
    fn send_notification(&self, message: v8::UniquePtr<StringBuffer>) {
        self.send(message);
    }
    fn flush_protocol_notifications(&self) {}
}

fn session_for(st: &State, connection: u64) -> Option<Rc<V8InspectorSession>> {
    let inspector = st.inspector.try_borrow().ok()?;
    let i = inspector.as_ref().filter(|i| i.connection == connection)?;
    i.session.clone()
}

fn current_connection(st: &State) -> Option<u64> {
    let inspector = st.inspector.try_borrow().ok()?;
    let i = inspector.as_ref().filter(|i| i.session.is_some())?;
    Some(i.connection)
}

/// Sets the session's skip-all-pauses, or puts the frontend's own setting back; false
/// without a session.
fn skip_all_pauses(st: &State, skip: bool) -> bool {
    let Some(session) = current_connection(st).and_then(|c| session_for(st, c)) else {
        return false;
    };
    let skip = skip
        || st
            .inspector
            .borrow()
            .as_ref()
            .is_some_and(|i| i.domains.borrow().skip_all_pauses);
    let message = format!(
        r#"{{"id":{OWN_COMMAND},"method":"Debugger.setSkipAllPauses","params":{{"skip":{skip}}}}}"#
    );
    session.dispatch_protocol_message(StringView::from(message.as_bytes()));
    true
}

fn with_domains<R>(st: &State, f: impl FnOnce(&mut Domains) -> R) -> Option<R> {
    let inspector = st.inspector.borrow();
    let i = inspector.as_ref()?;
    let mut domains = i.domains.borrow_mut();
    Some(f(&mut domains))
}

fn is_paused(st: &State) -> bool {
    st.inspector
        .borrow()
        .as_ref()
        .is_some_and(|i| i.paused.get())
}

/// Dispatches queued frontend messages (outside of pauses).
fn pump(st: &State) {
    let Some(inbox) = st.inspector.borrow().as_ref().map(|i| i.inbox.clone()) else {
        return;
    };
    loop {
        let Some((connection, m)) = inbox.queue.lock().unwrap().pop_front() else {
            break;
        };
        dispatch(st, connection, &m);
    }
}

/// `"method":"Domain.name"` of a CDP message, without parsing all of it.
fn method_of(message: &str) -> Option<&str> {
    let start = message.find("\"method\":\"")? + 10;
    let end = message[start..].find('"')?;
    Some(&message[start..start + end])
}

fn is_v8_method(method: &str) -> bool {
    V8InspectorSession::can_dispatch_method(StringView::from(method.as_bytes()))
}

/// A frontend's message: V8's domains go to V8, the rest through ns:inspector's router,
/// then `__registerDomainDispatcher` objects, then V8, which answers that it doesn't know them.
fn dispatch(st: &State, connection: u64, message: &str) {
    // ids only grow: a newer frontend whose connect is still queued behind this message
    if st
        .inspector
        .borrow()
        .as_ref()
        .is_some_and(|i| connection > i.connection)
    {
        connect(st, connection);
    }
    let Some(session) = session_for(st, connection) else {
        return;
    };
    let Some(method) = method_of(message).filter(|m| !is_v8_method(m)) else {
        match method_of(message) {
            Some("Debugger.setSkipAllPauses") => {
                let skip = serde_json::from_str::<serde_json::Value>(message)
                    .is_ok_and(|m| m["params"]["skip"] == true);
                with_domains(st, |d| d.skip_all_pauses = skip);
            }
            Some("Debugger.enable" | "Debugger.disable") => {
                with_domains(st, |d| d.skip_all_pauses = false);
            }
            _ => {}
        }
        session.dispatch_protocol_message(StringView::from(message.as_bytes()));
        return;
    };
    let run = |scope: &mut v8::PinScope<'_, '_>| {
        dispatch_js_domain(scope, st, connection, method, message)
    };
    // no microtask checkpoint while paused: it would run the app's promise callbacks in paused JS
    if is_paused(st) {
        with_js_final(st, run);
    } else {
        with_js(st, run);
    }
}

fn dispatch_js_domain(
    scope: &mut v8::PinScope<'_, '_>,
    st: &State,
    connection: u64,
    method: &str,
    message: &str,
) {
    let (domain, command) = method.split_once('.').unwrap_or((method, ""));
    let Some((router, mark)) = with_domains(st, |d| {
        let mark = if command == "enable" || command == "disable" {
            d.last_mark += 1;
            d.marks.insert(domain.to_owned(), d.last_mark);
            d.last_mark
        } else {
            d.marks.get(domain).copied().unwrap_or(0)
        };
        if command == "disable" {
            d.remembered.remove(domain);
        }
        (d.router.clone(), mark)
    }) else {
        return;
    };
    if let Some(router) = router {
        let text = v8::String::new(scope, message).unwrap();
        let parsed =
            v8::json::parse(scope, text).and_then(|m| v8::Local::<v8::Object>::try_from(m).ok());
        if let Some(parsed) = parsed {
            let id = get(scope, parsed, "id");
            let params = get(scope, parsed, "params");
            let args = [
                v8::Number::new(scope, connection as f64).into(),
                id,
                v8::String::new(scope, domain).unwrap().into(),
                v8::String::new(scope, command).unwrap().into(),
                params,
                text.into(),
            ];
            let answered = call_router(scope, &router, "dispatch", &args).unwrap_or(true);
            // a handler may have paused, and the frontend left meanwhile
            if answered || session_for(st, connection).is_none() {
                return;
            }
        }
    }
    dispatch_past_router(scope, st, connection, domain, command, message, mark);
}

fn get<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    object: v8::Local<'s, v8::Object>,
    key: &str,
) -> v8::Local<'s, v8::Value> {
    let key = v8::String::new(scope, key).unwrap();
    object
        .get(scope, key.into())
        .unwrap_or_else(|| v8::undefined(scope).into())
}

/// Whether `router[name](...args)` returned a truthy value; `None` when it threw. What
/// escapes the router's own try/catch (a stack overflow) is logged.
fn call_router<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    router: &v8::Global<v8::Object>,
    name: &str,
    args: &[v8::Local<'s, v8::Value>],
) -> Option<bool> {
    v8::tc_scope!(let tc, scope);
    let router = v8::Local::new(tc, router);
    let f = v8::Local::<v8::Function>::try_from(get(tc, router, name)).ok()?;
    let result = f.call(tc, router.into(), args).map(|r| r.boolean_value(tc));
    if tc.has_caught() && !tc.has_terminated() {
        let text = tc
            .message()
            .map(|m| m.get(tc).to_rust_string_lossy(tc))
            .unwrap_or_default();
        eprintln!("ns:inspector: {text}");
    }
    result
}

/// Everything after ns:inspector: a `__registerDomainDispatcher` object, then V8.
fn dispatch_past_router(
    scope: &mut v8::PinScope<'_, '_>,
    st: &State,
    connection: u64,
    domain: &str,
    command: &str,
    message: &str,
    mark: u64,
) {
    let legacy = with_domains(st, |d| {
        d.legacy.contains(domain).then(|| d.legacy_dispatch.clone())
    })
    .flatten()
    .flatten();
    if let Some(legacy) = legacy {
        let f = v8::Local::new(scope, &legacy);
        let recv = v8::undefined(scope).into();
        let args = [
            v8::String::new(scope, message).unwrap().into(),
            v8::Number::new(scope, connection as f64).into(),
            v8::Number::new(scope, mark as f64).into(),
        ];
        if f.call(scope, recv, &args)
            .is_none_or(|handled| handled.boolean_value(scope))
        {
            return;
        }
    }
    // nothing handles the domain yet, so the enable stands
    if command == "enable" {
        enable_stands(scope, st, connection, domain, mark);
    }
    if let Some(session) = session_for(st, connection) {
        session.dispatch_protocol_message(StringView::from(message.as_bytes()));
    }
}

/// The frontend has `domain` enabled as of its command `mark`, unless it sent another
/// enable or disable since: the router is told, or it is remembered for when it attaches.
fn enable_stands(
    scope: &mut v8::PinScope<'_, '_>,
    st: &State,
    connection: u64,
    domain: &str,
    mark: u64,
) {
    if session_for(st, connection).is_none() {
        return;
    }
    let router = with_domains(st, |d| {
        if d.marks.get(domain).copied().unwrap_or(0) != mark {
            return None;
        }
        if d.router.is_none() {
            d.remembered.insert(domain.to_owned());
        }
        d.router.clone()
    })
    .flatten();
    if let Some(router) = router {
        let args = [
            v8::Number::new(scope, connection as f64).into(),
            v8::String::new(scope, domain).unwrap().into(),
        ];
        call_router(scope, &router, "enabled", &args);
    }
}

/// Whether an inspector is running (JS domains are only created then).
pub fn is_active(st: &State) -> bool {
    st.inspector.borrow().is_some()
}

pub fn register_js_domain(st: &State, domain: String, dispatch: v8::Global<v8::Function>) {
    with_domains(st, |d| {
        d.legacy.insert(domain);
        d.legacy_dispatch = Some(dispatch);
    });
}

/// A `__registerDomainDispatcher` enable succeeded, or a disable failed.
pub fn js_domain_enabled(
    scope: &mut v8::PinScope<'_, '_>,
    st: &State,
    domain: &str,
    connection: u64,
    mark: u64,
) {
    enable_stands(scope, st, connection, domain, mark);
}

/// Sends a message from JS to frontend `connection`, or to the current one.
pub fn send_from_js(st: &State, message: String, connection: Option<u64>) {
    if let Some(i) = st.inspector.borrow().as_ref() {
        if connection.is_some_and(|c| c != i.connection) {
            return;
        }
        if let Some(tx) = i.outbox.lock().unwrap().as_ref() {
            let _ = tx.send(message);
        }
    }
}

fn connect(st: &State, connection: u64) {
    if st
        .inspector
        .borrow()
        .as_ref()
        .is_some_and(|i| i.session.is_some() && i.connection != connection)
    {
        let previous = st.inspector.borrow().as_ref().map_or(0, |i| i.connection);
        disconnect(st, previous);
    }
    let mut inspector = st.inspector.borrow_mut();
    let Some(i) = inspector.as_mut().filter(|i| i.session.is_none()) else {
        return;
    };
    let channel = Channel::new(Box::new(Out(i.outbox.clone())));
    let session = i.inspector.connect(
        GROUP,
        channel,
        StringView::empty(),
        V8InspectorClientTrustLevel::FullyTrusted,
    );
    i.session = Some(Rc::new(session));
    i.connection = connection;
}

fn disconnect(st: &State, connection: u64) {
    let router = {
        let mut inspector = st.inspector.borrow_mut();
        let Some(i) = inspector
            .as_mut()
            .filter(|i| i.connection == connection && i.session.is_some())
        else {
            return;
        };
        i.session = None;
        let mut d = i.domains.borrow_mut();
        d.remembered.clear();
        d.marks.clear();
        d.skip_all_pauses = false;
        d.router.clone()
    };
    if let Some(router) = router {
        with_js(st, |scope| {
            let args = [v8::Number::new(scope, connection as f64).into()];
            call_router(scope, &router, "closed", &args);
        });
    }
}

/// Starts the inspector server on `port`; with `wait` the caller should call
/// [`wait_for_debugger`] before running user code.
pub fn start(st: &Rc<State>, port: u16, title: &str) -> Result<(), String> {
    let isolate = unsafe { &mut *st.isolate.get() };
    let paused = Rc::new(Cell::new(false));
    let waiting = Rc::new(Cell::new(false));
    let subtypes = Rc::new(RefCell::new(Subtypes::default()));
    let context = st.context.borrow().clone().ok_or("no context")?.into_raw();
    let client = V8InspectorClient::new(Box::new(Client {
        state: Rc::as_ptr(st),
        context,
        paused: paused.clone(),
        waiting: waiting.clone(),
        subtypes: subtypes.clone(),
    }));
    let inspector = V8Inspector::create(isolate, client);
    with_js(st, |scope| {
        let context = scope.get_current_context();
        let name = format!("NativeScript {title}");
        inspector.context_created(
            context,
            GROUP,
            StringView::from(name.as_bytes()),
            StringView::empty(),
        );
    });
    let inbox = Arc::new(Inbox::default());
    let outbox = Arc::new(Mutex::new(None));
    *st.inspector.borrow_mut() = Some(Inspector {
        inspector,
        session: None,
        connection: 0,
        domains: Default::default(),
        subtypes,
        inbox: inbox.clone(),
        outbox: outbox.clone(),
        waiting,
        paused,
    });

    let listener = TcpListener::bind(("127.0.0.1", port))
        .map_err(|e| format!("inspector port {port}: {e}"))?;
    // unguessable: web pages can open WebSockets to localhost
    let r = nativescript_core::nsbundle::crypto::random::<16>();
    let hex = nativescript_core::nsbundle::crypto::to_hex(&r);
    let id = format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    );
    eprintln!("Debugger listening on ws://127.0.0.1:{port}/{id}");
    eprintln!(
        "Open chrome://inspect or devtools://devtools/bundled/js_app.html?ws=127.0.0.1:{port}/{id}"
    );
    let main_loop = st.main_loop.clone();
    let title = title.to_owned();
    let interrupt = Interrupt {
        isolate: isolate.thread_safe_handle(),
        state: Rc::as_ptr(st) as usize,
    };
    std::thread::Builder::new()
        .name("inspector".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                serve(
                    stream, port, &id, &title, &main_loop, &inbox, &outbox, &interrupt,
                );
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// `--inspect-brk`: waits for a frontend's `Runtime.runIfWaitingForDebugger` (or 3 s after it
/// connects, for frontends that never send it), then stops before any app code runs.
pub fn wait_for_debugger(st: &State) {
    let Some(inbox) = st.inspector.borrow().as_ref().map(|i| i.inbox.clone()) else {
        return;
    };
    eprintln!("Waiting for the debugger to attach...");
    let waiting = || {
        st.inspector
            .borrow()
            .as_ref()
            .is_some_and(|i| i.waiting.get())
    };
    if let Some(i) = st.inspector.borrow().as_ref() {
        i.waiting.set(true);
    }
    let mut deadline: Option<std::time::Instant> = None;
    while waiting() {
        let message = {
            let mut queue = inbox.queue.lock().unwrap();
            loop {
                if let Some(m) = queue.pop_front() {
                    break Some(m);
                }
                if deadline.is_some_and(|d| std::time::Instant::now() >= d) {
                    break None;
                }
                queue = inbox
                    .ready
                    .wait_timeout(queue, Duration::from_millis(100))
                    .unwrap()
                    .0;
            }
        };
        let Some((connection, message)) = message else {
            break;
        };
        if current_connection(st).is_none() {
            connect(st, connection);
            deadline = Some(std::time::Instant::now() + Duration::from_secs(3));
        }
        with_js(st, |_| dispatch(st, connection, &message));
    }
    if let Some(i) = st.inspector.borrow().as_ref() {
        i.waiting.set(false);
    }
    // a scheduled pause doesn't stop in an ES module entry; this runs before it
    if current_connection(st).is_some() {
        with_js(st, |scope| {
            let source = v8::String::new(scope, "debugger;").unwrap();
            if let Some(script) = v8::Script::compile(scope, source, None) {
                script.run(scope);
            }
        });
    }
}

/// `(function (exports, binding, primordials) { ... })`, the ns:inspector module.
pub fn module_function<'s>(scope: &mut v8::PinScope<'s, '_>) -> Option<v8::Local<'s, v8::Value>> {
    let source = concat!(
        "(function (exports, binding, primordials) {\n",
        include_str!("../../core/js/inspector.js"),
        "\n})"
    );
    let source = v8::String::new(scope, source)?;
    let name = v8::String::new(scope, "nativescript:inspector")?;
    let origin = v8::ScriptOrigin::new(
        scope,
        name.into(),
        0,
        0,
        false,
        0,
        None,
        false,
        false,
        false,
        None,
    );
    v8::Script::compile(scope, source, Some(&origin))?.run(scope)
}

/// ns:inspector's natives that need the inspector; `None` without one (workers, no
/// `--inspect`), where builtins.js's stubs stand in.
pub fn binding<'s>(scope: &mut v8::PinScope<'s, '_>) -> Option<v8::Local<'s, v8::Object>> {
    if !is_active(&crate::state::state(scope)) {
        return None;
    }
    let binding = v8::Object::new(scope);
    macro_rules! set {
        ($name:literal, $f:expr) => {{
            let f = v8::Function::new(scope, $f)?;
            let k = v8::String::new(scope, $name)?;
            binding.set(scope, k.into(), f.into());
        }};
    }
    let k = v8::String::new(scope, "available")?;
    let t = v8::Boolean::new(scope, true);
    binding.set(scope, k.into(), t.into());
    set!("attach", attach);
    set!("checkDomain", check_domain);
    set!("passOn", pass_on);
    set!("addSubtype", add_subtype);
    set!("removeSubtype", remove_subtype);
    set!("connections", connections);
    set!("send", send);
    set!("wrapObject", wrap_object);
    set!("unwrapObject", unwrap_object);
    set!("releaseObjectGroup", release_object_group);
    set!("addInspectedObject", add_inspected_object);
    set!("captureStackTrace", capture_stack_trace);
    Some(binding)
}

/// Returns [domain, connectionId] pairs: the domains the frontend enabled before.
fn attach<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let st = crate::state::state(scope);
    let Ok(router) = v8::Local::<v8::Object>::try_from(args.get(0)) else {
        return crate::throw_error(scope, "attach expects a router");
    };
    let router = v8::Global::new(scope, router);
    let connection = current_connection(&st);
    let Some(enabled) = with_domains(&st, |d| {
        d.router = Some(router);
        std::mem::take(&mut d.remembered)
    }) else {
        return crate::throw_error(scope, "The inspector is not available");
    };
    let mut pairs = Vec::new();
    if let Some(connection) = connection {
        let mut enabled: Vec<_> = enabled.into_iter().collect();
        enabled.sort();
        for domain in enabled {
            let pair = [
                v8::String::new(scope, &domain).unwrap().into(),
                v8::Number::new(scope, connection as f64).into(),
            ];
            pairs.push(v8::Array::new_with_elements(scope, &pair).into());
        }
    }
    rv.set(v8::Array::new_with_elements(scope, &pairs).into());
}

fn check_domain<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, _rv: Rv<'s>) {
    let name = args.get(0).to_rust_string_lossy(scope);
    if is_v8_method(&format!("{name}.enable")) {
        crate::throw_error(
            scope,
            &format!("The {name} domain is implemented by the runtime"),
        );
    }
}

fn connection_arg(scope: &mut v8::PinScope<'_, '_>, args: &Args<'_>) -> Option<u64> {
    let v = args.get(0);
    v.is_number()
        .then(|| v.number_value(scope))
        .flatten()
        .map(|n| n as u64)
}

fn pass_on<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, _rv: Rv<'s>) {
    let st = crate::state::state(scope);
    let Some(connection) = connection_arg(scope, &args).filter(|&c| session_for(&st, c).is_some())
    else {
        return;
    };
    let message = args.get(1).to_rust_string_lossy(scope);
    let Some(method) = method_of(&message) else {
        return;
    };
    let (domain, command) = method.split_once('.').unwrap_or((method, ""));
    let mark = with_domains(&st, |d| d.marks.get(domain).copied().unwrap_or(0)).unwrap_or(0);
    dispatch_past_router(scope, &st, connection, domain, command, &message, mark);
}

fn add_subtype<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let st = crate::state::state(scope);
    let Ok(prototype) = v8::Local::<v8::Object>::try_from(args.get(0)) else {
        return rv.set_uint32(0);
    };
    let name = args.get(1).to_rust_string_lossy(scope);
    let describe = v8::Local::<v8::Function>::try_from(args.get(2))
        .ok()
        .map(|f| v8::Global::new(scope, f));
    let prototype = v8::Global::new(scope, prototype);
    let Some(subtypes) = st.inspector.borrow().as_ref().map(|i| i.subtypes.clone()) else {
        return rv.set_uint32(0);
    };
    let mut subtypes = subtypes.borrow_mut();
    subtypes.last_id += 1;
    let id = subtypes.last_id;
    subtypes.list.push(Subtype {
        id,
        prototype,
        name,
        describe,
    });
    rv.set_double(id as f64);
}

fn remove_subtype<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, _rv: Rv<'s>) {
    let st = crate::state::state(scope);
    let id = args.get(0).number_value(scope).unwrap_or(0.0) as u64;
    let subtypes = st.inspector.borrow().as_ref().map(|i| i.subtypes.clone());
    if let Some(subtypes) = subtypes {
        subtypes.borrow_mut().list.retain(|s| s.id != id);
    }
}

fn connections<'s>(scope: &mut v8::PinScope<'s, '_>, _args: Args<'s>, mut rv: Rv<'s>) {
    let st = crate::state::state(scope);
    let ids: Vec<v8::Local<v8::Value>> = current_connection(&st)
        .map(|c| v8::Number::new(scope, c as f64).into())
        .into_iter()
        .collect();
    rv.set(v8::Array::new_with_elements(scope, &ids).into());
}

fn send<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, _rv: Rv<'s>) {
    let st = crate::state::state(scope);
    let Some(connection) = connection_arg(scope, &args) else {
        return;
    };
    let message = args.get(1).to_rust_string_lossy(scope);
    if session_for(&st, connection).is_some() {
        send_from_js(&st, message, Some(connection));
    }
}

/// The session the first argument names, or `None` with an exception thrown.
fn session_arg(
    scope: &mut v8::PinScope<'_, '_>,
    args: &Args<'_>,
) -> Option<Rc<V8InspectorSession>> {
    let st = crate::state::state(scope);
    let Some(connection) = connection_arg(scope, args) else {
        crate::throw_error(scope, "Invalid session");
        return None;
    };
    let session = session_for(&st, connection);
    if session.is_none() {
        crate::throw_error(scope, "The session is closed");
    }
    session
}

fn utf16(scope: &mut v8::PinScope<'_, '_>, value: v8::Local<'_, v8::Value>) -> Vec<u16> {
    let Some(text) = value.is_string().then(|| value.to_string(scope)).flatten() else {
        return Vec::new();
    };
    let mut units = vec![0u16; text.length()];
    text.write_v2(scope, 0, &mut units, v8::WriteFlags::empty());
    units
}

fn wrap_object<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let Some(session) = session_arg(scope, &args) else {
        return;
    };
    let group = utf16(scope, args.get(2));
    let preview = args.get(3).boolean_value(scope);
    let context = scope.get_current_context();
    let remote = session.wrap_object(
        scope,
        context,
        args.get(1),
        StringView::from(&group[..]),
        preview,
    );
    let json = remote.and_then(|r| cbor::to_json(&r.to_bytes()));
    let value = json
        .and_then(|j| v8::String::new(scope, &j.to_string()))
        .and_then(|j| v8::json::parse(scope, j));
    match value {
        Some(value) => rv.set(value),
        None if scope.is_execution_terminating() => {}
        None => crate::throw_error(scope, "The value cannot be wrapped"),
    }
}

fn unwrap_object<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let Some(session) = session_arg(scope, &args) else {
        return;
    };
    if !args.get(1).is_string() {
        return crate::throw_error(scope, "Invalid remote object id");
    }
    let id = args.get(1).to_rust_string_lossy(scope);
    match session.unwrap_object(scope, StringView::from(id.as_bytes())) {
        Ok((value, _, _)) => rv.set(value),
        Err(error) => {
            let message = error
                .as_ref()
                .map(|e| e.string().to_string())
                .unwrap_or_default();
            let message = if message.is_empty() {
                "Could not find object with given id"
            } else {
                &message
            };
            crate::throw_error(scope, message);
        }
    }
}

fn release_object_group<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, _rv: Rv<'s>) {
    let Some(session) = session_arg(scope, &args) else {
        return;
    };
    let group = utf16(scope, args.get(1));
    session.release_object_group(StringView::from(&group[..]));
}

struct FunctionInspectable(v8::Global<v8::Function>);

impl InspectableImpl for FunctionInspectable {
    fn get<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        _context: v8::Local<'s, v8::Context>,
    ) -> v8::Local<'s, v8::Value> {
        let value = {
            v8::tc_scope!(let tc, scope);
            let f = v8::Local::new(tc, &self.0);
            let recv = v8::undefined(tc).into();
            f.call(tc, recv, &[]).map(|v| v8::Global::new(tc, v))
        };
        match value {
            Some(v) => v8::Local::new(scope, v),
            None => v8::undefined(scope).into(),
        }
    }
}

fn add_inspected_object<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, _rv: Rv<'s>) {
    let Some(session) = session_arg(scope, &args) else {
        return;
    };
    let Ok(get) = v8::Local::<v8::Function>::try_from(args.get(1)) else {
        return crate::throw_type_error(scope, "addInspectedObject expects a function");
    };
    let get = v8::Global::new(scope, get);
    session.add_inspected_object(Inspectable::new(Box::new(FunctionInspectable(get))));
}

/// The caller's stack as a `Runtime.StackTrace`, built as V8's inspector builds them.
fn capture_stack_trace<'s>(scope: &mut v8::PinScope<'s, '_>, _args: Args<'s>, mut rv: Rv<'s>) {
    let Some(trace) = v8::StackTrace::current_stack_trace(scope, 200) else {
        return;
    };
    let mut frames = Vec::new();
    for i in 0..trace.get_frame_count() {
        let Some(frame) = trace.get_frame(scope, i) else {
            continue;
        };
        let function = frame
            .get_function_name(scope)
            .map(|f| f.to_rust_string_lossy(scope));
        let name = frame
            .get_script_name(scope)
            .map(|n| n.to_rust_string_lossy(scope));
        let source = frame
            .get_script_name_or_source_url(scope)
            .map(|n| n.to_rust_string_lossy(scope))
            .unwrap_or_default();
        let url = if source.starts_with("data:") {
            String::new()
        } else if name.as_deref() == Some(source.as_str()) {
            file_url(&source).unwrap_or(source)
        } else {
            source
        };
        frames.push(serde_json::json!({
            "functionName": function.unwrap_or_default(),
            "scriptId": frame.get_script_id().to_string(),
            "url": url,
            "lineNumber": frame.get_line_number().saturating_sub(1),
            "columnNumber": frame.get_column().saturating_sub(1),
        }));
    }
    if frames.is_empty() {
        return;
    }
    let json = serde_json::json!({ "callFrames": frames }).to_string();
    if let Some(value) = v8::String::new(scope, &json).and_then(|j| v8::json::parse(scope, j)) {
        rv.set(value);
    }
}

/// The CBOR V8's inspector serializes protocol objects to (crdtp), as JSON.
mod cbor {
    use serde_json::{Map, Number, Value};

    pub fn to_json(bytes: &[u8]) -> Option<Value> {
        let mut reader = Reader { bytes, at: 0 };
        let value = reader.item()?;
        (reader.at == bytes.len()).then_some(value)
    }

    struct Reader<'a> {
        bytes: &'a [u8],
        at: usize,
    }

    enum Item {
        Value(Value),
        Break,
    }

    impl Reader<'_> {
        fn take(&mut self, n: usize) -> Option<&[u8]> {
            let slice = self.bytes.get(self.at..self.at.checked_add(n)?)?;
            self.at += n;
            Some(slice)
        }

        fn byte(&mut self) -> Option<u8> {
            self.take(1).map(|b| b[0])
        }

        fn argument(&mut self, info: u8) -> Option<u64> {
            Some(match info {
                0..=23 => info as u64,
                24 => self.byte()? as u64,
                25 => u16::from_be_bytes(self.take(2)?.try_into().ok()?) as u64,
                26 => u32::from_be_bytes(self.take(4)?.try_into().ok()?) as u64,
                27 => u64::from_be_bytes(self.take(8)?.try_into().ok()?),
                _ => return None,
            })
        }

        fn item(&mut self) -> Option<Value> {
            match self.next()? {
                Item::Value(v) => Some(v),
                Item::Break => None,
            }
        }

        fn next(&mut self) -> Option<Item> {
            let initial = self.byte()?;
            let (major, info) = (initial >> 5, initial & 0x1f);
            let value = match (major, info) {
                (0, _) => Value::Number(self.argument(info)?.into()),
                (1, _) => Value::Number(Number::from(-1 - self.argument(info)? as i64)),
                // a byte string is a UTF-16LE string
                (2, _) => {
                    let n = self.argument(info)? as usize;
                    let units: Vec<u16> = self
                        .take(n)?
                        .chunks_exact(2)
                        .map(|c| u16::from_le_bytes([c[0], c[1]]))
                        .collect();
                    Value::String(String::from_utf16_lossy(&units))
                }
                (3, _) => {
                    let n = self.argument(info)? as usize;
                    Value::String(String::from_utf8_lossy(self.take(n)?).into_owned())
                }
                (4, 31) => {
                    let mut items = Vec::new();
                    loop {
                        match self.next()? {
                            Item::Value(v) => items.push(v),
                            Item::Break => break Value::Array(items),
                        }
                    }
                }
                (4, _) => {
                    let n = self.argument(info)?;
                    Value::Array((0..n).map(|_| self.item()).collect::<Option<_>>()?)
                }
                (5, _) => {
                    let n = (info != 31).then(|| self.argument(info)).flatten();
                    let mut map = Map::new();
                    let mut read = 0;
                    loop {
                        if n.is_some_and(|n| read == n) {
                            break;
                        }
                        let key = match self.next()? {
                            Item::Value(Value::String(k)) => k,
                            Item::Break if n.is_none() => break,
                            _ => return None,
                        };
                        map.insert(key, self.item()?);
                        read += 1;
                    }
                    Value::Object(map)
                }
                // the envelope around a map or array
                (6, _) if self.argument(info)? == 24 => {
                    let header = self.byte()?;
                    let n = self.argument(header & 0x1f)? as usize;
                    let end = self.at + n;
                    let value = self.item()?;
                    (self.at == end).then_some(value)?
                }
                (7, 20) => Value::Bool(false),
                (7, 21) => Value::Bool(true),
                (7, 22) | (7, 23) => Value::Null,
                (7, 27) => {
                    let n = f64::from_be_bytes(self.take(8)?.try_into().ok()?);
                    Number::from_f64(n).map_or(Value::Null, Value::Number)
                }
                (7, 31) => return Some(Item::Break),
                _ => return None,
            };
            Some(Item::Value(value))
        }
    }
}

fn http(stream: &mut TcpStream, status: &str, body: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json; charset=UTF-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// `Host` names a loopback address (DNS rebinding sends the attacker's name).
fn loopback_host(request: &str) -> bool {
    let Some(host) = request
        .lines()
        .find_map(|l| l.strip_prefix("host:"))
        .map(str::trim)
    else {
        return true;
    };
    let name = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => host.rsplit_once(':').map_or(host, |(h, _)| h),
    };
    matches!(name, "localhost" | "127.0.0.1" | "::1")
}

/// Dispatches queued V8-domain messages (with the `Debugger.pause`) inside running JS;
/// the other domains' wait for the event loop.
unsafe extern "C" fn pause_now(_: v8::UnsafeRawIsolatePtr, data: *mut std::ffi::c_void) {
    let st = &*(data as *const State);
    let Some(inbox) = st.inspector.borrow().as_ref().map(|i| i.inbox.clone()) else {
        return;
    };
    let in_v8 = |(_, m): &(u64, String)| method_of(m).is_none_or(is_v8_method);
    let messages: Vec<(u64, String)> = {
        let mut queue = inbox.queue.lock().unwrap();
        let (v8, js): (VecDeque<_>, VecDeque<_>) = queue.drain(..).partition(in_v8);
        *queue = js;
        v8.into()
    };
    for (connection, m) in messages {
        dispatch(st, connection, &m);
    }
}

/// Wakes the JS thread for `Debugger.pause`.
struct Interrupt {
    isolate: v8::IsolateHandle,
    /// `State`, alive as long as the isolate (`request_interrupt` fails after disposal)
    state: usize,
}

#[allow(clippy::too_many_arguments)]
fn serve(
    mut stream: TcpStream,
    port: u16,
    id: &str,
    title: &str,
    main_loop: &MainLoop,
    inbox: &Arc<Inbox>,
    outbox: &Arc<Mutex<Option<Sender<String>>>>,
    interrupt: &Interrupt,
) {
    let state = interrupt.state;
    let interrupt = &interrupt.isolate;
    let mut head = [0u8; 2048];
    // the whole request head (clients may send it in pieces)
    let mut n = 0;
    for _ in 0..200 {
        n = stream.peek(&mut head).unwrap_or(0);
        if n == 0 || n == head.len() || head[..n].windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let request = String::from_utf8_lossy(&head[..n]).to_ascii_lowercase();
    let path = request.split_whitespace().nth(1).unwrap_or("/").to_owned();
    if !loopback_host(&request) {
        let _ = stream.read(&mut vec![0; n]);
        return http(&mut stream, "403 Forbidden", "{}");
    }
    if !request.contains("upgrade: websocket") {
        let mut buf = vec![0; n];
        let _ = stream.read(&mut buf);
        let target = format!("127.0.0.1:{port}/{id}");
        match path.trim_end_matches('/') {
            "/json" | "/json/list" => {
                let body = serde_json::json!([{
                    "description": format!("NativeScript {TITLE} runtime"),
                    "devtoolsFrontendUrl": format!("devtools://devtools/bundled/js_app.html?experiments=true&v8only=true&ws={target}"),
                    "id": id,
                    "title": title,
                    "type": "node",
                    "url": "file://",
                    "webSocketDebuggerUrl": format!("ws://{target}"),
                }]);
                http(&mut stream, "200 OK", &body.to_string());
            }
            "/json/version" => http(
                &mut stream,
                "200 OK",
                &format!(r#"{{"Browser":"NativeScript-{TITLE}/0.1","Protocol-Version":"1.3"}}"#),
            ),
            _ => http(&mut stream, "404 Not Found", "{}"),
        }
        return;
    }
    // the request was lowercased; the id is lowercase hex
    if path != format!("/{id}") {
        let _ = stream.read(&mut vec![0; n]);
        return http(&mut stream, "404 Not Found", "{}");
    }
    if inbox.connected.swap(true, Ordering::SeqCst) {
        return; // one frontend at a time
    }
    let Ok(mut ws) = tungstenite::accept(stream.try_clone().unwrap()) else {
        inbox.connected.store(false, Ordering::SeqCst);
        return;
    };
    let connection = CONNECTIONS.fetch_add(1, Ordering::SeqCst) + 1;
    let (tx, rx) = channel::<String>();
    *outbox.lock().unwrap() = Some(tx);
    // create the session on the JS thread
    post_state(main_loop, Box::new(move |st| connect(st, connection)));
    let _ = stream.set_read_timeout(Some(Duration::from_millis(10)));
    loop {
        loop {
            match rx.try_recv() {
                Ok(m) => {
                    if ws.send(tungstenite::Message::text(m)).is_err() {
                        break;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break,
            }
        }
        match ws.read() {
            Ok(tungstenite::Message::Text(t)) => {
                if method_of(&t) == Some("Debugger.pause") {
                    // JS may be busy and never return to the loop that drains the inbox
                    interrupt.request_interrupt(pause_now, state as *mut std::ffi::c_void);
                }
                inbox
                    .queue
                    .lock()
                    .unwrap()
                    .push_back((connection, t.to_string()));
                inbox.ready.notify_all();
                post(main_loop, false, Box::new(|_, st| pump(st)));
            }
            Ok(tungstenite::Message::Close(_)) => break,
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => break,
        }
    }
    *outbox.lock().unwrap() = None;
    inbox.connected.store(false, Ordering::SeqCst);
    inbox.ready.notify_all();
    post_state(main_loop, Box::new(move |st| disconnect(st, connection)));
}
