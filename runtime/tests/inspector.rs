use nativescript_runtime::{MetaFile, Runtime};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn get(port: u16, path: &str, host: &str) -> String {
    let mut http = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(http, "GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
    let mut response = String::new();
    http.read_to_string(&mut response).unwrap();
    response
}

fn ws_url(port: u16) -> String {
    let body = get(port, "/json/list", "localhost");
    let json: serde_json::Value =
        serde_json::from_str(body.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    json[0]["webSocketDebuggerUrl"].as_str().unwrap().to_owned()
}

#[test]
fn devtools_protocol() {
    let meta = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../metadata-generator/tests/TestOutput/metadata-{}.bin",
        std::env::consts::ARCH
    ));
    if !meta.exists() {
        return;
    }
    let mut rt = Runtime::new(MetaFile::open(meta).unwrap()).unwrap();
    let port = free_port();
    rt.start_inspector(port, false, "test").unwrap();
    rt.run_script(
        "globalThis.answer = 41 + 1; setTimeout(() => {}, 1500);",
        "inspected.js",
    )
    .unwrap();

    let client = std::thread::spawn(move || {
        // DNS rebinding: a page's own host name
        assert!(get(port, "/json/list", "evil.example:80").starts_with("HTTP/1.1 403"));
        // only the advertised (random) target id upgrades
        assert!(tungstenite::connect(format!("ws://127.0.0.1:{port}/session")).is_err());
        let url = ws_url(port);
        let (mut ws, _) = tungstenite::connect(url).unwrap();
        let mut call = |id: u64, method: &str, params: serde_json::Value| -> serde_json::Value {
            let msg = serde_json::json!({ "id": id, "method": method, "params": params });
            ws.send(tungstenite::Message::text(msg.to_string()))
                .unwrap();
            loop {
                let reply: serde_json::Value =
                    serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
                if reply["id"] == id {
                    return reply;
                }
            }
        };
        call(1, "Runtime.enable", serde_json::json!({}));
        call(3, "Debugger.enable", serde_json::json!({}));
        let r = call(
            2,
            "Runtime.evaluate",
            serde_json::json!({ "expression": "answer + strlen('abc')" }),
        );
        r["result"]["result"]["value"].clone()
    });

    rt.run_event_loop().unwrap();
    assert_eq!(client.join().unwrap(), serde_json::json!(45));
}

#[test]
fn breakpoints_pause_and_resume() {
    let meta = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../metadata-generator/tests/TestOutput/metadata-{}.bin",
        std::env::consts::ARCH
    ));
    if !meta.exists() {
        return;
    }
    let mut rt = Runtime::new(MetaFile::open(meta).unwrap()).unwrap();
    let port = free_port();
    rt.start_inspector(port, false, "pause").unwrap();
    rt.run_script(
        "globalThis.after = 0; setTimeout(() => { const local = 7; debugger; globalThis.after = local * 6; }, 300);",
        "paused.js",
    )
    .unwrap();

    let client = std::thread::spawn(move || {
        let (mut ws, _) = tungstenite::connect(ws_url(port)).unwrap();
        let send = |ws: &mut tungstenite::WebSocket<_>,
                    id: u64,
                    method: &str,
                    params: serde_json::Value| {
            let msg = serde_json::json!({ "id": id, "method": method, "params": params });
            ws.send(tungstenite::Message::text(msg.to_string()))
                .unwrap();
        };
        send(&mut ws, 1, "Runtime.enable", serde_json::json!({}));
        send(&mut ws, 2, "Debugger.enable", serde_json::json!({}));
        let mut frame = None;
        let mut local = None;
        loop {
            let msg: serde_json::Value =
                serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
            if msg["method"] == "Debugger.paused" {
                frame = Some(
                    msg["params"]["callFrames"][0]["callFrameId"]
                        .as_str()
                        .unwrap()
                        .to_owned(),
                );
                send(
                    &mut ws,
                    3,
                    "Debugger.evaluateOnCallFrame",
                    serde_json::json!({ "callFrameId": frame, "expression": "local" }),
                );
            }
            if msg["id"] == 3 {
                local = Some(msg["result"]["result"]["value"].clone());
                send(&mut ws, 4, "Debugger.resume", serde_json::json!({}));
            }
            if msg["id"] == 4 {
                break;
            }
        }
        (frame.is_some(), local)
    });

    rt.run_event_loop().unwrap();
    assert_eq!(client.join().unwrap(), (true, Some(serde_json::json!(7))));
    assert_eq!(rt.eval_to_string("after").unwrap(), "42");
}

fn runtime() -> Option<Runtime> {
    let meta = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../metadata-generator/tests/TestOutput/metadata-{}.bin",
        std::env::consts::ARCH
    ));
    meta.exists()
        .then(|| Runtime::new(MetaFile::open(meta).unwrap()).unwrap())
}

type Ws = tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>;

fn send(ws: &mut Ws, id: u64, method: &str) {
    let msg = serde_json::json!({ "id": id, "method": method, "params": {} });
    ws.send(tungstenite::Message::text(msg.to_string()))
        .unwrap();
}

/// Reads until `Debugger.paused`, then evaluates `expression` there and resumes.
fn on_pause(ws: &mut Ws, expression: &str) -> serde_json::Value {
    let mut value = None;
    loop {
        let msg: serde_json::Value =
            serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
        if msg["method"] == "Debugger.paused" {
            let frame = msg["params"]["callFrames"][0]["callFrameId"].clone();
            let eval = serde_json::json!({ "id": 90, "method": "Debugger.evaluateOnCallFrame",
                "params": { "callFrameId": frame, "expression": expression } });
            ws.send(tungstenite::Message::text(eval.to_string()))
                .unwrap();
        }
        if msg["id"] == 90 {
            value = Some(msg["result"]["result"]["value"].clone());
            send(ws, 91, "Debugger.resume");
        }
        if msg["id"] == 91 {
            return value.unwrap();
        }
    }
}

fn connect_when_up(port: u16) -> Ws {
    for _ in 0..100 {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    tungstenite::connect(ws_url(port)).unwrap().0
}

#[test]
fn inspect_brk_stops_before_app_code() {
    let Some(mut rt) = runtime() else { return };
    let port = free_port();
    let client = std::thread::spawn(move || {
        let mut ws = connect_when_up(port);
        send(&mut ws, 1, "Runtime.enable");
        send(&mut ws, 2, "Debugger.enable");
        send(&mut ws, 3, "Runtime.runIfWaitingForDebugger");
        on_pause(&mut ws, "typeof globalThis.ran")
    });
    let started = std::time::Instant::now();
    rt.start_inspector(port, true, "brk").unwrap();
    rt.run_script("globalThis.ran = true;", "app.js").unwrap();
    assert_eq!(client.join().unwrap(), serde_json::json!("undefined"));
    assert!(
        started.elapsed() < std::time::Duration::from_secs(2),
        "didn't wait for the fallback"
    );
    assert_eq!(rt.eval_to_string("ran").unwrap(), "true");
}

#[test]
fn inspect_brk_releases_frontends_without_run_if_waiting() {
    let Some(mut rt) = runtime() else { return };
    let port = free_port();
    let client = std::thread::spawn(move || {
        let mut ws = connect_when_up(port);
        send(&mut ws, 1, "Debugger.enable");
        on_pause(&mut ws, "typeof globalThis.ran")
    });
    rt.start_inspector(port, true, "brk").unwrap();
    rt.run_script("globalThis.ran = true;", "app.js").unwrap();
    assert_eq!(client.join().unwrap(), serde_json::json!("undefined"));
}

#[test]
fn debugger_pause_interrupts_busy_js() {
    let Some(mut rt) = runtime() else { return };
    let port = free_port();
    rt.start_inspector(port, false, "busy").unwrap();
    rt.run_script(
        "setTimeout(() => { globalThis.spins = 0; const end = Date.now() + 4000; \
         while (Date.now() < end) globalThis.spins++; }, 300);",
        "busy.js",
    )
    .unwrap();
    let client = std::thread::spawn(move || {
        let mut ws = tungstenite::connect(ws_url(port)).unwrap().0;
        send(&mut ws, 1, "Debugger.enable");
        std::thread::sleep(std::time::Duration::from_millis(1200));
        send(&mut ws, 2, "Debugger.pause");
        on_pause(&mut ws, "spins > 0")
    });
    let started = std::time::Instant::now();
    rt.run_event_loop().unwrap();
    assert_eq!(client.join().unwrap(), serde_json::json!(true));
    assert!(started.elapsed() >= std::time::Duration::from_secs(4));
}

/// A frontend that keeps every message, answering `call`s by id.
struct Frontend {
    ws: Ws,
    next: u64,
    seen: Vec<serde_json::Value>,
}

impl Frontend {
    fn call(&mut self, method: &str, params: serde_json::Value) -> serde_json::Value {
        self.next += 1;
        let id = self.next;
        let msg = serde_json::json!({ "id": id, "method": method, "params": params });
        self.ws
            .send(tungstenite::Message::text(msg.to_string()))
            .unwrap();
        loop {
            let reply: serde_json::Value =
                serde_json::from_str(self.ws.read().unwrap().to_text().unwrap()).unwrap();
            if reply["id"] == id {
                return reply;
            }
            self.seen.push(reply);
        }
    }

    fn evaluate(&mut self, expression: &str) -> serde_json::Value {
        let r = self.call(
            "Runtime.evaluate",
            serde_json::json!({ "expression": expression, "returnByValue": true }),
        );
        r["result"]["result"]["value"].clone()
    }

    fn events(&self, method: &str) -> Vec<serde_json::Value> {
        self.seen
            .iter()
            .filter(|m| m["method"] == method)
            .map(|m| m["params"].clone())
            .collect()
    }
}

#[test]
fn ns_inspector_domains() {
    let Some(mut rt) = runtime() else { return };
    let port = free_port();
    rt.start_inspector(port, false, "ns:inspector").unwrap();
    rt.run_script(
        r#"
        // intrinsics app code patches before ns:inspector loads don't reach it
        const set = Map.prototype.set, splice = Array.prototype.splice;
        Map.prototype.set = Array.prototype.splice = () => { throw new Error('patched'); };
        const ins = require('ns:inspector');
        ins.handle('Thing.get', ({ name }, session, next) => (name === 'pass' ? next() : { value: name.toUpperCase() }));
        Map.prototype.set = set;
        Array.prototype.splice = splice;

        globalThis.ins = ins;
        globalThis.log = [];
        ins.provide('Thing');
        ins.on('enable', 'Thing', (session, params) => {
          log.push(`enable ${JSON.stringify(params)}`);
          session.emit('Thing.hello', { n: 1 });
        });
        ins.on('disable', 'Thing', () => log.push('disable'));
        ins.on('close', (session) => { log.push(`close ${session.closed}`); globalThis.closed = true; });
        ins.handle('Thing.later', async () => ({ late: true }));
        ins.handle('Thing.fail', () => { throw new ins.ProtocolError(-32602, 'bad'); });
        ins.handle('Thing.wrap', (params, session) => ({ remote: session.wrapObject({ a: 1 }, { objectGroup: 'g' }) }));
        ins.handle('Thing.unwrap', ({ objectId }, session) => ({ a: session.unwrapObject(objectId).a }));
        ins.handle('Thing.stack', function named() { return { top: ins.captureStackTrace().callFrames[0].functionName }; });
        ins.handle('Thing.get', (params, session, next) => next(), { order: 'pre' });
        class View {}
        ins.subtype(View.prototype, 'node', { describe: () => { debugger; return 'View#main'; } });
        globalThis.view = new View();
        globalThis.View = View;
        __registerDomainDispatcher('Legacy', class { enable() { return {}; } ping() { return { pong: true }; } });
        ins.handle('Legacy.ping', (params, session, next) => next());
        const stop = setTimeout(() => clearInterval(keep), 10000);
        const keep = setInterval(() => {
          if (globalThis.closed) {
            clearInterval(keep);
            clearTimeout(stop);
          }
        }, 20);
        "#,
        "ns-inspector.js",
    )
    .unwrap();

    let client = std::thread::spawn(move || {
        let mut f = Frontend {
            ws: tungstenite::connect(ws_url(port)).unwrap().0,
            next: 0,
            seen: Vec::new(),
        };
        let mut results = Vec::new();
        let mut check = |what: &str, actual: serde_json::Value, expected: serde_json::Value| {
            results.push((what.to_owned(), actual, expected));
        };
        f.call("Runtime.enable", serde_json::json!({}));
        f.call("Debugger.enable", serde_json::json!({}));

        let r = f.call("Thing.enable", serde_json::json!({ "flag": true }));
        check(
            "enable is answered",
            r["result"].clone(),
            serde_json::json!({}),
        );
        check(
            "enable listener's event",
            serde_json::json!(f.events("Thing.hello")),
            serde_json::json!([{ "n": 1 }]),
        );
        check(
            "handler",
            f.call("Thing.get", serde_json::json!({ "name": "x" }))["result"].clone(),
            serde_json::json!({ "value": "X" }),
        );
        let r = f.call("Thing.get", serde_json::json!({ "name": "pass" }));
        check(
            "next() past the last handler reaches V8",
            r["error"]["code"].clone(),
            serde_json::json!(-32601),
        );
        check(
            "async handler",
            f.call("Thing.later", serde_json::json!({}))["result"].clone(),
            serde_json::json!({ "late": true }),
        );
        let r = f.call("Thing.fail", serde_json::json!({}));
        check(
            "ProtocolError",
            r["error"].clone(),
            serde_json::json!({ "code": -32602, "message": "bad" }),
        );
        let remote = f.call("Thing.wrap", serde_json::json!({}))["result"]["remote"].clone();
        check(
            "wrapObject",
            remote["type"].clone(),
            serde_json::json!("object"),
        );
        let r = f.call(
            "Thing.unwrap",
            serde_json::json!({ "objectId": remote["objectId"] }),
        );
        check(
            "unwrapObject",
            r["result"].clone(),
            serde_json::json!({ "a": 1 }),
        );
        check(
            "captureStackTrace starts at the caller",
            f.call("Thing.stack", serde_json::json!({}))["result"]["top"].clone(),
            serde_json::json!("named"),
        );

        let r = f.call(
            "Runtime.evaluate",
            serde_json::json!({ "expression": "view" }),
        );
        check(
            "subtype",
            serde_json::json!([
                r["result"]["result"]["subtype"],
                r["result"]["result"]["description"]
            ]),
            serde_json::json!(["node", "View#main"]),
        );
        check(
            "describe never paused",
            serde_json::json!(f.events("Debugger.paused").len()),
            serde_json::json!(0),
        );
        let r = f.call(
            "Runtime.evaluate",
            serde_json::json!({ "expression": "View.prototype" }),
        );
        check(
            "a class's prototype is no instance",
            r["result"]["result"]["subtype"].clone(),
            serde_json::Value::Null,
        );

        check(
            "legacy object after next()",
            f.call("Legacy.ping", serde_json::json!({}))["result"].clone(),
            serde_json::json!({ "pong": true }),
        );
        check(
            "legacy object without the method",
            f.call("Legacy.nope", serde_json::json!({}))["error"]["code"].clone(),
            serde_json::json!(-32601),
        );
        f.call("Legacy.enable", serde_json::json!({}));
        f.call("Early.enable", serde_json::json!({}));
        check(
            "enables before provide() count",
            f.evaluate("ins.provide('Legacy'); ins.provide('Early'); [ins.isEnabled('Legacy'), ins.isEnabled('Early'), ins.isEnabled('Other')]"),
            serde_json::json!([true, true, false]),
        );
        check(
            "unknown domain",
            f.call("Nobody.thing", serde_json::json!({}))["error"]["code"].clone(),
            serde_json::json!(-32601),
        );
        f.call("Thing.disable", serde_json::json!({}));
        check(
            "listeners",
            f.evaluate("log"),
            serde_json::json!(["enable {\"flag\":true}", "disable"]),
        );
        check(
            "sessions",
            f.evaluate("ins.sessions().length"),
            serde_json::json!(1),
        );

        // a later `debugger;` still pauses: describe put the frontend's setting back
        f.ws.send(tungstenite::Message::text(
            serde_json::json!({ "id": 900, "method": "Runtime.evaluate", "params": { "expression": "debugger; 1" } }).to_string(),
        ))
        .unwrap();
        check(
            "pauses after describe",
            on_pause(&mut f.ws, "2 + 2"),
            serde_json::json!(4),
        );
        f.ws.close(None).unwrap();
        while f.ws.read().is_ok() {}
        results
    });

    rt.run_event_loop().unwrap();
    for (what, actual, expected) in client.join().unwrap() {
        assert_eq!(actual, expected, "{what}");
    }
    assert_eq!(rt.eval_to_string("log.at(-1)").unwrap(), "close true");
}

#[test]
fn ns_inspector_commands_while_paused() {
    let Some(mut rt) = runtime() else { return };
    let port = free_port();
    rt.start_inspector(port, false, "paused").unwrap();
    rt.run_script(
        r#"
        const ins = require('ns:inspector');
        ins.handle('Thing.now', () => ({ now: 'paused' }));
        setTimeout(() => { debugger; }, 300);
        "#,
        "paused-domains.js",
    )
    .unwrap();
    let client = std::thread::spawn(move || {
        let mut ws = tungstenite::connect(ws_url(port)).unwrap().0;
        send(&mut ws, 1, "Debugger.enable");
        let mut answer = None;
        loop {
            let msg: serde_json::Value =
                serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
            if msg["method"] == "Debugger.paused" {
                send(&mut ws, 2, "Thing.now");
            }
            if msg["id"] == 2 {
                answer = Some(msg["result"]["now"].clone());
                send(&mut ws, 3, "Debugger.resume");
            }
            if msg["id"] == 3 {
                return answer;
            }
        }
    });
    rt.run_event_loop().unwrap();
    assert_eq!(client.join().unwrap(), Some(serde_json::json!("paused")));
}
