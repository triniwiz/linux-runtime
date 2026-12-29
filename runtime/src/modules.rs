//! ES modules and CommonJS.

use crate::state::{state, State};
use crate::{throw_error, throw_type_error};
use nativescript_core::platform::LAZY_MODULE_PREFIX;
use nativescript_core::resolve::*;
use std::collections::HashMap;

fn source<'s>(scope: &mut v8::PinScope<'s, '_>, path: &Path) -> Load<v8::Local<'s, v8::String>> {
    if is_url(path) {
        let main_loop = crate::event_loop::current().map(|st| st.main_loop.clone());
        let text = nativescript_core::net::fetch_text(main_loop.as_ref(), &path.to_string_lossy()).map(strip_shebang)?;
        return v8::String::new(scope, &text).ok_or(Some("module too large".to_string()));
    }
    crate::app_bundle::source_string(scope, path).map_err(Some)
}
use std::path::{Path, PathBuf};

#[derive(Default)]
pub struct ModuleMap {
    esm: HashMap<PathBuf, v8::Global<v8::Module>>,
    /// module identity hash -> path
    paths: HashMap<i32, PathBuf>,
    resolutions: HashMap<(i32, String), PathBuf>,
    synthetic_exports: HashMap<i32, Vec<(String, v8::Global<v8::Value>)>>,
    /// CommonJS `module` objects
    cjs: HashMap<PathBuf, v8::Global<v8::Object>>,
    /// `ns:module`, `node:module`
    builtin: HashMap<String, v8::Global<v8::Object>>,
    /// builtins made on first use (`ns:inspector`)
    builtin_loaders: HashMap<String, v8::Global<v8::Function>>,
    native_namespace: Option<v8::Global<v8::ObjectTemplate>>,
}

fn str<'s>(scope: &mut v8::PinScope<'s, '_>, s: &str) -> v8::Local<'s, v8::String> {
    v8::String::new(scope, s).unwrap()
}

/// `Err(None)` means a JS exception is pending.
type Load<T> = Result<T, Option<String>>;

fn origin<'s>(scope: &mut v8::PinScope<'s, '_>, path: &Path, module: bool) -> v8::ScriptOrigin<'s> {
    let name = str(scope, &path.to_string_lossy());
    v8::ScriptOrigin::new(
        scope,
        name.into(),
        0,
        0,
        false,
        0,
        None,
        false,
        false,
        module,
        None,
    )
}

/// Loads (but doesn't evaluate) the module graph rooted at `path`.
pub fn load<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    path: &Path,
) -> Load<v8::Local<'s, v8::Module>> {
    if !is_volatile(path) {
        if let Some(m) = st.modules.borrow().esm.get(path) {
            return Ok(v8::Local::new(scope, m));
        }
    }
    let mut kits = Vec::new();
    let module = if is_kit(&path.to_string_lossy()) {
        let exports = builtin(scope, st, path)?;
        let undefined = v8::undefined(scope).into();
        let names = own_keys(scope, exports);
        synthetic(scope, st, path, names.into_iter().map(|n| (n, undefined)).collect())
    } else if is_builtin(path) {
        let exports = builtin(scope, st, path)?;
        let mut pairs = vec![("default".to_owned(), exports.into())];
        if let Some(keys) = exports.get_own_property_names(scope, Default::default()) {
            for i in 0..keys.length() {
                let k = keys.get_index(scope, i).unwrap();
                let v = exports.get(scope, k).ok_or(None)?;
                match k.to_rust_string_lossy(scope) {
                    name if name == "default" => pairs[0].1 = v,
                    name => pairs.push((name, v)),
                }
            }
        }
        synthetic(scope, st, path, pairs)
    } else {
        match format_of(path) {
            Format::Esm => {
                let source = source(scope, path)?;
                if st.modules.borrow().builtin_loaders.contains_key(SYSTEM_LOADER) {
                    kits = kit_imports(&source.to_rust_string_lossy(scope));
                }
                let origin = origin(scope, path, true);
                let mut source = v8::script_compiler::Source::new(source, Some(&origin));
                v8::script_compiler::compile_module(scope, &mut source).ok_or(None)?
            }
            Format::Json => {
                let text = source(scope, path)?;
                let value = v8::json::parse(scope, text).ok_or(None)?;
                synthetic(scope, st, path, vec![("default".into(), value)])
            }
            Format::CommonJs => {
                let exports = require_cjs(scope, st, path)?;
                let mut pairs = vec![("default".to_owned(), exports)];
                if let Some(obj) = exports.to_object(scope).filter(|_| exports.is_object()) {
                    if let Some(keys) = obj.get_own_property_names(scope, Default::default()) {
                        for i in 0..keys.length() {
                            let k = keys.get_index(scope, i).unwrap();
                            let name = k.to_rust_string_lossy(scope);
                            if name != "default" {
                                let v = obj.get(scope, k).unwrap();
                                pairs.push((name, v));
                            }
                        }
                    }
                }
                synthetic(scope, st, path, pairs)
            }
            Format::Addon => return Err(Some("native addons can't be imported yet".into())),
        }
    };
    let hash = module.get_identity_hash().get();
    {
        let mut map = st.modules.borrow_mut();
        map.esm
            .insert(path.to_path_buf(), v8::Global::new(scope, module));
        map.paths.insert(hash, path.to_path_buf());
    }
    let requests = module.get_module_requests();
    let base = dir_of(path);
    for i in 0..requests.length() {
        let request = requests.get(scope, i).unwrap();
        let request = v8::Local::<v8::ModuleRequest>::try_from(request)
            .map_err(|_| Some("bad module request".to_string()))?;
        let spec = request.get_specifier().to_rust_string_lossy(scope);
        let resolved = resolve(&spec, &base, Kind::Import)?;
        load(scope, st, &resolved)?;
        for (_, names) in kits.iter().filter(|(kit, _)| *kit == spec) {
            bind_kit(scope, st, &resolved, names.as_deref())?;
        }
        st.modules
            .borrow_mut()
            .resolutions
            .insert((hash, spec), resolved);
    }
    Ok(module)
}

/// Name of the loader for the platform's modules.
const SYSTEM_LOADER: &str = "@";

/// Modules whose exports load only when imported (HarmonyOS's kits).
fn is_kit(name: &str) -> bool {
    LAZY_MODULE_PREFIX.is_some_and(|prefix| name.starts_with(prefix))
}

fn own_keys<'s>(scope: &mut v8::PinScope<'s, '_>, object: v8::Local<'s, v8::Object>) -> Vec<String> {
    let Some(keys) = object.get_own_property_names(scope, Default::default()) else { return Vec::new() };
    (0..keys.length()).filter_map(|i| Some(keys.get_index(scope, i)?.to_rust_string_lossy(scope))).collect()
}

/// The `@kit.*` modules `source` imports with the names it takes, None for all of them.
fn kit_imports(source: &str) -> Vec<(String, Option<Vec<String>>)> {
    let mut found = Vec::new();
    for (at, _) in source.match_indices("@kit.") {
        let Some(quote) = source[..at].chars().next_back().filter(|c| matches!(c, '"' | '\'')) else { continue };
        let Some(end) = source[at..].find(quote) else { continue };
        let Some(clause) = source[..at - 1].trim_end().strip_suffix("from") else { continue };
        let clause = clause.trim_end();
        let names = clause.strip_suffix('}').and_then(|c| c.rsplit_once('{')).map(|(_, names)| {
            names.split(',').filter_map(|n| n.split_whitespace().next()).map(str::to_owned).collect()
        });
        found.push((source[at..at + end].to_owned(), names));
    }
    found
}

/// Gives a kit's module the values of `names`: each loads a system module, so only those used.
fn bind_kit(scope: &mut v8::PinScope, st: &State, path: &Path, names: Option<&[String]>) -> Load<()> {
    let exports = builtin(scope, st, path)?;
    let module = st.modules.borrow().esm.get(path).cloned().ok_or(None)?;
    let module = v8::Local::new(scope, module);
    let hash = module.get_identity_hash().get();
    let all = own_keys(scope, exports);
    for name in all.iter().filter(|n| names.is_none_or(|names| names.contains(n))) {
        let key = str(scope, name);
        let value = exports.get(scope, key.into()).ok_or(None)?;
        let mut map = st.modules.borrow_mut();
        match map.synthetic_exports.get_mut(&hash) {
            // not evaluated yet
            Some(pending) => {
                if let Some(entry) = pending.iter_mut().find(|(n, _)| n == name) {
                    entry.1 = v8::Global::new(scope, value);
                }
            }
            None => {
                drop(map);
                module.set_synthetic_module_export(scope, key, value).ok_or(None)?;
            }
        }
    }
    Ok(())
}

fn synthetic<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    path: &Path,
    exports: Vec<(String, v8::Local<'s, v8::Value>)>,
) -> v8::Local<'s, v8::Module> {
    let names: Vec<_> = exports.iter().map(|(n, _)| str(scope, n)).collect();
    let name = str(scope, &path.to_string_lossy());
    let module = v8::Module::create_synthetic_module(scope, name, &names, synthetic_steps);
    let values = exports
        .into_iter()
        .map(|(n, v)| (n, v8::Global::new(scope, v)))
        .collect();
    st.modules
        .borrow_mut()
        .synthetic_exports
        .insert(module.get_identity_hash().get(), values);
    module
}

fn synthetic_steps<'s>(
    context: v8::Local<'s, v8::Context>,
    module: v8::Local<'s, v8::Module>,
) -> Option<v8::Local<'s, v8::Value>> {
    v8::callback_scope!(unsafe scope, context);
    let st = state(scope);
    let exports = st
        .modules
        .borrow_mut()
        .synthetic_exports
        .remove(&module.get_identity_hash().get())?;
    for (name, value) in exports {
        let name = str(scope, &name);
        let value = v8::Local::new(scope, &value);
        module.set_synthetic_module_export(scope, name, value)?;
    }
    // V8 checks the steps return a promise
    let resolver = v8::PromiseResolver::new(scope)?;
    let undefined = v8::undefined(scope);
    resolver.resolve(scope, undefined.into())?;
    Some(resolver.get_promise(scope).into())
}

fn resolve_callback<'s>(
    context: v8::Local<'s, v8::Context>,
    specifier: v8::Local<'s, v8::String>,
    _attributes: v8::Local<'s, v8::FixedArray>,
    referrer: v8::Local<'s, v8::Module>,
) -> Option<v8::Local<'s, v8::Module>> {
    v8::callback_scope!(unsafe scope, context);
    let st = state(scope);
    let spec = specifier.to_rust_string_lossy(scope);
    let key = (referrer.get_identity_hash().get(), spec);
    let map = st.modules.borrow();
    let found = map
        .resolutions
        .get(&key)
        .and_then(|p| map.esm.get(p))
        .map(|m| v8::Local::new(scope, m));
    if found.is_none() {
        drop(map);
        throw_error(scope, &format!("Cannot resolve '{}'", key.1));
    }
    found
}

/// Loads, links and evaluates; returns the evaluation promise.
pub fn evaluate<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    path: &Path,
) -> Load<(v8::Local<'s, v8::Module>, v8::Local<'s, v8::Value>)> {
    let module = instantiate(scope, st, path)?;
    let result = module.evaluate(scope).ok_or(None)?;
    Ok((module, result))
}

fn instantiate<'s>(scope: &mut v8::PinScope<'s, '_>, st: &State, path: &Path) -> Load<v8::Local<'s, v8::Module>> {
    let module = load(scope, st, path)?;
    if module.get_status() == v8::ModuleStatus::Uninstantiated {
        module
            .instantiate_module(scope, resolve_callback)
            .ok_or(None)?;
    }
    Ok(module)
}

/// Runs `path` as the main ES module.
pub fn run_main<'s>(scope: &mut v8::PinScope<'s, '_>, st: &State, path: &Path) -> Load<()> {
    let (_, result) = evaluate(scope, st, path)?;
    if let Ok(promise) = v8::Local::<v8::Promise>::try_from(result) {
        if promise.state() == v8::PromiseState::Rejected {
            promise.mark_as_handled();
            let e = promise.result(scope);
            scope.throw_exception(e);
            return Err(None);
        }
    }
    Ok(())
}

pub fn dynamic_import<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    _options: v8::Local<'s, v8::Data>,
    resource: v8::Local<'s, v8::Value>,
    specifier: v8::Local<'s, v8::String>,
    _attributes: v8::Local<'s, v8::FixedArray>,
) -> Option<v8::Local<'s, v8::Promise>> {
    let resolver = v8::PromiseResolver::new(scope)?;
    let promise = resolver.get_promise(scope);
    let st = state(scope);
    let spec = specifier.to_rust_string_lossy(scope);
    let referrer = resource.to_rust_string_lossy(scope);
    let referrer = if referrer.starts_with("http") {
        PathBuf::from(referrer)
    } else {
        file_url_to_path(&referrer)
    };
    let base = if referrer.is_absolute() || is_url(&referrer) {
        dir_of(&referrer)
    } else {
        PathBuf::new()
    };

    v8::tc_scope!(let tc, scope);
    let outcome = resolve(&spec, &base, Kind::Import)
        .map_err(Some)
        .and_then(|path| {
            if is_kit(&path.to_string_lossy()) {
                load(tc, &st, &path)?;
                bind_kit(tc, &st, &path, None)?;
            }
            evaluate(tc, &st, &path)
        });
    match outcome {
        Ok((module, result)) => {
            let namespace = module.get_module_namespace();
            match v8::Local::<v8::Promise>::try_from(result) {
                Ok(p) if p.state() == v8::PromiseState::Rejected => {
                    // the import() promise carries the rejection
                    p.mark_as_handled();
                    let e = p.result(tc);
                    resolver.reject(tc, e);
                }
                Ok(p) if p.state() == v8::PromiseState::Pending => {
                    // top-level await: resolve with the namespace once evaluated
                    let then = v8::Function::builder(
                        |_: &mut v8::PinScope,
                         args: v8::FunctionCallbackArguments,
                         mut rv: v8::ReturnValue| rv.set(args.data()),
                    )
                    .data(namespace)
                    .build(tc)?;
                    let chained = p.then(tc, then)?;
                    resolver.resolve(tc, chained.into());
                }
                _ => {
                    resolver.resolve(tc, namespace);
                }
            }
        }
        Err(message) => {
            let error = match (tc.exception(), message) {
                (Some(e), _) => e,
                (None, Some(m)) => {
                    let m = str(tc, &m);
                    v8::Exception::error(tc, m)
                }
                (None, None) => v8::undefined(tc).into(),
            };
            tc.reset();
            resolver.reject(tc, error);
        }
    }
    Some(promise)
}

pub unsafe extern "C" fn import_meta(
    context: v8::Local<v8::Context>,
    module: v8::Local<v8::Module>,
    meta: v8::Local<v8::Object>,
) {
    v8::callback_scope!(unsafe scope, context);
    let st = state(scope);
    let Some(path) = st
        .modules
        .borrow()
        .paths
        .get(&module.get_identity_hash().get())
        .cloned()
    else {
        return;
    };
    let dir = dir_of(&path);
    let url = if is_url(&path) {
        path.to_string_lossy().into_owned()
    } else {
        path_to_file_url(&path)
    };
    for (k, v) in [
        ("url", url),
        ("filename", path.to_string_lossy().into_owned()),
        ("dirname", dir.to_string_lossy().into_owned()),
    ] {
        let k = str(scope, k);
        let v = str(scope, &v);
        meta.set(scope, k.into(), v.into());
    }
    let data = str(scope, &dir.to_string_lossy());
    if let Some(f) = v8::Function::builder(meta_resolve)
        .data(data.into())
        .build(scope)
    {
        let k = str(scope, "resolve");
        meta.set(scope, k.into(), f.into());
    }
}

fn meta_resolve<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    args: v8::FunctionCallbackArguments<'s>,
    mut rv: v8::ReturnValue<'s, v8::Value>,
) {
    let base = PathBuf::from(args.data().to_rust_string_lossy(scope));
    let spec = args.get(0).to_rust_string_lossy(scope);
    match resolve(&spec, &base, Kind::Import) {
        Ok(p) => rv.set(str(scope, &path_to_file_url(&p)).into()),
        Err(e) => throw_error(scope, &e),
    }
}

/// `module.exports` of the CommonJS module at `path`, loading it once.
pub fn require_cjs<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    path: &Path,
) -> Load<v8::Local<'s, v8::Value>> {
    let key = str(scope, "exports");
    if let Some(module) = st.modules.borrow().cjs.get(path) {
        let module = v8::Local::new(scope, module);
        return Ok(module.get(scope, key.into()).unwrap());
    }
    let module = v8::Object::new(scope);
    let exports = v8::Object::new(scope);
    module.set(scope, key.into(), exports.into());
    let filename = str(scope, &path.to_string_lossy());
    let dirname = str(scope, &dir_of(path).to_string_lossy());
    for (k, v) in [("id", filename), ("filename", filename), ("path", dirname)] {
        let k = str(scope, k);
        module.set(scope, k.into(), v.into());
    }
    // cached before running so cycles see the partial exports
    st.modules
        .borrow_mut()
        .cjs
        .insert(path.to_path_buf(), v8::Global::new(scope, module));

    let outcome = (|| -> Load<()> {
        let source = source(scope, path)?;
        let origin = origin(scope, path, false);
        let mut source = v8::script_compiler::Source::new(source, Some(&origin));
        let params =
            ["exports", "require", "module", "__filename", "__dirname"].map(|p| str(scope, p));
        let function = v8::script_compiler::compile_function(
            scope,
            &mut source,
            &params,
            &[],
            v8::script_compiler::CompileOptions::NoCompileOptions,
            v8::script_compiler::NoCacheReason::NoReason,
        )
        .ok_or(None)?;
        let require = require_function(scope, &dir_of(path)).ok_or(None)?;
        function
            .call(
                scope,
                exports.into(),
                &[
                    exports.into(),
                    require.into(),
                    module.into(),
                    filename.into(),
                    dirname.into(),
                ],
            )
            .ok_or(None)?;
        Ok(())
    })();
    if outcome.is_err() {
        st.modules.borrow_mut().cjs.remove(path);
    }
    outcome?;
    let k = str(scope, "loaded");
    let t = v8::Boolean::new(scope, true);
    module.set(scope, k.into(), t.into());
    Ok(module.get(scope, key.into()).unwrap())
}

/// Builtin module object (`ns:module`, `node:module`).
fn builtin<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    path: &Path,
) -> Load<v8::Local<'s, v8::Object>> {
    let name = path.to_string_lossy();
    if let Some(o) = st.modules.borrow().builtin.get(name.as_ref()) {
        return Ok(v8::Local::new(scope, o));
    }
    let missing = || Some(format!("No such built-in module: {name}"));
    let loader = st.modules.borrow_mut().builtin_loaders.remove(name.as_ref());
    if let Some(loader) = loader {
        let f = v8::Local::new(scope, &loader);
        let recv = v8::undefined(scope).into();
        let Some(exports) = f.call(scope, recv, &[]).and_then(|e| v8::Local::<v8::Object>::try_from(e).ok()) else {
            st.modules.borrow_mut().builtin_loaders.insert(name.into_owned(), loader);
            return Err(None);
        };
        let global = v8::Global::new(scope, exports);
        st.modules.borrow_mut().builtin.insert(name.into_owned(), global);
        return Ok(exports);
    }
    if is_system_module(&name) {
        let loader = st.modules.borrow().builtin_loaders.get(SYSTEM_LOADER).cloned().ok_or_else(missing)?;
        let loader = v8::Local::new(scope, loader);
        let recv = v8::undefined(scope).into();
        let specifier = str(scope, &name);
        let exports = loader.call(scope, recv, &[specifier.into()]).ok_or(None)?;
        let exports = v8::Local::<v8::Object>::try_from(exports).map_err(|_| missing())?;
        let global = v8::Global::new(scope, exports);
        st.modules.borrow_mut().builtin.insert(name.into_owned(), global);
        return Ok(exports);
    }
    if !name.starts_with("ns:native/") {
        return Err(missing());
    }
    let global = scope.get_current_context().global(scope);
    let key = str(scope, "__nsNativeNamespace");
    let resolver = global
        .get(scope, key.into())
        .and_then(|v| v8::Local::<v8::Function>::try_from(v).ok())
        .ok_or_else(missing)?;
    let specifier = str(scope, &name);
    let recv = v8::undefined(scope).into();
    let ns = resolver.call(scope, recv, &[specifier.into()]).ok_or(None)?;
    v8::Local::<v8::Object>::try_from(ns).map_err(|_| missing())
}

/// The global `key` when the metadata module in `holder`'s internal field declares it.
fn namespace_member<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    holder: v8::Local<'s, v8::Object>,
    key: v8::Local<'s, v8::Name>,
) -> Option<v8::Local<'s, v8::Value>> {
    use nativescript_metadata::MetaKind;
    let module = holder.get_internal_field(scope, 0).and_then(|d| v8::Local::<v8::String>::try_from(d).ok())?;
    let name = key.to_rust_string_lossy(scope);
    let meta = st.meta.find_global(&name)?;
    if matches!(meta.kind(), MetaKind::Interface | MetaKind::Protocol | MetaKind::Undefined)
        || meta.module().name() != module.to_rust_string_lossy(scope)
    {
        return None;
    }
    let global = scope.get_current_context().global(scope);
    global.get(scope, key.into()).filter(|v| !v.is_undefined())
}

fn member_attributes() -> v8::PropertyAttribute {
    v8::PropertyAttribute::READ_ONLY | v8::PropertyAttribute::DONT_ENUM | v8::PropertyAttribute::DONT_DELETE
}

/// Binds a member as the read-only own property later reads find without the interceptor.
fn bind_member<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    holder: v8::Local<'s, v8::Object>,
    key: v8::Local<'s, v8::Name>,
) -> Option<v8::Local<'s, v8::Value>> {
    let value = namespace_member(scope, st, holder, key)?;
    st.memoizing.set(true);
    holder.define_own_property(scope, key, value, member_attributes());
    st.memoizing.set(false);
    Some(value)
}

fn reject_write<'s>(scope: &mut v8::PinScope<'s, '_>, args: &v8::PropertyCallbackArguments<'s>, rv: &mut v8::ReturnValue<'_, v8::Boolean>) -> v8::Intercepted {
    rv.set_bool(false);
    if args.should_throw_on_error() {
        throw_type_error(scope, "ns:native namespaces are read-only");
    }
    v8::Intercepted::kYes
}

fn namespace_get<'s>(scope: &mut v8::PinScope<'s, '_>, key: v8::Local<'s, v8::Name>, args: v8::PropertyCallbackArguments<'s>, mut rv: v8::ReturnValue<'_, v8::Value>) -> v8::Intercepted {
    let st = state(scope);
    if st.memoizing.get() {
        return v8::Intercepted::kNo;
    }
    match bind_member(scope, &st, args.holder(), key) {
        Some(v) => {
            rv.set(v);
            v8::Intercepted::kYes
        }
        None => v8::Intercepted::kNo,
    }
}

fn namespace_query<'s>(scope: &mut v8::PinScope<'s, '_>, key: v8::Local<'s, v8::Name>, args: v8::PropertyCallbackArguments<'s>, mut rv: v8::ReturnValue<'_, v8::Integer>) -> v8::Intercepted {
    let st = state(scope);
    if st.memoizing.get() || namespace_member(scope, &st, args.holder(), key).is_none() {
        return v8::Intercepted::kNo;
    }
    rv.set_int32(member_attributes().as_u32() as i32);
    v8::Intercepted::kYes
}

fn namespace_descriptor<'s>(scope: &mut v8::PinScope<'s, '_>, key: v8::Local<'s, v8::Name>, args: v8::PropertyCallbackArguments<'s>, mut rv: v8::ReturnValue<'_, v8::Value>) -> v8::Intercepted {
    let st = state(scope);
    if st.memoizing.get() {
        return v8::Intercepted::kNo;
    }
    let Some(value) = bind_member(scope, &st, args.holder(), key) else {
        return v8::Intercepted::kNo;
    };
    let descriptor = v8::Object::new(scope);
    let no: v8::Local<v8::Value> = v8::Boolean::new(scope, false).into();
    for (k, v) in [("value", value), ("writable", no), ("enumerable", no), ("configurable", no)] {
        let k = str(scope, k);
        descriptor.create_data_property(scope, k.into(), v);
    }
    rv.set(descriptor.into());
    v8::Intercepted::kYes
}

fn namespace_set<'s>(scope: &mut v8::PinScope<'s, '_>, _key: v8::Local<'s, v8::Name>, _value: v8::Local<'s, v8::Value>, args: v8::PropertyCallbackArguments<'s>, mut rv: v8::ReturnValue<'_, v8::Boolean>) -> v8::Intercepted {
    if state(scope).memoizing.get() {
        return v8::Intercepted::kNo;
    }
    reject_write(scope, &args, &mut rv)
}

fn namespace_define<'s>(scope: &mut v8::PinScope<'s, '_>, _key: v8::Local<'s, v8::Name>, _desc: &v8::PropertyDescriptor, args: v8::PropertyCallbackArguments<'s>, mut rv: v8::ReturnValue<'_, v8::Boolean>) -> v8::Intercepted {
    if state(scope).memoizing.get() {
        return v8::Intercepted::kNo;
    }
    reject_write(scope, &args, &mut rv)
}

/// A member nothing has read yet is no own property, so V8 would report its deletion as done.
fn namespace_delete<'s>(scope: &mut v8::PinScope<'s, '_>, key: v8::Local<'s, v8::Name>, args: v8::PropertyCallbackArguments<'s>, mut rv: v8::ReturnValue<'_, v8::Boolean>) -> v8::Intercepted {
    let st = state(scope);
    if namespace_member(scope, &st, args.holder(), key).is_none() {
        return v8::Intercepted::kNo;
    }
    reject_write(scope, &args, &mut rv)
}

fn namespace_set_index<'s>(scope: &mut v8::PinScope<'s, '_>, _index: u32, _value: v8::Local<'s, v8::Value>, args: v8::PropertyCallbackArguments<'s>, mut rv: v8::ReturnValue<'_, v8::Boolean>) -> v8::Intercepted {
    reject_write(scope, &args, &mut rv)
}

fn namespace_define_index<'s>(scope: &mut v8::PinScope<'s, '_>, _index: u32, _desc: &v8::PropertyDescriptor, args: v8::PropertyCallbackArguments<'s>, mut rv: v8::ReturnValue<'_, v8::Boolean>) -> v8::Intercepted {
    reject_write(scope, &args, &mut rv)
}

/// `ns:native` namespace objects (rfcs#58) without a Proxy: a non-masking interceptor binds each
/// member on first use, after which reads are plain own-property loads.
fn native_namespace_template<'s>(scope: &mut v8::PinScope<'s, '_>, st: &State) -> v8::Local<'s, v8::ObjectTemplate> {
    if let Some(t) = &st.modules.borrow().native_namespace {
        return v8::Local::new(scope, t);
    }
    let constructor = v8::FunctionTemplate::new(scope, |_: &mut v8::PinScope, _: v8::FunctionCallbackArguments, _: v8::ReturnValue| {});
    let template = constructor.instance_template(scope);
    template.set_internal_field_count(1);
    // NON_MASKING: the interceptor only answers for names the prototype chain lacks, so the
    // chain stays Object.prototype
    template.set_immutable_proto();
    template.set_named_property_handler(
        v8::NamedPropertyHandlerConfiguration::new()
            .getter(namespace_get)
            .query(namespace_query)
            .descriptor(namespace_descriptor)
            .setter(namespace_set)
            .definer(namespace_define)
            .deleter(namespace_delete)
            .flags(v8::PropertyHandlerFlags::NON_MASKING | v8::PropertyHandlerFlags::ONLY_INTERCEPT_STRINGS),
    );
    template.set_indexed_property_handler(
        v8::IndexedPropertyHandlerConfiguration::new().setter(namespace_set_index).definer(namespace_define_index),
    );
    // instances inherit the constructor's `prototype`, a fresh object whose properties would shadow
    // every member nothing has read yet
    let function = constructor.get_function(scope).expect("namespace constructor");
    let object_prototype = v8::Object::new(scope).get_prototype(scope).expect("Object.prototype");
    let key = str(scope, "prototype");
    function.set(scope, key.into(), object_prototype);
    st.modules.borrow_mut().native_namespace = Some(v8::Global::new(scope, template));
    template
}

/// nativeNamespace(module): an empty namespace object for the metadata module `module`, one that
/// exports nothing for null.
fn native_namespace<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let st = state(scope);
    let template = native_namespace_template(scope, &st);
    let Some(object) = template.new_instance(scope) else { return };
    let module = args.get(0);
    if module.is_string() {
        object.set_internal_field(0, module.into());
    }
    rv.set(object.into());
}

/// nativeModule(name): the metadata module that declares the global `name`, or undefined.
fn native_module<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    use nativescript_metadata::MetaKind;
    let name = args.get(0).to_rust_string_lossy(scope);
    let st = state(scope);
    let module = st
        .meta
        .find_global(&name)
        .filter(|m| !matches!(m.kind(), MetaKind::Interface | MetaKind::Protocol | MetaKind::Undefined))
        .map(|m| m.module().name().to_owned());
    if let Some(module) = module {
        rv.set(str(scope, &module).into());
    }
}

fn require_any<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    path: &Path,
) -> Load<v8::Local<'s, v8::Value>> {
    require_with(scope, st, path, None)
}

/// `createPumpingRequire` options, validated in JS.
#[derive(Clone, Copy)]
pub struct Pump {
    deadline_seconds: f64,
    return_pending: bool,
}

/// Runs the loop until `promise` settles; false when the deadline passed first.
fn pump_until_settled(scope: &mut v8::PinScope<'_, '_>, st: &State, promise: v8::Local<v8::Promise>, pump: Pump) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs_f64(pump.deadline_seconds);
    loop {
        scope.perform_microtask_checkpoint();
        if promise.state() != v8::PromiseState::Pending {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        if !st.main_loop.iterate(false) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

fn tla_refusal(path: &Path) -> String {
    format!(
        "require() cannot load ES module '{}': the module graph contains top-level await. Use import() or createPumpingRequire from ns:module instead.",
        path.display()
    )
}

fn require_with<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    st: &State,
    path: &Path,
    pump: Option<Pump>,
) -> Load<v8::Local<'s, v8::Value>> {
    if is_builtin(path) {
        return builtin(scope, st, path).map(Into::into);
    }
    match format_of(path) {
        Format::CommonJs => require_cjs(scope, st, path),
        Format::Json => {
            let text = source(scope, path)?;
            v8::json::parse(scope, text).ok_or(None)
        }
        // require(esm) refuses a graph with top-level await before evaluating it, unless the require pumps
        Format::Esm => {
            let module = instantiate(scope, st, path)?;
            let unevaluated = matches!(
                module.get_status(),
                v8::ModuleStatus::Instantiated | v8::ModuleStatus::Instantiating
            );
            if unevaluated && module.is_graph_async() {
                match pump {
                    None => return Err(Some(tla_refusal(path))),
                    Some(_) if scope.get_current_context().get_microtask_queue().is_some_and(|q| q.is_running_microtasks()) => {
                        return Err(Some(format!(
                            "createPumpingRequire cannot settle module graph '{}' from inside a microtask (after an await or inside a promise callback): the event loop cannot be pumped re-entrantly. Call it from a task context, or use import().",
                            path.display()
                        )));
                    }
                    Some(_) => {}
                }
            }
            let result = module.evaluate(scope).ok_or(None)?;
            if let Ok(p) = v8::Local::<v8::Promise>::try_from(result) {
                if let (Some(pump), v8::PromiseState::Pending) = (pump, p.state()) {
                    if !pump_until_settled(scope, st, p, pump) && !pump.return_pending {
                        // a later import() must not find the half-evaluated module
                        invalidate(st, path);
                        return Err(Some(format!(
                            "createPumpingRequire: module graph '{}' did not settle within {} s",
                            path.display(),
                            pump.deadline_seconds
                        )));
                    }
                }
                match p.state() {
                    v8::PromiseState::Rejected => {
                        p.mark_as_handled();
                        let e = p.result(scope);
                        scope.throw_exception(e);
                        return Err(None);
                    }
                    // already evaluating through import()
                    v8::PromiseState::Pending if pump.is_none() => return Err(Some(tla_refusal(path))),
                    _ => {}
                }
            }
            Ok(module.get_module_namespace())
        }
        Format::Addon => crate::napi::load_addon(scope, st, path),
    }
}

/// A require's data: its folder, or `[folder, deadlineSeconds, returnPending]` when it pumps.
fn require_data<'s>(scope: &mut v8::PinScope<'s, '_>, data: v8::Local<'s, v8::Value>) -> (PathBuf, Option<Pump>) {
    let Ok(list) = v8::Local::<v8::Array>::try_from(data) else {
        return (PathBuf::from(data.to_rust_string_lossy(scope)), None);
    };
    let item = |i| list.get_index(scope, i).unwrap();
    let (dir, deadline, pending) = (item(0), item(1), item(2));
    let pump = Pump {
        deadline_seconds: deadline.number_value(scope).unwrap_or(60.0),
        return_pending: pending.boolean_value(scope),
    };
    (PathBuf::from(dir.to_rust_string_lossy(scope)), Some(pump))
}

fn require_callback<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    args: v8::FunctionCallbackArguments<'s>,
    mut rv: v8::ReturnValue<'s, v8::Value>,
) {
    let st = state(scope);
    let (base, pump) = require_data(scope, args.data());
    if !args.get(0).is_string() {
        return throw_type_error(scope, "require() expects a string specifier");
    }
    let spec = args.get(0).to_rust_string_lossy(scope);
    let outcome = resolve(&spec, &base, Kind::Require)
        .map_err(Some)
        .and_then(|p| require_with(scope, &st, &p, pump));
    match outcome {
        Ok(v) => rv.set(v),
        Err(Some(e)) => throw_error(scope, &e),
        Err(None) => {}
    }
}

fn require_resolve<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    args: v8::FunctionCallbackArguments<'s>,
    mut rv: v8::ReturnValue<'s, v8::Value>,
) {
    let (base, _) = require_data(scope, args.data());
    let spec = args.get(0).to_rust_string_lossy(scope);
    match resolve(&spec, &base, Kind::Require) {
        Ok(p) => rv.set(str(scope, &p.to_string_lossy()).into()),
        Err(e) => throw_error(scope, &e),
    }
}

/// `require` resolving relative to `dir`.
pub fn require_function<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    dir: &Path,
) -> Option<v8::Local<'s, v8::Function>> {
    require_function_with(scope, dir, None)
}

fn require_function_with<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    dir: &Path,
    pump: Option<Pump>,
) -> Option<v8::Local<'s, v8::Function>> {
    let dir = str(scope, &dir.to_string_lossy());
    let data: v8::Local<v8::Value> = match pump {
        None => dir.into(),
        Some(p) => {
            let items = [
                dir.into(),
                v8::Number::new(scope, p.deadline_seconds).into(),
                v8::Boolean::new(scope, p.return_pending).into(),
            ];
            v8::Array::new_with_elements(scope, &items).into()
        }
    };
    let require = v8::Function::builder(require_callback)
        .data(data.into())
        .build(scope)?;
    let resolve = v8::Function::builder(require_resolve)
        .data(data.into())
        .build(scope)?;
    let key = str(scope, "resolve");
    require.set(scope, key.into(), resolve.into());
    Some(require)
}

/// Runs the entry file as an ES module or a CommonJS module.
pub fn run_entry<'s>(scope: &mut v8::PinScope<'s, '_>, st: &State, path: &Path) -> Load<()> {
    match format_of(path) {
        Format::Esm => run_main(scope, st, path),
        Format::CommonJs => require_cjs(scope, st, path).map(|_| ()),
        Format::Json | Format::Addon => Err(Some(format!("{} isn't a script", path.display()))),
    }
}

/// Drops `path` from the module caches so the next import/require reloads it.
pub fn invalidate(st: &State, path: &Path) {
    let mut map = st.modules.borrow_mut();
    if let Some(m) = map.esm.remove(path) {
        map.paths.retain(|_, p| p != path);
        drop(m);
    }
    map.cjs.remove(path);
    map.resolutions.retain(|_, p| p != path);
}

pub fn clear(st: &State) {
    let mut map = st.modules.borrow_mut();
    map.esm.clear();
    map.paths.clear();
    map.resolutions.clear();
    map.cjs.clear();
}

/// Files of every loaded module (for watchers).
pub fn loaded_files(st: &State) -> Vec<PathBuf> {
    let map = st.modules.borrow();
    map.esm
        .keys()
        .chain(map.cjs.keys())
        .filter(|p| !is_url(p))
        .cloned()
        .collect()
}

type Args<'s> = v8::FunctionCallbackArguments<'s>;
type Rv<'s> = v8::ReturnValue<'s, v8::Value>;

/// hmrResolve(specifier, parentPath?) -> absolute path
fn hmr_resolve<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let spec = args.get(0).to_rust_string_lossy(scope);
    let parent = if args.get(1).is_string() {
        args.get(1).to_rust_string_lossy(scope)
    } else {
        String::new()
    };
    let base = if parent.is_empty() {
        PathBuf::new()
    } else {
        dir_of(Path::new(&parent))
    };
    match resolve(&spec, &base, Kind::Import) {
        Ok(p) => rv.set(str(scope, &p.to_string_lossy()).into()),
        Err(e) => throw_error(scope, &e),
    }
}

fn hmr_invalidate<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, _rv: Rv<'s>) {
    let st = state(scope);
    let path = args.get(0).to_rust_string_lossy(scope);
    invalidate(&st, Path::new(&path));
}

fn hmr_clear<'s>(scope: &mut v8::PinScope<'s, '_>, _args: Args<'s>, _rv: Rv<'s>) {
    clear(&state(scope));
}

/// hmrLoad(path) -> exports / namespace, (re)loading after invalidation
fn hmr_load<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let st = state(scope);
    let path = PathBuf::from(args.get(0).to_rust_string_lossy(scope));
    match require_any(scope, &st, &path) {
        Ok(v) => rv.set(v),
        Err(Some(e)) => throw_error(scope, &e),
        Err(None) => {}
    }
}

fn read_text<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let path = args.get(0).to_rust_string_lossy(scope);
    match nativescript_core::resolve::read_text(Path::new(&path)) {
        Ok(text) => rv.set(str(scope, &text).into()),
        Err(e) => throw_error(scope, &e),
    }
}

/// copyFile(source, destination), creating the destination directory
fn copy_file<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, _rv: Rv<'s>) {
    let src = args.get(0).to_rust_string_lossy(scope);
    let dst = PathBuf::from(args.get(1).to_rust_string_lossy(scope));
    let result = dst
        .parent()
        .map(std::fs::create_dir_all)
        .unwrap_or(Ok(()))
        .map_err(|e| e.to_string())
        .and_then(|_| read_bytes(Path::new(&src)))
        .and_then(|bytes| std::fs::write(&dst, &*bytes).map_err(|e| e.to_string()));
    if let Err(e) = result {
        throw_error(scope, &format!("copy {src} -> {}: {e}", dst.display()));
    }
}

// ns:module: dev host API (see @nativescript/vite browser-runtime-contract.ts)

/// Path or registry key of a module URL (`file:` URLs become paths).
fn module_key(url: &str) -> PathBuf {
    if url.starts_with("file:") {
        file_url_to_path(url)
    } else {
        canonical(PathBuf::from(url))
    }
}

fn dev_configure<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, _rv: Rv<'s>) {
    let json = args.get(0).to_rust_string_lossy(scope);
    match serde_json::from_str(&json) {
        Ok(config) => configure_loader(&config),
        Err(e) => throw_error(scope, &format!("configureLoader: {e}")),
    }
}

fn dev_invalidate<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, _rv: Rv<'s>) {
    let st = state(scope);
    let Ok(urls) = v8::Local::<v8::Array>::try_from(args.get(0)) else {
        return;
    };
    for i in 0..urls.length() {
        let url = urls
            .get_index(scope, i)
            .unwrap()
            .to_rust_string_lossy(scope);
        invalidate(&st, &module_key(&url));
    }
}

fn dev_loaded<'s>(scope: &mut v8::PinScope<'s, '_>, _args: Args<'s>, mut rv: Rv<'s>) {
    let st = state(scope);
    let urls: Vec<String> = {
        let map = st.modules.borrow();
        map.esm
            .keys()
            .chain(map.cjs.keys())
            .filter(|p| !is_builtin(p))
            .map(|p| {
                if is_url(p) {
                    p.to_string_lossy().into_owned()
                } else {
                    path_to_file_url(p)
                }
            })
            .collect()
    };
    let items: Vec<v8::Local<v8::Value>> = urls.iter().map(|u| str(scope, u).into()).collect();
    rv.set(v8::Array::new_with_elements(scope, &items).into());
}

/// devCreateRequire(fileOrUrl, pump?): `require` relative to that module; `pump` is
/// `{ deadlineSeconds, returnPending }` for createPumpingRequire
fn dev_create_require<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, mut rv: Rv<'s>) {
    let spec = args.get(0).to_rust_string_lossy(scope);
    let file = app_url_to_path(&spec).unwrap_or_else(|| module_key(&spec));
    let pump = match v8::Local::<v8::Object>::try_from(args.get(1)) {
        Ok(o) => {
            let mut field = |name: &str| {
                let k = str(scope, name);
                o.get(scope, k.into()).unwrap()
            };
            let (deadline, pending) = (field("deadlineSeconds"), field("returnPending"));
            Some(Pump {
                deadline_seconds: deadline.number_value(scope).unwrap_or(60.0),
                return_pending: pending.boolean_value(scope),
            })
        }
        Err(_) => None,
    };
    if let Some(f) = require_function_with(scope, &require_dir(&file, &spec), pump) {
        rv.set(f.into());
    }
}

fn dev_set_boot_complete<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, _rv: Rv<'s>) {
    nativescript_core::net::set_dev_boot_complete(args.get(0).boolean_value(scope));
}

fn dev_set_builtin<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, _rv: Rv<'s>) {
    let name = args.get(0).to_rust_string_lossy(scope);
    if let Ok(o) = v8::Local::<v8::Object>::try_from(args.get(1)) {
        let o = v8::Global::new(scope, o);
        state(scope).modules.borrow_mut().builtin.insert(name, o);
    }
}

fn set_builtin_loader<'s>(scope: &mut v8::PinScope<'s, '_>, args: Args<'s>, _rv: Rv<'s>) {
    let name = args.get(0).to_rust_string_lossy(scope);
    if let Ok(f) = v8::Local::<v8::Function>::try_from(args.get(1)) {
        let f = v8::Global::new(scope, f);
        state(scope).modules.borrow_mut().builtin_loaders.insert(name, f);
    }
}

pub fn install_hmr<'s>(scope: &mut v8::PinScope<'s, '_>, natives: v8::Local<'s, v8::Object>) {
    macro_rules! set {
        ($name:literal, $f:expr) => {{
            let f = v8::Function::new(scope, $f).unwrap();
            let k = str(scope, $name);
            natives.set(scope, k.into(), f.into());
        }};
    }
    set!("hmrResolve", hmr_resolve);
    set!("hmrInvalidate", hmr_invalidate);
    set!("hmrClear", hmr_clear);
    set!("hmrLoad", hmr_load);
    set!("readText", read_text);
    set!("copyFile", copy_file);
    set!("devConfigure", dev_configure);
    set!("devInvalidate", dev_invalidate);
    set!("devLoaded", dev_loaded);
    set!("devCreateRequire", dev_create_require);
    set!("setBuiltin", dev_set_builtin);
    set!("setBuiltinLoader", set_builtin_loader);
    set!("nativeModule", native_module);
    set!("nativeNamespace", native_namespace);
    set!("devSetBootComplete", dev_set_boot_complete);
}

#[cfg(test)]
mod tests {
    use super::kit_imports;

    #[test]
    fn kit_imports_names_what_is_used() {
        let found = kit_imports(
            r#"import { window, display as d } from '@kit.ArkUI';
               import{hilog}from"@kit.PerformanceAnalysisKit";
               import * as all from '@kit.ArkTS';
               const x = require('@kit.AudioKit');"#,
        );
        let names = |n: &[&str]| Some(n.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(
            found,
            [
                ("@kit.ArkUI".to_owned(), names(&["window", "display"])),
                ("@kit.PerformanceAnalysisKit".to_owned(), names(&["hilog"])),
                ("@kit.ArkTS".to_owned(), None),
            ]
        );
    }
}
