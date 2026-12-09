//! ES modules for engines whose Node-API shim exposes no module loader (all of
//! them). As in the Windows runtime, each module is transformed with oxc's
//! `ModuleRunnerTransform` (Vite's ssrTransform) into a function whose
//! imports, exports, `import.meta` and `import()` go through a JS module runner
//! (`RUNNER`) keeping the registry. Exports are getters hoisted above the
//! imports, so live bindings hold through cycles. A module with top-level await
//! becomes an async function; any other a generator yielding at each import, so
//! a synchronous graph evaluates without a microtask turn.
//!
//! Resolution is the shared Node style resolver; HTTP modules are fetched (release builds:
//! see `resolve::check_remote`), `ns:module` is the dev host API, and `import()` in CommonJS
//! is rewritten to go through the runner.

use crate::js::*;
use crate::modules::{load_addon, require_cjs, Load, Pump, CJS_IMPORT};
use crate::state::{current, state, State};
use crate::sys::*;
use nativescript_core::resolve::{
    app_url_to_path, check_remote, configure_loader, dir_of, file_url_to_path, format_of, is_url,
    is_volatile, path_to_file_url, read_source, require_dir, resolve, Format, Kind,
};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use nativescript_core::glib::{g_main_context_iteration, g_main_context_wakeup, gpointer};
use std::sync::mpsc::{channel, TryRecvError};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

const WRAPPER_HEAD: &str = "(async function (";
/// Modules without top-level await are generators yielding at each import, so the runner
/// evaluates a graph whose imports are ready synchronously, with no microtask turn
const SYNC_WRAPPER_HEAD: &str = "(function* (";
/// The runner's module body parameters, in the order `RUNNER` passes them.
const WRAPPER_PARAMS: &str = "__vite_ssr_exports__, __vite_ssr_import_meta__, \
__vite_ssr_import__, __vite_ssr_dynamic_import__, __vite_ssr_exportAll__, __vite_ssr_exportName__) \
{\"use strict\";";
const WRAPPER_TAIL: &str = "\n})";

pub struct Transformed {
    pub code: String,
    pub deps: Vec<String>,
    /// the module body uses top-level await
    pub tla: bool,
}

/// `await __vite_ssr_import__(…)` → `yield __vite_ssr_import__(…)`
fn yield_imports<'a>(allocator: &'a oxc::allocator::Allocator, program: &mut oxc::ast::ast::Program<'a>) {
    use oxc::allocator::TakeIn;
    use oxc::ast::ast::*;
    use oxc::ast::builder::AstBuilder;
    use oxc::ast_visit::{walk_mut, VisitMut};
    struct Yields<'a>(AstBuilder<'a>, &'a oxc::allocator::Allocator);
    impl<'a> VisitMut<'a> for Yields<'a> {
        fn visit_expression(&mut self, it: &mut Expression<'a>) {
            walk_mut::walk_expression(self, it);
            let Expression::AwaitExpression(a) = it else { return };
            let Expression::CallExpression(call) = &a.argument else { return };
            if !matches!(&call.callee, Expression::Identifier(id) if id.name == "__vite_ssr_import__") {
                return;
            }
            let span = a.span;
            let argument = a.argument.take_in(&self.1);
            *it = Expression::new_yield_expression(span, false, Some(argument), &self.0);
        }
    }
    Yields(AstBuilder::new(allocator), allocator).visit_program(program);
}

fn has_top_level_await(program: &oxc::ast::ast::Program) -> bool {
    use oxc::ast::ast::*;
    use oxc::ast_visit::{walk, Visit};
    use oxc::syntax::scope::ScopeFlags;
    struct Finder(bool);
    impl<'a> Visit<'a> for Finder {
        fn visit_function(&mut self, _: &Function<'a>, _: ScopeFlags) {}
        fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
        fn visit_await_expression(&mut self, _: &AwaitExpression<'a>) {
            self.0 = true;
        }
        fn visit_for_of_statement(&mut self, it: &ForOfStatement<'a>) {
            self.0 |= it.r#await;
            walk::walk_for_of_statement(self, it);
        }
        fn visit_variable_declaration(&mut self, it: &VariableDeclaration<'a>) {
            self.0 |= it.kind == VariableDeclarationKind::AwaitUsing;
            walk::walk_variable_declaration(self, it);
        }
    }
    let mut finder = Finder(false);
    finder.visit_program(program);
    finder.0
}

fn line_col(source: &str, offset: usize) -> (usize, usize) {
    let before = &source[..offset.min(source.len())];
    let line = before.matches('\n').count() + 1;
    let col = before.rfind('\n').map_or(before.len(), |i| before.len() - i - 1) + 1;
    (line, col)
}

/// The runner's async wrapper for a module. `Err` is a SyntaxError message.
pub fn transform(source: &str, key: &str) -> Result<Transformed, String> {
    use oxc::allocator::Allocator;
    use oxc::codegen::Codegen;
    use oxc::parser::Parser;
    use oxc::semantic::SemanticBuilder;
    use oxc::span::SourceType;
    use oxc_transformer_plugins::ModuleRunnerTransform;

    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::mjs()).parse();
    if let Some(error) = parsed.diagnostics.first() {
        let at = error
            .labels
            .as_ref()
            .first()
            .map(|label| line_col(source, label.offset() as usize));
        return Err(match at {
            Some((line, col)) => format!("{} ({key}:{line}:{col})", error.message),
            None => format!("{} ({key})", error.message),
        });
    }
    let mut program = parsed.program;
    let tla = has_top_level_await(&program);
    let scoping = SemanticBuilder::new().build(&program).semantic.into_scoping();
    let (deps, _dynamic) =
        ModuleRunnerTransform::new().transform(&allocator, &mut program, scoping);
    if !tla {
        yield_imports(&allocator, &mut program);
    }
    let body = Codegen::new().build(&program).code;
    let mut deps: Vec<String> = deps.into_iter().collect();
    deps.sort();
    Ok(Transformed {
        code: format!("{}{WRAPPER_PARAMS}{body}{WRAPPER_TAIL}", if tla { WRAPPER_HEAD } else { SYNC_WRAPPER_HEAD }),
        deps,
        tla,
    })
}

thread_local! {
    /// `__nsEsmRunner`, installed on first use
    static RUNNER: Cell<napi_ref> = const { Cell::new(null_mut()) };
}

fn fail<T>(js: Js, e: Option<String>) -> Load<T> {
    if let Some(e) = &e {
        js.throw(e);
    }
    Err(None)
}

fn throw_syntax_error(js: Js, message: &str) {
    let error = js
        .get(js.global(), "SyntaxError")
        .and_then(|ctor| {
            let mut v = null_mut();
            let arg = js.string(message);
            ok(unsafe { napi_new_instance(js.0, ctor, 1, &arg, &mut v) }).map(|_| v)
        });
    match error {
        Ok(e) => unsafe {
            napi_throw(js.0, e);
        },
        Err(_) => js.throw(message),
    }
}

/// `__nsEsmLoad(key) → { kind, fn, deps } | { kind, value }`
fn load(st: &State, key: &str) -> Load<napi_value> {
    let js = st.js();
    let path = Path::new(key);
    let out = js.object();
    let kind = match format_of(path) {
        Format::Esm => {
            let source = if is_url(path) {
                fetch(key)?
            } else {
                read_source(path)?
            };
            let t = match transform(&source, key) {
                Ok(t) => t,
                Err(e) => {
                    throw_syntax_error(js, &e);
                    return Err(None);
                }
            };
            let function = crate::run_script(js, &t.code, key).map_err(|_| None)?;
            let deps: Vec<napi_value> = t.deps.iter().map(|d| js.string(d)).collect();
            js.set(out, "fn", function);
            js.set(out, "deps", js.array(&deps));
            js.set(out, "tla", js.boolean(t.tla));
            js.set(out, "generator", js.boolean(!t.tla));
            "esm"
        }
        Format::CommonJs => {
            js.set(out, "value", require_cjs(st, path)?);
            "cjs"
        }
        Format::Addon => {
            js.set(out, "value", load_addon(st, path)?);
            "cjs"
        }
        Format::Json => {
            let text = std::fs::read_to_string(path).map_err(|e| format!("{key}: {e}"))?;
            let json = js.get(js.global(), "JSON").map_err(|_| None)?;
            let parse = js.get(json, "parse").map_err(|_| None)?;
            let value = js.call(parse, json, &[js.string(&text)]).map_err(|_| None)?;
            js.set(out, "value", value);
            "json"
        }
    };
    js.set(out, "kind", js.string(kind));
    Ok(out)
}

static DEV_BOOT_COMPLETE: AtomicBool = AtomicBool::new(false);

thread_local! {
    static PUMPING: Cell<bool> = const { Cell::new(false) };
}

/// Until dev boot completes, fetches off-thread and keeps the loop running meanwhile.
fn fetch(url: &str) -> Result<String, String> {
    let st = current().filter(|_| !DEV_BOOT_COMPLETE.load(Ordering::Relaxed) && !PUMPING.get());
    let Some(st) = st else {
        return get(url);
    };
    let context = st.main_context.context;
    let (tx, rx) = channel();
    let owned = url.to_owned();
    std::thread::spawn(move || {
        let _ = tx.send(get(&owned));
        unsafe { g_main_context_wakeup(context as gpointer) };
    });
    PUMPING.set(true);
    let result = loop {
        match rx.try_recv() {
            Ok(r) => break r,
            Err(TryRecvError::Empty) => unsafe {
                g_main_context_iteration(context as gpointer, 1);
            },
            Err(TryRecvError::Disconnected) => break Err(format!("{url}: fetch failed")),
        }
    };
    PUMPING.set(false);
    result
}

/// Body of an HTTP module (dev servers, or remote modules a release app allows).
fn get(url: &str) -> Result<String, String> {
    use std::sync::OnceLock;
    use std::time::Duration;
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    let agent = AGENT.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(30))
            .timeout_read(Duration::from_secs(120))
            .build()
    });
    let response = agent.get(url).call().map_err(|e| format!("{url}: {e}"))?;
    // an https module may redirect to http
    check_remote(response.get_url())?;
    response.into_string().map_err(|e| format!("{url}: {e}"))
}

/// Resolves `spec` from the module `referrer` (a key), or the working directory.
fn resolve_key(spec: &str, referrer: Option<&str>) -> Result<PathBuf, String> {
    let base = match referrer {
        Some(r) => dir_of(Path::new(r)),
        None => std::env::current_dir().unwrap_or_default(),
    };
    resolve(spec, &base, Kind::Import)
}

fn opt_string(js: Js, v: napi_value) -> Option<String> {
    matches!(js.type_of(v), STRING).then(|| js.to_string(v))
}

unsafe extern "C" fn native_load(env: napi_env, info: napi_callback_info) -> napi_value {
    let st = state(env);
    let (a, ..) = cb_args::<1>(env, info);
    let key = st.js().to_string(a[0]);
    load(st, &key).or_else(|e| fail(st.js(), e)).unwrap_or(null_mut())
}

unsafe extern "C" fn native_resolve(env: napi_env, info: napi_callback_info) -> napi_value {
    let js = Js(env);
    let (a, ..) = cb_args::<2>(env, info);
    let spec = js.to_string(a[0]);
    match resolve_key(&spec, opt_string(js, a[1]).as_deref()) {
        Ok(p) => js.string(&p.to_string_lossy()),
        Err(e) => {
            js.throw(&e);
            null_mut()
        }
    }
}

unsafe extern "C" fn native_file_url(env: napi_env, info: napi_callback_info) -> napi_value {
    let js = Js(env);
    let (a, ..) = cb_args::<1>(env, info);
    let key = js.to_string(a[0]);
    if is_url(Path::new(&key)) {
        return js.string(&key);
    }
    js.string(&path_to_file_url(Path::new(&key)))
}

/// Registry key of a module URL (`file:` URLs are paths).
unsafe extern "C" fn native_key_of(env: napi_env, info: napi_callback_info) -> napi_value {
    let js = Js(env);
    let (a, ..) = cb_args::<1>(env, info);
    let url = js.to_string(a[0]);
    match url.starts_with("file:") {
        true => js.string(&file_url_to_path(&url).to_string_lossy()),
        false => js.string(&url),
    }
}

unsafe extern "C" fn native_is_esm(env: napi_env, info: napi_callback_info) -> napi_value {
    let js = Js(env);
    let (a, ..) = cb_args::<1>(env, info);
    js.boolean(matches!(format_of(Path::new(&js.to_string(a[0]))), Format::Esm))
}

unsafe extern "C" fn native_is_volatile(env: napi_env, info: napi_callback_info) -> napi_value {
    let js = Js(env);
    let (a, ..) = cb_args::<1>(env, info);
    js.boolean(is_volatile(Path::new(&js.to_string(a[0]))))
}

/// `setDevBootComplete(done)`: stops pumping the loop during URL imports.
unsafe extern "C" fn native_set_boot_complete(env: napi_env, info: napi_callback_info) -> napi_value {
    let js = Js(env);
    let (a, ..) = cb_args::<1>(env, info);
    DEV_BOOT_COMPLETE.store(js.bool_of(a[0]), Ordering::Relaxed);
    null_mut()
}

/// `configureLoader(json)`: import map, volatile patterns, URL canonicalization.
unsafe extern "C" fn native_configure(env: napi_env, info: napi_callback_info) -> napi_value {
    let js = Js(env);
    let (a, ..) = cb_args::<1>(env, info);
    match serde_json::from_str(&js.to_string(a[0])) {
        Ok(config) => configure_loader(&config),
        Err(e) => js.throw(&format!("configureLoader: {e}")),
    }
    null_mut()
}

/// Drops a CommonJS module from the require cache.
unsafe extern "C" fn native_forget(env: napi_env, info: napi_callback_info) -> napi_value {
    let st = state(env);
    let (a, ..) = cb_args::<1>(env, info);
    let key = PathBuf::from(st.js().to_string(a[0]));
    if let Some(r) = st.modules.borrow_mut().remove(&key) {
        st.js().delete_ref(r);
    }
    null_mut()
}

/// Keys of the loaded CommonJS modules.
unsafe extern "C" fn native_cjs_keys(env: napi_env, _info: napi_callback_info) -> napi_value {
    let st = state(env);
    let js = st.js();
    let keys: Vec<napi_value> = st
        .modules
        .borrow()
        .keys()
        .map(|k| js.string(&k.to_string_lossy()))
        .collect();
    js.array(&keys)
}

/// `createRequire(fileOrUrl)`: `require` relative to that module.
unsafe extern "C" fn native_create_require(env: napi_env, info: napi_callback_info) -> napi_value {
    let js = Js(env);
    let (a, ..) = cb_args::<2>(env, info);
    let spec = js.to_string(a[0]);
    let file = match app_url_to_path(&spec) {
        Some(path) => path,
        None if spec.starts_with("file:") => file_url_to_path(&spec),
        None => PathBuf::from(&spec),
    };
    let pump = (js.type_of(a[1]) == 6).then(|| Pump {
        deadline_seconds: js.get(a[1], "deadlineSeconds").ok().and_then(|v| js.f64_of(v).ok()).unwrap_or(60.0),
        return_pending: js.get(a[1], "returnPending").is_ok_and(|v| js.bool_of(v)),
    });
    crate::modules::require_function_with(js, &require_dir(&file, &spec), pump)
}

/// The runner's built-in module, undefined when there's none.
unsafe extern "C" fn native_builtin(env: napi_env, info: napi_callback_info) -> napi_value {
    let js = Js(env);
    let (a, ..) = cb_args::<1>(env, info);
    crate::modules::builtin(js, &js.to_string(a[0])).unwrap_or_else(|| js.undefined())
}

/// `ns:module`'s primitives, from the runner.
pub fn dev_host(st: &State) -> Load<napi_value> {
    let js = st.js();
    js.get(runner(st)?, "dev").map_err(|_| None)
}

/// Reports an error from a module graph as uncaught.
unsafe extern "C" fn native_report(env: napi_env, info: napi_callback_info) -> napi_value {
    let st = state(env);
    let (a, ..) = cb_args::<1>(env, info);
    napi_throw(env, a[0]);
    crate::event_loop::report_pending(st);
    null_mut()
}

fn runner(st: &State) -> Load<napi_value> {
    let js = st.js();
    let r = RUNNER.with(Cell::get);
    if !r.is_null() {
        return Ok(js.deref(r));
    }
    let init = crate::run_script(js, RUNNER_JS, "nativescript:module-runner").map_err(|_| None)?;
    let natives = js.object();
    type Cb = unsafe extern "C" fn(napi_env, napi_callback_info) -> napi_value;
    for (name, cb) in [
        ("load", native_load as Cb),
        ("resolve", native_resolve),
        ("fileUrl", native_file_url),
        ("report", native_report),
        ("keyOf", native_key_of),
        ("isVolatile", native_is_volatile),
        ("isEsm", native_is_esm),
        ("configure", native_configure),
        ("forget", native_forget),
        ("cjsKeys", native_cjs_keys),
        ("createRequire", native_create_require),
        ("setBootComplete", native_set_boot_complete),
        ("builtin", native_builtin),
    ] {
        js.set(natives, name, js.function(name, Some(cb), null_mut()));
    }
    let runner = js.call(init, js.undefined(), &[natives]).map_err(|_| None)?;
    RUNNER.with(|c| c.set(js.reference(runner, 1)));
    Ok(runner)
}

/// Runs the entry module; errors are reported as uncaught when the graph settles.
pub fn run_entry(st: &State, path: &Path) -> Load<()> {
    let js = st.js();
    let runner = runner(st)?;
    let run = js.get(runner, "runEntry").map_err(|_| None)?;
    js.call(run, runner, &[js.string(&path.to_string_lossy())])
        .map_err(|_| None)?;
    Ok(())
}

/// `require()` of an ES module: evaluates it now, draining jobs, unless it
/// awaits something outside the graph.
pub fn require(st: &State, path: &Path, pump: Option<Pump>) -> Load<napi_value> {
    let js = st.js();
    let runner = runner(st)?;
    let import = js.get(runner, "requireModule").map_err(|_| None)?;
    let key = js.string(&path.to_string_lossy());
    let record = js
        .call(import, runner, &[key, js.boolean(pump.is_none())])
        .map_err(|_| None)?;
    if js.type_of(record) == NULL {
        return Err(Some(tla_refusal(path)));
    }
    let state_of = |r| js.get(r, "state").map(|s| js.to_string(s)).unwrap_or_default();
    if state_of(record) == "pending" {
        unsafe { js_execute_pending_jobs(js.0) };
    }
    if let (Some(pump), "pending") = (pump, state_of(record).as_str()) {
        use nativescript_core::glib::{g_main_context_iteration, gpointer};
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs_f64(pump.deadline_seconds);
        while state_of(record) == "pending" && std::time::Instant::now() < deadline {
            if unsafe { g_main_context_iteration(st.main_context.context as gpointer, 0) } == 0 {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            unsafe { js_execute_pending_jobs(js.0) };
        }
        if state_of(record) == "pending" {
            if pump.return_pending {
                return js.get(record, "exports").map_err(|_| None);
            }
            // a later import() must not find the half-evaluated module
            let evict = js.get(runner, "evict").map_err(|_| None)?;
            js.call(evict, runner, &[key]).map_err(|_| None)?;
            return Err(Some(format!(
                "createPumpingRequire: module graph '{}' did not settle within {} s",
                path.display(),
                pump.deadline_seconds
            )));
        }
    }
    match state_of(record).as_str() {
        "evaluated" => js.get(record, "exports").map_err(|_| None),
        "failed" => {
            let e = js.get(record, "error").map_err(|_| None)?;
            unsafe { napi_throw(js.0, e) };
            Err(None)
        }
        // already evaluating through import()
        _ => Err(Some(tla_refusal(path))),
    }
}

fn tla_refusal(path: &Path) -> String {
    format!(
        "require() cannot load ES module '{}': the module graph contains top-level await. Use import() or createPumpingRequire from ns:module instead.",
        path.display()
    )
}

/// `import(spec)` for code in the CommonJS module `path`.
pub fn importer(st: &State, path: &Path) -> Load<napi_value> {
    let js = st.js();
    let runner = runner(st)?;
    let importer = js.get(runner, "importer").map_err(|_| None)?;
    js.call(importer, runner, &[js.string(&path.to_string_lossy())])
        .map_err(|_| None)
}

/// CommonJS source with its `import()` calls renamed to [`CJS_IMPORT`], if it has any.
pub fn rewrite_dynamic_imports(source: &str) -> Option<String> {
    use oxc::allocator::Allocator;
    use oxc::ast::ast::ImportExpression;
    use oxc::ast_visit::{walk, Visit};
    use oxc::parser::Parser;
    use oxc::span::SourceType;

    // cheap check first: `import` followed by `(`
    let mut maybe = false;
    let mut rest = source;
    while let Some(i) = rest.find("import") {
        rest = &rest[i + 6..];
        if rest.trim_start().starts_with('(') {
            maybe = true;
            break;
        }
    }
    if !maybe {
        return None;
    }
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::cjs()).parse();
    // a syntax error is the engine's to report
    if !parsed.diagnostics.is_empty() {
        return None;
    }
    struct Calls(Vec<usize>);
    impl<'a> Visit<'a> for Calls {
        fn visit_import_expression(&mut self, it: &ImportExpression<'a>) {
            self.0.push(it.span.start as usize);
            walk::walk_import_expression(self, it);
        }
    }
    let mut calls = Calls(Vec::new());
    calls.visit_program(&parsed.program);
    if calls.0.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(source.len());
    let mut at = 0;
    for start in calls.0 {
        out.push_str(&source[at..start]);
        out.push_str(CJS_IMPORT);
        at = start + "import".len();
    }
    out.push_str(&source[at..]);
    Some(out)
}

/// The module runner, evaluated as a classic script on every engine (ES5-ish
/// syntax, nothing the transform would have to lower).
const RUNNER_JS: &str = r#"(function (natives) {
  'use strict';
  var load = natives.load, resolve = natives.resolve, fileUrl = natives.fileUrl, report = natives.report;
  function isBuiltin(key) { return key.slice(0, 3) === 'ns:' || key.slice(0, 5) === 'node:'; }
  // key -> { key, exports, promise, state, error, stack }; `stack` is the static
  // import chain a module was first reached through, which is how a cycle shows
  var registry = new Map();
  // ES modules loaded by a require()'s graph walk, not yet evaluated
  var preloaded = new Map();

  function namespace() {
    var ns = Object.create(null);
    Object.defineProperty(ns, Symbol.toStringTag, { value: 'Module' });
    return ns;
  }

  function importMeta(key) {
    var sep = key.lastIndexOf('/');
    return {
      url: fileUrl(key),
      filename: key,
      dirname: sep < 0 ? '' : key.slice(0, sep) || '/',
      resolve: function (spec) { return fileUrl(resolve(String(spec), key)); }
    };
  }

  function defineExport(exports, name, getter) {
    Object.defineProperty(exports, name, { enumerable: true, configurable: true, get: getter });
  }

  // `export * from`: every name but `default` and the module's own
  function exportAll(exports, source) {
    for (var name in source) {
      if (name !== 'default' && !(name in exports)) {
        defineExport(exports, name, (function (n) { return function () { return source[n]; }; })(name));
      }
    }
  }

  function settle(record, promise) {
    record.promise = promise.then(function () {
      record.state = 'evaluated';
      return record.exports;
    }, function (e) {
      fail(record, e);
      throw e;
    });
    // rejections surface through importers / the entry, not as unhandled
    record.promise.then(null, function () {});
  }

  function fail(record, e) {
    record.state = 'failed';
    record.error = e;
  }

  // Runs a generator body until it finishes (undefined) or yields an import still evaluating (a promise).
  function drive(body, value, threw) {
    for (;;) {
      var step = threw ? body.throw(value) : body.next(value);
      if (step.done) return undefined;
      value = step.value;
      threw = false;
      if (value && typeof value.then === 'function') {
        return value.then(function (v) { return drive(body, v, false); }, function (e) { return drive(body, e, true); });
      }
    }
  }

  // Loads and starts evaluating `key`. A load failure throws and registers nothing.
  function instantiate(key, parentStack) {
    var loaded;
    if (isBuiltin(key)) {
      var builtin = natives.builtin(key);
      if (builtin === undefined) throw new Error('No such built-in module: ' + key);
      loaded = { kind: 'cjs', value: builtin };
    } else if (preloaded.has(key)) {
      loaded = preloaded.get(key);
      preloaded.delete(key);
    } else {
      loaded = load(key);
    }
    var record = { key: key, exports: namespace(), promise: null, state: 'pending', error: undefined,
      stack: parentStack.concat([key]) };
    var exports = record.exports;
    if (loaded.kind !== 'esm') {
      var value = loaded.value;
      defineExport(exports, 'default', function () { return value; });
      if (loaded.kind === 'cjs' && value !== null && (typeof value === 'object' || typeof value === 'function')) {
        Object.keys(value).forEach(function (name) {
          if (name !== 'default') defineExport(exports, name, function () { return value[name]; });
        });
      }
      record.state = 'evaluated';
      record.promise = Promise.resolve(exports);
      registry.set(key, record);
      return record;
    }
    registry.set(key, record);
    var body;
    try {
      body = loaded.fn.call(
        undefined,
        exports,
        importMeta(key),
        function (s) { return importFrom(s, record); },
        function (s) { return dynamicImport(s, key); },
        function (source) { exportAll(exports, source); },
        function (name, getter) { defineExport(exports, name, getter); }
      );
      if (loaded.generator) body = drive(body, undefined, false);
    } catch (e) {
      fail(record, e);
      record.promise = Promise.reject(e);
      record.promise.then(null, function () {});
      return record;
    }
    if (body === undefined) {
      record.state = 'evaluated';
      record.promise = Promise.resolve(exports);
    } else {
      settle(record, body);
    }
    return record;
  }

  // Static import from `importer`'s body.
  function importFrom(spec, importer) {
    var key = resolve(spec, importer.key);
    var record = registry.get(key);
    if (!record) record = instantiate(key, importer.stack);
    if (record.state === 'failed') throw record.error;
    // in a cycle, take the partial exports: their getters fill in once the body runs
    if (record.state === 'evaluated' || importer.stack.indexOf(key) >= 0) return record.exports;
    return record.promise;
  }

  // Whether evaluating `key` would reach top-level await, loading (not evaluating) its ES modules
  function graphIsAsync(key) {
    var seen = new Set();
    function visit(key) {
      if (seen.has(key) || registry.has(key) || isBuiltin(key) || !natives.isEsm(key)) return false;
      seen.add(key);
      var loaded = preloaded.get(key);
      if (!loaded) {
        loaded = load(key);
        preloaded.set(key, loaded);
      }
      if (loaded.tla) return true;
      for (var i = 0; i < loaded.deps.length; i++) {
        if (visit(resolve(loaded.deps[i], key))) return true;
      }
      return false;
    }
    return visit(key);
  }

  // `import()`: the namespace once the graph (with any top-level await) has evaluated
  function dynamicImport(spec, referrer) {
    try {
      var key = resolve(String(spec), referrer);
      var record = natives.isVolatile(key) ? null : registry.get(key);
      return (record || instantiate(key, [])).promise;
    } catch (e) {
      return Promise.reject(e);
    }
  }

  // ns:module's primitives (builtins.js validates and wraps them)
  var dev = {
    devConfigure: natives.configure,
    devInvalidate: function (urls) {
      urls.forEach(function (url) {
        var key = natives.keyOf(url);
        registry.delete(key);
        preloaded.delete(key);
        natives.forget(key);
      });
    },
    devLoaded: function () {
      var keys = [];
      registry.forEach(function (_, key) { if (!isBuiltin(key)) keys.push(key); });
      natives.cjsKeys().forEach(function (key) { if (!registry.has(key)) keys.push(key); });
      return keys.map(fileUrl);
    },
    devCreateRequire: natives.createRequire,
    devSetBootComplete: function (done) { natives.setBootComplete(!!done); }
  };

  return {
    dev: dev,
    importer: function (key) { return function (spec) { return dynamicImport(spec, key); }; },
    runEntry: function (key) {
      var promise;
      try {
        promise = (registry.get(key) || instantiate(key, [])).promise;
      } catch (e) {
        promise = Promise.reject(e);
      }
      return promise.then(null, function (e) { report(e); });
    },
    // null: the graph has top-level await and `refuseAsync` is set
    requireModule: function (key, refuseAsync) {
      var record = registry.get(key);
      if (record) return record;
      if (refuseAsync && graphIsAsync(key)) return null;
      return instantiate(key, []);
    },
    evict: function (key) {
      registry.delete(key);
    },
    importModule: dynamicImport
  };
})"#;

#[cfg(test)]
mod tests {
    use super::{rewrite_dynamic_imports, transform};

    #[test]
    fn top_level_await_keeps_the_async_wrapper() {
        let out = transform("import './dep.mjs';\nawait 0;", "/a.mjs").unwrap();
        assert!(out.tla && out.code.starts_with("(async function ("), "{}", out.code);
        for src in ["for await (const x of []) {}", "await using x = null;"] {
            assert!(transform(src, "/a.mjs").unwrap().tla, "{src}");
        }
        for src in ["async function f() { await 0; }", "const f = async () => { await 0; };", "class A { async m() { await 0; } }"] {
            let out = transform(src, "/a.mjs").unwrap();
            assert!(!out.tla && out.code.starts_with("(function* ("), "{src}");
        }
    }

    #[test]
    fn commonjs_import_calls_are_renamed_in_place() {
        let src = "const a = import('./a.mjs');\n// import('no')\nconst s = \"import('no')\";\nimport (`./${x}.mjs`);";
        let out = rewrite_dynamic_imports(src).unwrap();
        assert_eq!(
            out,
            "const a = __ns$i('./a.mjs');\n// import('no')\nconst s = \"import('no')\";\n__ns$i (`./${x}.mjs`);"
        );
        assert_eq!(out.len(), src.len(), "columns stay put");
        assert!(rewrite_dynamic_imports("const important = 1; importScripts();").is_none());
        assert!(rewrite_dynamic_imports("const s = 'import(x)';").is_none());
    }

    #[test]
    fn exports_are_getters_hoisted_above_imports() {
        let out = transform(
            "import d, { a } from './dep.mjs';\nexport let n = a;\nexport default d;\nexport * from './star.mjs';",
            "/app/main.mjs",
        )
        .unwrap();
        assert_eq!(out.deps, vec!["./dep.mjs".to_string(), "./star.mjs".to_string()]);
        let getter = out.code.find("Object.defineProperty(__vite_ssr_exports__, \"n\"").unwrap();
        let import = out.code.find("yield __vite_ssr_import__(\"./dep.mjs\"").unwrap();
        assert!(out.code.starts_with("(function* ("), "no top-level await: a generator");
        assert!(getter < import, "{}", out.code);
    }

    #[test]
    fn syntax_errors_name_the_module_and_location() {
        let err = transform("export const ok = 1;\nexport const = 2;", "/app/bad.mjs")
            .err()
            .unwrap();
        assert!(err.contains("(/app/bad.mjs:2:"), "{err}");
    }
}
