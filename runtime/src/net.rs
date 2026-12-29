//! fetch and WebSocket natives over the shared transports.

use crate::event_loop::{begin_pending, post};
use crate::state::{state, State};
use crate::throw_error;
use nativescript_core::main_loop::MainLoop;
use nativescript_core::net::{http, WebSocket, WsCommand, WsEvent};

type Args<'s> = v8::FunctionCallbackArguments<'s>;
type Rv<'s> = v8::ReturnValue<'s, v8::Value>;

fn str<'s>(scope: &mut v8::PinScope<'s, '_>, s: &str) -> v8::Local<'s, v8::String> {
    v8::String::new(scope, s).unwrap()
}

fn bytes_of(v: v8::Local<v8::Value>) -> Option<Vec<u8>> {
    if let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(v) {
        return Some(
            unsafe { std::slice::from_raw_parts(view.data() as *const u8, view.byte_length()) }
                .to_vec(),
        );
    }
    if let Ok(buf) = v8::Local::<v8::ArrayBuffer>::try_from(v) {
        return Some(match buf.data() {
            Some(p) => {
                unsafe { std::slice::from_raw_parts(p.as_ptr() as *const u8, buf.byte_length()) }
                    .to_vec()
            }
            None => Vec::new(),
        });
    }
    None
}

fn array_buffer<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    bytes: Vec<u8>,
) -> v8::Local<'s, v8::ArrayBuffer> {
    let store = v8::ArrayBuffer::new_backing_store_from_vec(bytes).make_shared();
    v8::ArrayBuffer::with_backing_store(scope, &store)
}

/// httpRequest(method, url, [[name, value]], body | null, redirect) -> Promise<{status, statusText, url, headers, body}>
fn http_request<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let st = state(scope);
    let method = args.get(0).to_rust_string_lossy(scope);
    let url = args.get(1).to_rust_string_lossy(scope);
    let mut headers = Vec::new();
    if let Ok(list) = v8::Local::<v8::Array>::try_from(args.get(2)) {
        for i in 0..list.length() {
            let Some(pair) = list
                .get_index(scope, i)
                .and_then(|p| v8::Local::<v8::Array>::try_from(p).ok())
            else {
                continue;
            };
            let k = pair
                .get_index(scope, 0)
                .unwrap()
                .to_rust_string_lossy(scope);
            let v = pair
                .get_index(scope, 1)
                .unwrap()
                .to_rust_string_lossy(scope);
            headers.push((k, v));
        }
    }
    let body = bytes_of(args.get(3));
    let follow = args.get(4).to_rust_string_lossy(scope) != "manual";

    let Some(resolver) = v8::PromiseResolver::new(scope) else {
        return;
    };
    rv.set(resolver.get_promise(scope).into());
    let id = st.next_request.get() + 1;
    st.next_request.set(id);
    st.requests
        .borrow_mut()
        .insert(id, v8::Global::new(scope, resolver));
    begin_pending(&st);
    let main_loop = st.main_loop.clone();
    std::thread::spawn(move || {
        let result = http(&method, &url, &headers, body.as_deref(), follow);
        post(
            &main_loop,
            true,
            Box::new(move |scope, st| {
                let Some(resolver) = st.requests.borrow_mut().remove(&id) else {
                    return;
                };
                let resolver = v8::Local::new(scope, resolver);
                match result {
                    Ok(r) => {
                        let object = v8::Object::new(scope);
                        let pairs: Vec<v8::Local<v8::Value>> = r
                            .headers
                            .iter()
                            .map(|(k, v)| {
                                let items = [str(scope, k).into(), str(scope, v).into()];
                                v8::Array::new_with_elements(scope, &items).into()
                            })
                            .collect();
                        let fields: [(&str, v8::Local<v8::Value>); 5] = [
                            ("status", v8::Integer::new(scope, r.status as i32).into()),
                            ("statusText", str(scope, &r.status_text).into()),
                            ("url", str(scope, &r.url).into()),
                            (
                                "headers",
                                v8::Array::new_with_elements(scope, &pairs).into(),
                            ),
                            ("body", array_buffer(scope, r.body).into()),
                        ];
                        for (k, v) in fields {
                            let k = str(scope, k);
                            object.set(scope, k.into(), v);
                        }
                        resolver.resolve(scope, object.into());
                    }
                    Err(e) => {
                        let message = str(scope, &format!("fetch failed: {e}"));
                        let error = v8::Exception::type_error(scope, message);
                        resolver.reject(scope, error);
                    }
                }
            }),
        );
    });
}

fn dispatch_ws(main_loop: &MainLoop, id: u32, event: WsEvent) {
    let closing = matches!(event, WsEvent::Close(..));
    post(
        main_loop,
        closing,
        Box::new(move |scope, st| {
            let Some(dispatch) = st.ws_dispatch.borrow().clone() else {
                return;
            };
            let dispatch = v8::Local::new(scope, dispatch);
            let id_v = v8::Integer::new_from_unsigned(scope, id).into();
            let args: Vec<v8::Local<v8::Value>> = match event {
                WsEvent::Open(protocol) => vec![
                    id_v,
                    str(scope, "open").into(),
                    str(scope, &protocol).into(),
                ],
                WsEvent::Text(t) => vec![id_v, str(scope, "message").into(), str(scope, &t).into()],
                WsEvent::Binary(b) => vec![
                    id_v,
                    str(scope, "message").into(),
                    array_buffer(scope, b).into(),
                ],
                WsEvent::Error(e) => vec![id_v, str(scope, "error").into(), str(scope, &e).into()],
                WsEvent::Close(code, reason, clean) => {
                    st.websockets.borrow_mut().remove(&id);
                    vec![
                        id_v,
                        str(scope, "close").into(),
                        v8::Integer::new(scope, code as i32).into(),
                        str(scope, &reason).into(),
                        v8::Boolean::new(scope, clean).into(),
                    ]
                }
            };
            let recv = v8::undefined(scope).into();
            dispatch.call(scope, recv, &args);
        }),
    );
}

/// wsConnect(url, protocols) -> id
fn ws_connect<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let st = state(scope);
    let url = args.get(0).to_rust_string_lossy(scope);
    let mut protocols = Vec::new();
    if let Ok(list) = v8::Local::<v8::Array>::try_from(args.get(1)) {
        for i in 0..list.length() {
            protocols.push(
                list.get_index(scope, i)
                    .unwrap()
                    .to_rust_string_lossy(scope),
            );
        }
    }
    let id = st.next_request.get() + 1;
    st.next_request.set(id);
    let main_loop = st.main_loop.clone();
    match WebSocket::connect(url, protocols, move |event| dispatch_ws(&main_loop, id, event)) {
        Ok(socket) => st.websockets.borrow_mut().insert(id, socket),
        Err(e) => return throw_error(scope, &format!("WebSocket: {e}")),
    };
    begin_pending(&st);
    rv.set(v8::Integer::new_from_unsigned(scope, id).into());
}

fn ws_command(st: &State, id: u32, command: WsCommand) -> bool {
    st.websockets.borrow().get(&id).map(|socket| socket.send(command)).is_some()
}

/// wsSend(id, string | buffer)
fn ws_send<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, _rv: Rv<'s>) {
    let st = state(scope);
    let id = args.get(0).uint32_value(scope).unwrap_or(0);
    let data = args.get(1);
    let command = match bytes_of(data) {
        Some(b) => WsCommand::Binary(b),
        None => WsCommand::Text(data.to_rust_string_lossy(scope)),
    };
    if !ws_command(&st, id, command) {
        throw_error(scope, "WebSocket is not open");
    }
}

/// wsClose(id, code, reason)
fn ws_close<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, _rv: Rv<'s>) {
    let st = state(scope);
    let id = args.get(0).uint32_value(scope).unwrap_or(0);
    let code = args.get(1).uint32_value(scope).unwrap_or(1000) as u16;
    let reason = args.get(2).to_rust_string_lossy(scope);
    ws_command(&st, id, WsCommand::Close(code, reason));
}

/// wsSetDispatch(fn(id, type, ...data))
fn ws_set_dispatch<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, _rv: Rv<'s>) {
    let st = state(scope);
    if let Ok(f) = v8::Local::<v8::Function>::try_from(args.get(0)) {
        *st.ws_dispatch.borrow_mut() = Some(v8::Global::new(scope, f));
    }
}

pub fn install<'s>(scope: &mut v8::PinScope<'s, '_>, natives: v8::Local<'s, v8::Object>) {
    macro_rules! set {
        ($name:literal, $f:expr) => {{
            let f = v8::Function::new(scope, $f).unwrap();
            let k = str(scope, $name);
            natives.set(scope, k.into(), f.into());
        }};
    }
    set!("httpRequest", http_request);
    set!("wsConnect", ws_connect);
    set!("wsSend", ws_send);
    set!("wsClose", ws_close);
    set!("wsSetDispatch", ws_set_dispatch);
}
