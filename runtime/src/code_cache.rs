//! V8's bytecode of the app's scripts, kept between launches.

use crate::state::State;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Smaller sources compile faster than a file opens.
const MIN_SOURCE: usize = 32 * 1024;
/// Late enough to include the functions of the first screen.
const WRITE_DELAY: Duration = Duration::from_secs(3);

enum Script {
    Function(v8::Global<v8::Function>),
    Module(v8::Global<v8::UnboundModuleScript>),
}

pub struct CodeCache {
    dir: PathBuf,
    used: RefCell<Vec<String>>,
    pending: RefCell<Vec<(String, Script)>>,
}

fn hash(seed: u64, bytes: &[u8]) -> u64 {
    let step = |h: u64, v: u64| (h.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95);
    let mut chunks = bytes.chunks_exact(8);
    let mut h = step(seed, bytes.len() as u64);
    for chunk in &mut chunks {
        h = step(h, u64::from_le_bytes(chunk.try_into().unwrap()));
    }
    chunks.remainder().iter().fold(h, |h, b| step(h, (*b).into()))
}

/// The file's data after its checksum. V8 doesn't notice damaged data.
fn read(file: &Path) -> Option<Vec<u8>> {
    let mut data = std::fs::read(file).ok()?;
    let sum = data.len().checked_sub(8)?;
    let stored = u64::from_le_bytes(data[sum..].try_into().unwrap());
    data.truncate(sum);
    (hash(0, &data) == stored).then_some(data)
}

fn write(dir: &Path, used: &[String], files: &[(String, Vec<u8>)]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    for (name, data) in files {
        let partial = dir.join(format!("{name}.{}", std::process::id()));
        std::fs::write(&partial, data)?;
        std::fs::rename(&partial, dir.join(name))?;
    }
    for entry in std::fs::read_dir(dir)?.flatten() {
        if !used.iter().any(|name| entry.file_name() == name.as_str()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    Ok(())
}

impl CodeCache {
    pub fn new(dir: PathBuf) -> Self {
        CodeCache { dir, used: Default::default(), pending: Default::default() }
    }

    fn name(scope: &mut v8::PinScope<'_, '_>, path: &Path, source: v8::Local<v8::String>) -> Option<String> {
        if source.length() < MIN_SOURCE {
            return None;
        }
        let view = v8::ValueView::new(scope, source);
        let bytes = match view.data() {
            v8::ValueViewData::OneByte(chars) => chars,
            // SAFETY: any u16 is two bytes
            v8::ValueViewData::TwoByte(units) => unsafe { std::slice::from_raw_parts(units.as_ptr().cast(), units.len() * 2) },
        };
        Some(format!("{:016x}.v8", hash(hash(0, path.to_string_lossy().as_bytes()), bytes)))
    }

    fn add(&self, st: &State, name: String, script: Script) {
        let mut pending = self.pending.borrow_mut();
        if pending.is_empty() {
            st.main_loop.add_timer(WRITE_DELAY, Box::new(|| {
                crate::event_loop::with_current(|st| crate::event_loop::with_js(st, |scope| {
                    if let Some(cache) = st.code_cache.get() {
                        cache.save(scope);
                    }
                }));
                false
            }));
        }
        pending.push((name, script));
    }

    fn save(&self, scope: &mut v8::PinScope<'_, '_>) {
        let files: Vec<_> = self
            .pending
            .take()
            .into_iter()
            .filter_map(|(name, script)| {
                let data = match script {
                    Script::Function(f) => v8::Local::new(scope, f).create_code_cache(),
                    Script::Module(m) => v8::Local::new(scope, m).create_code_cache(),
                }?;
                let mut data = data.to_vec();
                data.extend(hash(0, &data).to_le_bytes());
                Some((name, data))
            })
            .collect();
        let (dir, used) = (self.dir.clone(), self.used.borrow().clone());
        std::thread::spawn(move || {
            if let Err(e) = write(&dir, &used, &files) {
                eprintln!("code cache: {}: {e}", dir.display());
            }
        });
    }
}

/// Compiles `source` with the cached bytecode, or caches its own later.
fn compile<'s, T>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    path: &Path,
    source: v8::Local<'s, v8::String>,
    origin: &v8::ScriptOrigin,
    compile: impl FnOnce(&mut v8::PinScope<'s, '_>, &mut v8::script_compiler::Source, v8::script_compiler::CompileOptions) -> Option<T>,
    script: impl FnOnce(&mut v8::PinScope<'s, '_>, &T) -> Script,
) -> Option<T> {
    use v8::script_compiler::{CachedData, CompileOptions, Source};
    let cache = st.code_cache.get();
    let Some((cache, name)) = cache.and_then(|c| Some((c, CodeCache::name(scope, path, source)?))) else {
        return compile(scope, &mut Source::new(source, Some(origin)), CompileOptions::NoCompileOptions);
    };
    cache.used.borrow_mut().push(name.clone());
    if let Some(data) = read(&cache.dir.join(&name)) {
        let mut source = Source::new_with_cached_data(source, Some(origin), CachedData::new(&data));
        let compiled = compile(scope, &mut source, CompileOptions::ConsumeCodeCache)?;
        if source.get_cached_data().is_some_and(|data| data.rejected()) {
            let script = script(scope, &compiled);
            cache.add(st, name, script);
        }
        return Some(compiled);
    }
    let compiled = compile(scope, &mut Source::new(source, Some(origin)), CompileOptions::NoCompileOptions)?;
    let script = script(scope, &compiled);
    cache.add(st, name, script);
    Some(compiled)
}

pub fn compile_function<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    path: &Path,
    source: v8::Local<'s, v8::String>,
    origin: &v8::ScriptOrigin,
    params: &[v8::Local<'s, v8::String>],
) -> Option<v8::Local<'s, v8::Function>> {
    compile(
        scope,
        st,
        path,
        source,
        origin,
        |scope, source, options| v8::script_compiler::compile_function(scope, source, params, &[], options, v8::script_compiler::NoCacheReason::NoReason),
        |scope, function| Script::Function(v8::Global::new(scope, *function)),
    )
}

pub fn compile_module<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    path: &Path,
    source: v8::Local<'s, v8::String>,
    origin: &v8::ScriptOrigin,
) -> Option<v8::Local<'s, v8::Module>> {
    compile(
        scope,
        st,
        path,
        source,
        origin,
        |scope, source, options| v8::script_compiler::compile_module2(scope, source, options, v8::script_compiler::NoCacheReason::NoReason),
        |scope, module| {
            let script = module.get_unbound_module_script(scope);
            Script::Module(v8::Global::new(scope, script))
        },
    )
}
