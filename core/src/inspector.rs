//! The DevTools side of a debugger: the HTTP endpoints frontends find it by, and the WebSocket
//! they talk to it through, one frontend at a time.

use crate::nsbundle::crypto;
use crate::platform::TITLE;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::time::Duration;
use tungstenite::Message;

/// Connections are numbered from 1 and never reused.
static CONNECTIONS: AtomicU64 = AtomicU64::new(0);

/// Called on the server's thread.
pub trait Frontend: Send + 'static {
    fn connected(&self, connection: u64, outbox: Sender<String>);
    fn received(&self, connection: u64, message: String);
    fn disconnected(&self, connection: u64);
}

/// Serves `frontend` on `port` of localhost, 0 for any free one.
pub fn listen(port: u16, title: &str, frontend: impl Frontend) -> Result<(), String> {
    let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("inspector port {port}: {e}"))?;
    let port = listener.local_addr().map_or(port, |a| a.port());
    // unguessable: web pages can open WebSockets to localhost
    let hex = crypto::to_hex(&crypto::random::<16>());
    let id = format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]);
    eprintln!("Debugger listening on ws://127.0.0.1:{port}/{id}");
    eprintln!("Open chrome://inspect or devtools://devtools/bundled/js_app.html?ws=127.0.0.1:{port}/{id}");
    let title = title.to_owned();
    std::thread::Builder::new()
        .name("inspector".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                serve(stream, port, &id, &title, &frontend);
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(())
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

fn serve(mut stream: TcpStream, port: u16, id: &str, title: &str, frontend: &impl Frontend) {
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
        let _ = stream.read(&mut vec![0; n]);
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
    let Ok(mut ws) = stream.try_clone().map_err(drop).and_then(|s| tungstenite::accept(s).map_err(drop)) else {
        return;
    };
    let connection = CONNECTIONS.fetch_add(1, Ordering::SeqCst) + 1;
    let (outbox, messages) = channel::<String>();
    frontend.connected(connection, outbox);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(10)));
    'open: loop {
        for message in messages.try_iter() {
            if ws.send(Message::text(message)).is_err() {
                break 'open;
            }
        }
        match ws.read() {
            Ok(Message::Text(text)) => frontend.received(connection, text.to_string()),
            Ok(Message::Close(_)) => break,
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(_) => break,
        }
    }
    frontend.disconnected(connection);
}
