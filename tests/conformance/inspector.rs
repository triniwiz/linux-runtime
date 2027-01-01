// DevTools against an engine's binary, for the tests of engines: they define BIN and include it.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

fn metadata() -> Option<PathBuf> {
    let arch = std::env::consts::ARCH;
    let path = match cfg!(target_env = "ohos") {
        true => format!("target/metadata/{arch}/metadata.bin"),
        false => format!("metadata-generator/tests/TestOutput/metadata-{arch}.bin"),
    };
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(path);
    std::env::var_os("NS_METADATA").map(PathBuf::from).or(Some(path)).filter(|p| p.exists())
}

struct DevTools {
    url: String,
    socket: WebSocket<MaybeTlsStream<TcpStream>>,
    last_id: i64,
    events: Vec<Value>,
}

impl DevTools {
    fn connect(url: String) -> Self {
        let (socket, _) = tungstenite::connect(&url).unwrap();
        if let MaybeTlsStream::Plain(stream) = socket.get_ref() {
            stream.set_read_timeout(Some(std::time::Duration::from_secs(10))).unwrap();
        }
        DevTools { url, socket, last_id: 0, events: Vec::new() }
    }

    fn read(&mut self) -> Value {
        let message = self.socket.read().expect("a message");
        serde_json::from_str(message.to_text().unwrap()).unwrap()
    }

    fn send(&mut self, method: &str, params: Value) {
        self.last_id += 1;
        let message = json!({ "id": self.last_id, "method": method, "params": params });
        self.socket.send(Message::text(message.to_string())).unwrap();
    }

    fn call(&mut self, method: &str, params: Value) -> Value {
        self.send(method, params);
        loop {
            let message = self.read();
            if message["id"] == self.last_id {
                return message["result"].clone();
            }
            self.events.push(message);
        }
    }

    fn event(&mut self, method: &str, matches: impl Fn(&Value) -> bool) -> Value {
        let is = |m: &Value| m["method"] == method && matches(&m["params"]);
        if let Some(i) = self.events.iter().position(is) {
            return self.events.remove(i)["params"].clone();
        }
        loop {
            let message = self.read();
            if is(&message) {
                return message["params"].clone();
            }
            self.events.push(message);
        }
    }
}

fn launch(flag: &str, script: &Path) -> Option<(Child, DevTools)> {
    let metadata = metadata()?;
    let mut child = Command::new(BIN)
        .arg("--metadata")
        .arg(metadata)
        .arg(format!("{flag}=0"))
        .arg(script)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let url = lines.find_map(|l| Some(l.unwrap().strip_prefix("Debugger listening on ")?.to_owned())).unwrap();
    std::thread::spawn(move || lines.for_each(drop));
    Some((child, DevTools::connect(url)))
}

fn script(name: &str, code: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("{}-{name}", std::process::id()));
    std::fs::write(&path, code).unwrap();
    std::fs::canonicalize(path).unwrap()
}

const CODE: &str = "function area(width, height) {
  const result = width * height;
  return result;
}
console.log('area', { value: area(6, 7) });
debugger;
console.log('done');
";

#[test]
fn breakpoints_console_and_sources() {
    let path = script("paused.js", CODE);
    let Some((mut child, mut tools)) = launch("--inspect-brk", &path) else { return };
    tools.call("Runtime.enable", json!({}));
    tools.call("Debugger.enable", json!({}));
    let url = format!("file://{}", path.display());
    let breakpoint = tools.call("Debugger.setBreakpointByUrl", json!({ "url": url, "lineNumber": 2 }));
    assert!(breakpoint["breakpointId"].is_string(), "{breakpoint}");
    tools.call("Runtime.runIfWaitingForDebugger", json!({}));

    let first = tools.event("Debugger.paused", |_| true);
    let parsed = tools.event("Debugger.scriptParsed", |p| p["url"] == url.as_str());
    let source = tools.call("Debugger.getScriptSource", json!({ "scriptId": parsed["scriptId"] }));
    assert!(source["scriptSource"].as_str().unwrap().contains("width * height"));
    assert_eq!(first["callFrames"][0]["location"]["scriptId"], parsed["scriptId"]);
    tools.call("Debugger.resume", json!({}));

    let at_breakpoint = tools.event("Debugger.paused", |_| true);
    let frame = &at_breakpoint["callFrames"][0];
    assert_eq!((&frame["functionName"], &frame["location"]["lineNumber"]), (&json!("area"), &json!(2)));
    let result = tools.call(
        "Debugger.evaluateOnCallFrame",
        json!({ "callFrameId": frame["callFrameId"], "expression": "result + 1" }),
    );
    assert_eq!(result["result"]["value"], 43);
    tools.call("Debugger.stepOut", json!({}));
    tools.event("Debugger.paused", |_| true);
    tools.call("Debugger.resume", json!({}));

    let logged = tools.event("Runtime.consoleAPICalled", |p| p["args"][0]["value"] == "area");
    let object = logged["args"][1]["objectId"].clone();
    tools.event("Debugger.paused", |_| true);
    let properties = tools.call("Runtime.getProperties", json!({ "objectId": object, "ownProperties": true }));
    assert_eq!(properties["result"][0]["value"]["value"], 42);
    // the process may exit before it answers
    tools.send("Debugger.resume", json!({}));
    assert!(child.wait().unwrap().success());
    let mut output = String::new();
    child.stdout.take().unwrap().read_to_string(&mut output).unwrap();
    assert!(output.ends_with("done\n"), "{output}");
}

#[test]
fn a_running_app() {
    let path = script("running.mjs", "globalThis.count = 0;\nsetInterval(() => { count++; }, 5);\n");
    let Some((mut child, mut tools)) = launch("--inspect", &path) else { return };
    let evaluate = |tools: &mut DevTools, expression: &str| {
        tools.call("Runtime.evaluate", json!({ "expression": expression, "returnByValue": true }))["result"]["value"].clone()
    };
    tools.call("Runtime.enable", json!({}));
    assert_eq!(evaluate(&mut tools, "strlen('abc')"), 3);
    assert_eq!(evaluate(&mut tools, "count >= 0"), true);
    // a loop that never ends can be paused
    evaluate(&mut tools, "globalThis.stop = false; setTimeout(() => { while (!stop) {} globalThis.left = true; }, 0); 1");
    // not waiting for the first answer, as V8 only looks at messages in the loop for a pause
    tools.send("Debugger.enable", json!({}));
    tools.call("Debugger.pause", json!({}));
    let paused = tools.event("Debugger.paused", |_| true);
    let frame = paused["callFrames"][0]["callFrameId"].clone();
    tools.call("Debugger.evaluateOnCallFrame", json!({ "callFrameId": frame, "expression": "globalThis.stop = true" }));
    tools.call("Debugger.resume", json!({}));
    while evaluate(&mut tools, "globalThis.left === true") != true {}
    tools.socket.close(None).unwrap();
    while tools.socket.read().is_ok() {}
    let mut other = DevTools::connect(tools.url);
    assert_eq!(evaluate(&mut other, "stop"), true);
    child.kill().unwrap();
    child.wait().unwrap();
}
