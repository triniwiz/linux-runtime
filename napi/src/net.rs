//! fetch and WebSocket natives over the shared transports.

use crate::event_loop::{hold, post};
use crate::js::*;
use crate::state::{state, State};
use crate::sys::*;
use nativescript_core::main_loop::MainLoop;
use nativescript_core::net::{http, HttpResponse, WebSocket, WsCommand, WsEvent};
use std::ptr::null_mut;

fn response(js: Js, r: &HttpResponse) -> napi_value {
    let headers: Vec<napi_value> = r.headers.iter().map(|(k, v)| js.array(&[js.string(k), js.string(v)])).collect();
    let object = js.object();
    js.set(object, "status", js.int(r.status.into()));
    js.set(object, "statusText", js.string(&r.status_text));
    js.set(object, "url", js.string(&r.url));
    js.set(object, "headers", js.array(&headers));
    js.set(object, "body", js.copy_buffer(&r.body));
    object
}

/// httpRequest(method, url, [[name, value]], body | null, redirect) -> Promise<{status, statusText, url, headers, body}>
unsafe extern "C" fn http_request(env: napi_env, info: napi_callback_info) -> napi_value {
    let st = state(env);
    let js = st.js();
    let (a, ..) = cb_args::<5>(env, info);
    let (method, url) = (js.to_string(a[0]), js.to_string(a[1]));
    let headers: Vec<(String, String)> = js
        .items(a[2])
        .into_iter()
        .filter_map(|pair| match js.items(pair)[..] {
            [name, value] => Some((js.to_string(name), js.to_string(value))),
            _ => None,
        })
        .collect();
    let body = js.bytes_of(a[3]);
    let follow = js.to_string(a[4]) != "manual";

    let (mut deferred, mut promise) = (null_mut(), null_mut());
    if napi_create_promise(env, &mut deferred, &mut promise) != 0 {
        return null_mut();
    }
    let deferred = deferred as usize;
    hold(st);
    let main_loop = st.main_loop.clone();
    std::thread::spawn(move || {
        let result = http(&method, &url, &headers, body.as_deref(), follow);
        let settle = move |st: &State| {
            let js = st.js();
            let deferred = deferred as napi_deferred;
            match result {
                Ok(r) => napi_resolve_deferred(js.0, deferred, response(js, &r)),
                Err(e) => {
                    let mut error = null_mut();
                    napi_create_type_error(js.0, null_mut(), js.string(&format!("fetch failed: {e}")), &mut error);
                    napi_reject_deferred(js.0, deferred, error)
                }
            };
        };
        post(&main_loop, true, Box::new(settle));
    });
    promise
}

fn dispatch(main_loop: &MainLoop, id: u32, event: WsEvent) {
    let closing = matches!(event, WsEvent::Close(..));
    let emit = move |st: &State| {
        let js = st.js();
        let (kind, data) = match event {
            WsEvent::Open(protocol) => ("open", vec![js.string(&protocol)]),
            WsEvent::Text(text) => ("message", vec![js.string(&text)]),
            WsEvent::Binary(bytes) => ("message", vec![js.copy_buffer(&bytes)]),
            WsEvent::Error(e) => ("error", vec![js.string(&e)]),
            WsEvent::Close(code, reason, clean) => {
                st.host.websockets.borrow_mut().remove(&id);
                ("close", vec![js.uint(code.into()), js.string(&reason), js.boolean(clean)])
            }
        };
        let args = [vec![js.uint(id), js.string(kind)], data].concat();
        let _ = js.call(js.deref(st.host.ws_dispatch.get()), js.undefined(), &args);
    };
    post(main_loop, closing, Box::new(emit));
}

/// wsConnect(url, protocols) -> id
unsafe extern "C" fn ws_connect(env: napi_env, info: napi_callback_info) -> napi_value {
    let st = state(env);
    let js = st.js();
    let (a, ..) = cb_args::<2>(env, info);
    let url = js.to_string(a[0]);
    let protocols = js.items(a[1]).into_iter().map(|p| js.to_string(p)).collect();
    let id = st.host.next_id();
    let main_loop = st.main_loop.clone();
    match WebSocket::connect(url, protocols, move |event| dispatch(&main_loop, id, event)) {
        Ok(socket) => st.host.websockets.borrow_mut().insert(id, socket),
        Err(e) => {
            js.throw(&format!("WebSocket: {e}"));
            return null_mut();
        }
    };
    hold(st);
    js.uint(id)
}

fn command(st: &State, id: napi_value, command: WsCommand) -> bool {
    let id = st.js().f64_of(id).unwrap_or(0.0) as u32;
    st.host.websockets.borrow().get(&id).map(|socket| socket.send(command)).is_some()
}

/// wsSend(id, string | buffer)
unsafe extern "C" fn ws_send(env: napi_env, info: napi_callback_info) -> napi_value {
    let st = state(env);
    let js = st.js();
    let (a, ..) = cb_args::<2>(env, info);
    let data = js.bytes_of(a[1]).map_or_else(|| WsCommand::Text(js.to_string(a[1])), WsCommand::Binary);
    if !command(st, a[0], data) {
        js.throw("WebSocket is not open");
    }
    null_mut()
}

/// wsClose(id, code, reason)
unsafe extern "C" fn ws_close(env: napi_env, info: napi_callback_info) -> napi_value {
    let st = state(env);
    let js = st.js();
    let (a, ..) = cb_args::<3>(env, info);
    let code = js.i32_of(a[1]).unwrap_or(1000) as u16;
    command(st, a[0], WsCommand::Close(code, js.to_string(a[2])));
    null_mut()
}

/// wsSetDispatch(fn(id, type, ...data))
unsafe extern "C" fn ws_set_dispatch(env: napi_env, info: napi_callback_info) -> napi_value {
    let st = state(env);
    let (a, ..) = cb_args::<1>(env, info);
    st.js().delete_ref(st.host.ws_dispatch.replace(st.js().reference(a[0], 1)));
    null_mut()
}

pub fn install(js: Js, natives: napi_value) {
    js.set_functions(
        natives,
        &[
            ("httpRequest", http_request),
            ("wsConnect", ws_connect),
            ("wsSend", ws_send),
            ("wsClose", ws_close),
            ("wsSetDispatch", ws_set_dispatch),
        ],
    );
}
