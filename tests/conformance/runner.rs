// Runs every conformance script with an engine binary; `include!`d by each engine's tests.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).ancestors().find(|p| p.join("tests/conformance/harness.js").exists()).unwrap().to_path_buf()
}

/// harmonyos/scripts/test.sh builds the addon, the ICU library and the metadata.
const OHOS: bool = cfg!(target_env = "ohos");

/// The addon used by napi-addon.js, `None` without a C compiler.
fn build_addon(repo: &Path) -> Option<()> {
    let fixtures = repo.join("runtime/tests/fixtures/napi");
    if OHOS {
        return fixtures.join("build/addon.node").exists().then_some(());
    }
    std::fs::create_dir_all(fixtures.join("build")).ok()?;
    let status = Command::new("cc")
        .args(["-shared", "-fPIC", "-O2", "-DNODE_GYP_MODULE_NAME=addon", "-I"])
        .arg(fixtures.join("include"))
        .arg(fixtures.join("addon.c"))
        .arg("-o")
        .arg(fixtures.join("build/addon.node"))
        .arg("-lpthread")
        .status()
        .ok()?;
    status.success().then_some(())
}

/// The ICU data library for the V8 engines (web-intl.js), `None` without a C
/// compiler. One folder per engine binary: the engines' suites run at the same time.
fn build_icu(repo: &Path, bin: &str) -> Option<PathBuf> {
    let arch = if cfg!(target_arch = "x86_64") { "x64" } else { "arm64" };
    if OHOS {
        return Some(repo.join("target/icu").join(arch).join("libnativescript_icu.so")).filter(|p| p.exists());
    }
    let name = Path::new(bin).file_name()?.to_string_lossy().into_owned();
    let out = repo.join("target/icu-test").join(name);
    let status = Command::new("bash").arg(repo.join("scripts/build-icu.sh")).arg(&out).current_dir(repo).status().ok()?;
    status.success().then(|| out.join(arch).join("libnativescript_icu.so"))
}

fn metadata(repo: &Path) -> Option<PathBuf> {
    let arch = std::env::consts::ARCH;
    let meta = repo.join(if OHOS {
        format!("target/metadata/{arch}/metadata.bin")
    } else {
        format!("metadata-generator/tests/TestOutput/metadata-{arch}.bin")
    });
    if !meta.exists() {
        eprintln!("skipping: {} not found", meta.display());
        return None;
    }
    Some(meta)
}

#[allow(dead_code)]
fn check_without_icu_package(bin: &str) {
    let german = b"icudt78l/de.res";
    assert!(!std::fs::read(bin).unwrap().windows(german.len()).any(|w| w == german), "all of ICU's data is linked");
    let repo = repo();
    let Some(meta) = metadata(&repo) else { return };
    let script = repo.join("tests/conformance/no-icu-package/english-only.js");
    for lang in ["en_US.UTF-8", "de_DE.UTF-8"] {
        let mut command = Command::new(bin);
        command.arg("--metadata").arg(&meta).arg(&script).env_remove("NS_ICU_LIBRARY").env_remove("LC_ALL").env_remove("LC_MESSAGES");
        let out = command.env("LANG", lang).env("TZ", "America/New_York").output().unwrap();
        assert!(out.status.success(), "{lang}: {}", String::from_utf8_lossy(&out.stderr));
    }
}

/// Serves tests/conformance/http-fixtures for HTTP module imports, and /echo, /json and /redirect
/// for fetch; returns its origin.
fn http_fixtures(dir: PathBuf) -> String {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(&stream);
            let mut head = Vec::new();
            loop {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(n) if n > 0 && !line.trim().is_empty() => head.push(line.trim().to_owned()),
                    _ => break,
                }
            }
            let header = |name: &str| {
                let values = head.iter().skip(1).filter_map(|h| h.split_once(": "));
                values.filter(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.to_owned()).next().unwrap_or_default()
            };
            let mut body = vec![0; header("content-length").parse().unwrap_or(0)];
            let _ = reader.read_exact(&mut body);
            let mut request = head.first().map(String::as_str).unwrap_or("").split_whitespace();
            let (method, target) = (request.next().unwrap_or(""), request.next().unwrap_or("/"));
            let answer = match target {
                "/json" => Some(("200 OK", "Content-Type: application/json\r\nX-Test: yes\r\n", br#"{"hello":"world"}"#.to_vec())),
                "/redirect" => Some(("302 Found", "Location: /json\r\n", Vec::new())),
                "/echo" => Some(("200 OK", "", [format!("{method} {} ", header("x-echo")).as_bytes(), &body].concat())),
                _ => None,
            };
            if let Some((status, headers, body)) = answer {
                let _ = write!(stream, "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len())
                    .and_then(|_| stream.write_all(&body));
                continue;
            }
            let path = target.split('?').next().unwrap_or("").trim_start_matches('/');
            let path = match path.strip_prefix("slow/") {
                Some(rest) => {
                    std::thread::sleep(std::time::Duration::from_millis(300));
                    rest.to_owned()
                }
                None => path.to_owned(),
            };
            let body = (!path.contains("..")).then(|| std::fs::read(dir.join(&path)).ok()).flatten();
            let _ = match body {
                Some(b) => write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/javascript\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", b.len())
                    .and_then(|_| stream.write_all(&b)),
                None => write!(stream, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
            };
        }
    });
    origin
}

fn ws_echo() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let Ok(mut ws) = tungstenite::accept(stream) else { return };
                while let Ok(message) = ws.read() {
                    if (message.is_text() || message.is_binary()) && ws.send(message).is_err() {
                        return;
                    }
                }
            });
        }
    });
    url
}

/// (exit success, stderr), killed after 30s.
fn run_script(bin: &str, meta: &Path, script: &Path, [http, ws]: [&str; 2], icu: Option<&Path>) -> (bool, String) {
    let mut command = Command::new(bin);
    if let Some(icu) = icu {
        command.env("NS_ICU_LIBRARY", icu);
    }
    let mut child = command
        .env("NS_TEST_HTTP", http)
        .env("NS_TEST_WS", ws)
        .env("NS_TEST_PLATFORM", if OHOS { "harmonyos" } else { "linux" })
        // `gc()` for tests of GC-driven behavior (V8 engines; the others skip those parts)
        .env("NS_V8_FLAGS", "--expose-gc")
        .arg("--metadata")
        .arg(meta)
        .arg(script)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("engine binary");
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if start.elapsed() > Duration::from_secs(30) {
            let _ = child.kill();
            break None;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let mut stderr = String::new();
    use std::io::Read;
    let _ = child.stderr.take().unwrap().read_to_string(&mut stderr);
    match status {
        Some(s) => (s.success(), stderr),
        None => (false, format!("timed out\n{stderr}")),
    }
}

pub fn run_suite(bin: &str) {
    let repo = repo();
    let Some(meta) = metadata(&repo) else { return };
    let dir = repo.join("tests/conformance");
    let http = http_fixtures(dir.join("http-fixtures"));
    let ws = ws_echo();
    let has_addon = build_addon(&repo).is_some();
    let icu = build_icu(&repo, bin);
    let mut scripts: Vec<(PathBuf, Option<String>)> = Vec::new();
    for (sub, failing) in [("", false), (if OHOS { "ohos" } else { "linux" }, false), ("fail", true)] {
        for entry in std::fs::read_dir(dir.join(sub)).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if !(name.ends_with(".js") || name.ends_with(".mjs")) || name == "harness.js" || (name == "napi-addon.js" && !has_addon) {
                continue;
            }
            let expect = failing.then(|| {
                let src = std::fs::read_to_string(&path).unwrap();
                src.lines().next().and_then(|l| l.strip_prefix("// expect: ")).unwrap_or("").to_owned()
            });
            scripts.push((path, expect));
        }
    }
    scripts.sort();
    let failures: Vec<String> = std::thread::scope(|s| {
        let handles: Vec<_> = scripts
            .iter()
            .map(|(script, expect)| {
                let (meta, dir, servers, icu) = (&meta, &dir, [http.as_str(), ws.as_str()], icu.as_deref());
                s.spawn(move || {
                    let name = script.strip_prefix(dir).unwrap().display().to_string();
                    let (ok, stderr) = run_script(bin, meta, script, servers, icu);
                    match expect {
                        None if !ok => Some(format!("{name}: failed\n{stderr}")),
                        Some(e) if ok => Some(format!("{name}: expected a failure ({e})")),
                        Some(e) if !stderr.contains(e.as_str()) => Some(format!("{name}: expected '{e}' in\n{stderr}")),
                        _ => None,
                    }
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().unwrap()).collect()
    });
    assert!(failures.is_empty(), "{} of {} conformance scripts failed:\n\n{}", failures.len(), scripts.len(), failures.join("\n"));
}
