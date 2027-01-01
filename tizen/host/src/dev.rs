//! Development server for live updates and logs, used by the NativeScript CLI.
//!
//! TVs don't give the CLI a shell, the app's logs or access to its files, so debug builds provide
//! these themselves. Release builds don't include `res/dev` and never start the server. That file
//! holds `<secret key> <build id>`.
//!
//! The server listens on the TV's loopback address, and the CLI connects through `sdb forward`. The
//! first line of a connection is the key. Every following line is a command, answered with `ok` or
//! `failed <reason>`:
//!
//! - `put <size> <path>`: writes a file; its bytes follow the line
//! - `get <path>`: reads a file; the answer is `ok <size>` and its bytes
//! - `delete <path>`: deletes a file or folder
//! - `clear`: empties the `app` folder, which has the app's JavaScript
//! - `livesync`: applies the changed files to the running app
//! - `logs`: streams the app's output over this connection, starting with the lines kept so far
//! - `exit`: exits the app

use nativescript_core::main_loop::MainLoop;
use nativescript_napi::event_loop;
use std::collections::VecDeque;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

const PORT: u16 = 18271;
const KEPT_LINES: usize = 1000;

static ON: AtomicBool = AtomicBool::new(false);
static OUTPUT: Mutex<Output> = Mutex::new(Output { lines: VecDeque::new(), client: None });

struct Output {
    lines: VecDeque<Vec<u8>>,
    client: Option<TcpStream>,
}

pub struct Dev {
    key: String,
    /// The folder that the CLI can read and write.
    dir: PathBuf,
    pub app: PathBuf,
}

impl Dev {
    /// `None` in release builds.
    pub fn new(packaged: &Path, data: &Path) -> Option<Dev> {
        let build = fs::read_to_string(packaged.with_file_name("dev")).ok()?;
        let key = build.split_whitespace().next()?.to_string();
        ON.store(true, Ordering::Relaxed);
        let dir = data.join("dev");
        let app = dir.join("app");
        if fs::read_to_string(dir.join("build")).ok().as_ref() != Some(&build) {
            // first start of a newly installed build
            let _ = fs::remove_dir_all(&dir);
            if let Err(e) = copy(packaged, &app).and_then(|()| fs::write(dir.join("build"), &build)) {
                eprintln!("NativeScript: no live updates: {}: {e}", dir.display());
                return Some(Dev { key, dir, app: packaged.into() });
            }
        }
        Some(Dev { key, dir, app })
    }

    pub fn listen(self, main_loop: MainLoop) {
        std::thread::spawn(move || {
            let listener = loop {
                match TcpListener::bind(("127.0.0.1", PORT)) {
                    Ok(listener) => break listener,
                    // the previous instance may still be closing and hold the port
                    Err(_) => std::thread::sleep(Duration::from_millis(500)),
                }
            };
            for stream in listener.incoming().flatten() {
                let _ = self.serve(stream, &main_loop);
            }
        });
    }

    fn serve(&self, mut stream: TcpStream, main_loop: &MainLoop) -> io::Result<()> {
        // connections are served one at a time, so an idle one must not block the next
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;
        let mut reader = BufReader::new(stream.try_clone()?);
        if line(&mut reader)? != self.key {
            return stream.write_all(b"failed another build\n");
        }
        stream.write_all(b"ok\n")?;
        loop {
            let command = line(&mut reader)?;
            let (name, rest) = command.split_once(' ').unwrap_or((&command, ""));
            let result = match name {
                "" => return Ok(()),
                "put" => {
                    let (size, path) = rest.split_once(' ').unwrap_or_default();
                    let mut content = vec![0; size.parse().map_err(io::Error::other)?];
                    reader.read_exact(&mut content)?;
                    self.file(path).and_then(|file| put(&file, &content))
                }
                "get" => match self.file(rest).and_then(fs::read) {
                    Ok(content) => {
                        stream.write_all(format!("ok {}\n", content.len()).as_bytes())?;
                        stream.write_all(&content)?;
                        continue;
                    }
                    Err(e) => Err(e),
                },
                "delete" => self.file(rest).and_then(|file| match fs::metadata(&file) {
                    Ok(m) if m.is_dir() => fs::remove_dir_all(file),
                    Ok(_) => fs::remove_file(file),
                    Err(_) => Ok(()),
                }),
                "clear" => self.file("app").and_then(|app| fs::remove_dir_all(&app).and_then(|()| fs::create_dir_all(app))),
                "livesync" => {
                    event_loop::post(main_loop, false, Box::new(event_loop::livesync));
                    Ok(())
                }
                "logs" => return attach(stream),
                "exit" => {
                    stream.write_all(b"ok\n")?;
                    // SAFETY: nothing of the app runs after it
                    unsafe { libc::_exit(0) }
                }
                _ => Err(io::Error::other("unknown command")),
            };
            match result {
                Ok(()) => stream.write_all(b"ok\n")?,
                Err(e) => stream.write_all(format!("failed {e}\n").as_bytes())?,
            }
        }
    }

    fn file(&self, path: &str) -> io::Result<PathBuf> {
        let path = Path::new(path);
        if path.as_os_str().is_empty() || !path.components().all(|c| matches!(c, Component::Normal(_))) {
            return Err(io::Error::other("not a path in the folder"));
        }
        Ok(self.dir.join(path))
    }
}

fn line(reader: &mut impl BufRead) -> io::Result<String> {
    let mut line = String::new();
    reader.take(4096).read_line(&mut line)?;
    Ok(line.trim_end().into())
}

fn put(file: &Path, content: &[u8]) -> io::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(file, content)
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?.path();
        let to = to.join(entry.file_name().unwrap());
        if entry.is_dir() {
            copy(&entry, &to)?;
        } else {
            // not fs::copy, which would also copy the package's read-only permissions
            fs::write(to, fs::read(entry)?)?;
        }
    }
    Ok(())
}

fn attach(mut stream: TcpStream) -> io::Result<()> {
    let mut output = OUTPUT.lock().unwrap();
    for line in output.lines.drain(..) {
        stream.write_all(&line)?;
    }
    output.client = Some(stream);
    Ok(())
}

/// Sends a line of the app's output to the CLI, or keeps it until the CLI connects.
pub fn log(text: &[u8]) {
    if !ON.load(Ordering::Relaxed) {
        return;
    }
    let line = [text, b"\n"].concat();
    let mut output = OUTPUT.lock().unwrap();
    if let Some(client) = &mut output.client {
        if client.write_all(&line).is_ok() {
            return;
        }
        output.client = None;
    }
    if output.lines.len() == KEPT_LINES {
        output.lines.pop_front();
    }
    output.lines.push_back(line);
}
