//! Module resolution (Node style) shared by the engines.

use crate::nsbundle as vfs;
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Import,
    Require,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Esm,
    CommonJs,
    Json,
    Addon,
}

pub fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

fn with_suffix(p: &Path, suffix: &str) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

pub fn read_json(path: &Path) -> Option<serde_json::Value> {
    serde_json::from_slice(&vfs::read(path).ok()?).ok()
}

pub fn resolve_path(p: &Path) -> Option<PathBuf> {
    if vfs::is_file(p) {
        return Some(normalize(p));
    }
    for ext in [".js", ".mjs", ".cjs", ".json", ".node"] {
        let c = with_suffix(p, ext);
        if vfs::is_file(&c) {
            return Some(normalize(&c));
        }
    }
    if vfs::is_dir(p) {
        if let Some(main) =
            read_json(&p.join("package.json")).and_then(|j| j["main"].as_str().map(str::to_owned))
        {
            if let Some(r) = resolve_path(&p.join(main)) {
                return Some(r);
            }
        }
        for index in [
            "index.js",
            "index.mjs",
            "index.cjs",
            "index.json",
            "index.node",
        ] {
            let c = p.join(index);
            if vfs::is_file(&c) {
                return Some(normalize(&c));
            }
        }
    }
    None
}

/// `package.json` "exports" target for `subpath` ("." or "./x").
fn resolve_exports(
    exports: &serde_json::Value,
    subpath: &str,
    conditions: &[&str],
) -> Option<String> {
    use serde_json::Value;
    fn target(v: &Value, conditions: &[&str], star: Option<&str>) -> Option<String> {
        match v {
            Value::String(s) => Some(match star {
                Some(m) => s.replace('*', m),
                None => s.clone(),
            }),
            Value::Array(items) => items.iter().find_map(|i| target(i, conditions, star)),
            Value::Object(map) => map
                .iter()
                .find(|(k, _)| conditions.contains(&k.as_str()))
                .and_then(|(_, v)| target(v, conditions, star)),
            _ => None,
        }
    }
    let is_subpath_map =
        matches!(exports, Value::Object(m) if m.keys().all(|k| k.starts_with('.')));
    if !is_subpath_map {
        return (subpath == ".")
            .then(|| target(exports, conditions, None))
            .flatten();
    }
    let map = exports.as_object()?;
    if let Some(v) = map.get(subpath) {
        return target(v, conditions, None);
    }
    map.iter().find_map(|(key, v)| {
        let (prefix, suffix) = key.split_once('*')?;
        let middle = subpath.strip_prefix(prefix)?.strip_suffix(suffix)?;
        target(v, conditions, Some(middle))
    })
}

fn resolve_package(spec: &str, base: &Path, kind: Kind) -> Option<PathBuf> {
    let mut parts = spec.splitn(if spec.starts_with('@') { 3 } else { 2 }, '/');
    let name = if spec.starts_with('@') {
        format!("{}/{}", parts.next()?, parts.next()?)
    } else {
        parts.next()?.to_owned()
    };
    let subpath = parts
        .next()
        .map(|s| format!("./{s}"))
        .unwrap_or_else(|| ".".into());
    let conditions: &[&str] = match kind {
        Kind::Import => &["import", "default"],
        Kind::Require => &["require", "default"],
    };
    for dir in lookup_dirs(base) {
        let pkg_dir = dir.join("node_modules").join(&name);
        if !vfs::is_dir(&pkg_dir) {
            continue;
        }
        let pkg = read_json(&pkg_dir.join("package.json"));
        if let Some(exports) = pkg.as_ref().and_then(|p| p.get("exports")) {
            let target = resolve_exports(exports, &subpath, conditions)?;
            return resolve_path(&pkg_dir.join(target));
        }
        return resolve_path(&pkg_dir.join(&subpath));
    }
    None
}

pub fn file_url_to_path(url: &str) -> PathBuf {
    let raw = url.strip_prefix("file://").unwrap_or(url);
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&raw[i + 1..i + 3], 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    PathBuf::from(String::from_utf8_lossy(&out).into_owned())
}

pub fn path_to_file_url(path: &Path) -> String {
    let mut url = String::from("file://");
    for b in path.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            url.push(b as char);
        } else {
            url.push_str(&format!("%{b:02X}"));
        }
    }
    url
}

pub fn is_url(p: &Path) -> bool {
    let s = p.to_string_lossy();
    s.starts_with("http://") || s.starts_with("https://")
}

/// Remote modules in release builds: off unless the app's `security.allowRemoteModules`,
/// then `security.remoteModuleAllowlist` (empty: any URL), https only.
pub fn check_remote(url: &str) -> Result<(), String> {
    if vfs::fuses::get().is_on(vfs::Fuse::EnvOverrides) {
        return Ok(());
    }
    if url.starts_with("http://") {
        return Err(format!(
            "Cannot import '{url}': release builds only load modules over https"
        ));
    }
    static SECURITY: std::sync::OnceLock<(bool, Vec<String>)> = std::sync::OnceLock::new();
    let (allowed, allowlist) = SECURITY.get_or_init(|| {
        let config = app_root()
            .and_then(|root| read_json(&root.join("package.json")))
            .map(|j| j["security"].clone())
            .unwrap_or_default();
        let list = config["remoteModuleAllowlist"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().filter(|s| !s.is_empty()).map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        (config["allowRemoteModules"].as_bool() == Some(true), list)
    });
    if !allowed {
        return Err(format!(
            "Cannot import '{url}': remote modules are off (security.allowRemoteModules)"
        ));
    }
    if !allowlist.is_empty() && !allowlist.iter().any(|e| allowlist_match(url, e)) {
        return Err(format!(
            "Cannot import '{url}': not in security.remoteModuleAllowlist"
        ));
    }
    Ok(())
}

/// `entry` prefixes `url` up to a component boundary: "https://cdn.x.com" doesn't allow
/// "https://cdn.x.com.evil.com/" or "https://cdn.x.com:9999/".
fn allowlist_match(url: &str, entry: &str) -> bool {
    let Some(rest) = url.strip_prefix(entry) else {
        return false;
    };
    rest.is_empty() || entry.ends_with('/') || rest.starts_with(['/', '?', '#'])
}

static APP_ROOT: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);

/// A Worker script path: `~/` and relative paths are in the app folder (bundled worker chunks
/// sit next to the bundle), `file://` URLs and absolute paths as given.
pub fn worker_script(spec: &str) -> PathBuf {
    if let Some(p) = spec.strip_prefix("file://") {
        return PathBuf::from(p);
    }
    let rest = spec.strip_prefix("~/").unwrap_or(spec);
    if rest.starts_with('/') {
        return PathBuf::from(rest);
    }
    let root = APP_ROOT
        .read()
        .unwrap()
        .clone()
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
    root.join(rest.strip_prefix("./").unwrap_or(rest))
}

/// Dev loader settings (`ns:module` `configureLoader`, sent by the Vite dev server).
#[derive(Default)]
struct Loader {
    /// import map entries, longest key first
    imports: Vec<(String, String)>,
    /// (scope prefix, its entries), longest prefix first
    scopes: Vec<(String, Vec<(String, String)>)>,
    /// URLs containing one of these are re-fetched on every import
    volatile: Vec<String>,
    strip_params: Vec<String>,
    for_prefixes: Vec<String>,
    preserve_query: Vec<String>,
}

static LOADER: std::sync::RwLock<Option<Loader>> = std::sync::RwLock::new(None);

/// `{ importMap?: { imports?, scopes? }, volatilePatterns?, canonicalization? }`, validated by
/// `ns:module`; each present section replaces its state, absent ones stay.
pub fn configure_loader(config: &serde_json::Value) {
    let strings = |v: &serde_json::Value| -> Vec<String> {
        v.as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|s| s.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    let entries = |v: &serde_json::Value| -> Vec<(String, String)> {
        let mut list: Vec<(String, String)> = v
            .as_object()
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                    .collect()
            })
            .unwrap_or_default();
        list.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
        list
    };
    let mut guard = LOADER.write().unwrap();
    let loader = guard.get_or_insert_with(Loader::default);
    if let Some(map) = config.get("importMap") {
        loader.imports = entries(&map["imports"]);
        let mut scopes: Vec<(String, Vec<(String, String)>)> = map["scopes"]
            .as_object()
            .map(|m| m.iter().map(|(k, v)| (k.clone(), entries(v))).collect())
            .unwrap_or_default();
        scopes.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
        loader.scopes = scopes;
    }
    if let Some(v) = config.get("volatilePatterns") {
        loader.volatile = strings(v);
    }
    if let Some(c) = config.get("canonicalization") {
        loader.strip_params = strings(&c["stripParams"]);
        loader.for_prefixes = strings(&c["forPathPrefixes"]);
        loader.preserve_query = strings(&c["preserveQueryFor"]);
    }
}

fn map_lookup(entries: &[(String, String)], spec: &str) -> Option<String> {
    entries.iter().find(|(key, _)| key == spec).or_else(|| {
        entries.iter().find(|(key, _)| key.ends_with('/') && spec.starts_with(key.as_str()))
    }).map(|(key, target)| if key == spec { target.clone() } else { format!("{target}{}", &spec[key.len()..]) })
}

/// Import map target of a bare specifier: the matching scopes, most specific first, then `imports`.
fn import_map(spec: &str, base: &Path) -> Option<String> {
    let loader = LOADER.read().unwrap();
    let loader = loader.as_ref()?;
    // `base` is the importer's folder
    let referrer = format!("{}/", base.to_string_lossy().trim_end_matches('/'));
    loader
        .scopes
        .iter()
        .filter(|(prefix, _)| referrer.starts_with(prefix.as_str()))
        .find_map(|(_, entries)| map_lookup(entries, spec))
        .or_else(|| map_lookup(&loader.imports, spec))
}

/// Whether `url` must be fetched and evaluated again on every import.
pub fn is_volatile(path: &Path) -> bool {
    let url = path.to_string_lossy();
    LOADER
        .read()
        .unwrap()
        .as_ref()
        .is_some_and(|l| l.volatile.iter().any(|p| url.contains(p.as_str())))
}

/// Module registry key of a dev server URL: no fragment, no cache-buster
/// params, sorted query (unless the query is the module's identity).
pub fn canonical(path: PathBuf) -> PathBuf {
    if !is_url(&path) {
        return path;
    }
    let loader = LOADER.read().unwrap();
    let Ok(mut url) = url::Url::parse(&path.to_string_lossy()) else {
        return path;
    };
    url.set_fragment(None);
    if let Some(l) = loader.as_ref() {
        let route = url.path();
        let normalize = l.for_prefixes.iter().any(|p| route.starts_with(p.as_str()))
            && !l.preserve_query.iter().any(|p| route.contains(p.as_str()));
        if normalize {
            if let Some(query) = url.query().map(str::to_owned) {
                url.set_query(normalize_query(&query, &l.strip_params).as_deref());
            }
        }
    }
    PathBuf::from(String::from(url))
}

/// Drops `strip` params and sorts the rest, keeping each pair's text verbatim:
/// re-encoding would turn `?raw` into `?raw=`, which the dev server doesn't match.
fn normalize_query(query: &str, strip: &[String]) -> Option<String> {
    let mut kept: Vec<&str> = query
        .split('&')
        .filter(|pair| {
            let name = pair.split('=').next().unwrap_or_default();
            !pair.is_empty() && !strip.iter().any(|s| s == name)
        })
        .collect();
    kept.sort_unstable();
    (!kept.is_empty()).then(|| kept.join("&"))
}

/// Imported by every `@nativescript/vite` chunk that uses `require`, so it loads in release.
pub const NODE_MODULE: &str = "node:module";

/// The dev host API, which only loads where remote modules may.
pub const NS_MODULE: &str = "ns:module";

/// `ns:`, `node:` and the system's modules, resolved by the engine before any file lookup.
pub fn is_builtin(path: &Path) -> bool {
    let path = path.to_string_lossy();
    path.starts_with("ns:") || path.starts_with("node:") || is_system_module(&path)
}

pub fn is_system_module(name: &str) -> bool {
    crate::platform::MODULE_PREFIXES.iter().any(|prefix| name.starts_with(prefix))
}

pub fn app_url_to_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("app://")?;
    let root = app_root()?;
    let rest = rest.trim_start_matches('/');
    Some(if rest.is_empty() { root } else { root.join(rest) })
}

/// A trailing `/` names a folder, as in Node.
pub fn require_dir(path: &Path, file_or_url: &str) -> PathBuf {
    if file_or_url.ends_with('/') {
        path.to_path_buf()
    } else {
        dir_of(path)
    }
}

/// The app folder, once the entry runs.
pub fn app_root() -> Option<PathBuf> {
    APP_ROOT.read().unwrap().clone()
}

/// Root for `~/` specifiers (the app folder), set when the entry runs.
pub fn set_app_root(path: &Path) {
    *APP_ROOT.write().unwrap() = Some(path.to_path_buf());
}

/// Base of specifiers without a referrer (global `require`, `eval`): the app folder, else the
/// working directory, which a packaged app must not trust.
pub fn default_base() -> PathBuf {
    app_root().unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
}

/// Directories searched for `node_modules` and `package.json`: `base` and its parents, but
/// packaged apps stop at the app folder (a shared parent like /tmp could plant packages).
fn lookup_dirs(base: &Path) -> impl Iterator<Item = &Path> {
    let root = match vfs::mounted() {
        Some(m) => Some(app_root().unwrap_or_else(|| m.root.clone())),
        None if !vfs::fuses::get().is_on(vfs::Fuse::EnvOverrides) => app_root(),
        None => None,
    };
    base.ancestors()
        .filter(move |d| root.as_ref().is_none_or(|r| !r.starts_with(d) || r == d))
}

/// `base` empty: no referrer, see [`default_base`].
pub fn resolve(spec: &str, base: &Path, kind: Kind) -> Result<PathBuf, String> {
    let fallback;
    let base = if base.as_os_str().is_empty() {
        fallback = default_base();
        &fallback
    } else {
        base
    };
    resolve_uncanonical(spec, base, kind).map(|p| if is_volatile(&p) { p } else { canonical(p) })
}

fn resolve_uncanonical(spec: &str, base: &Path, kind: Kind) -> Result<PathBuf, String> {
    if spec == NS_MODULE || spec.starts_with("http://") || spec.starts_with("https://") {
        check_remote(spec)?;
        return Ok(PathBuf::from(spec));
    }
    if is_builtin(Path::new(spec)) {
        return Ok(PathBuf::from(spec));
    }
    // native libraries bundled with the app
    if let Some(rest) = spec.strip_prefix("system_lib://") {
        if Path::new(rest)
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(format!(
                "Cannot find module '{spec}': not a path inside lib/"
            ));
        }
        let paths: Vec<PathBuf> = crate::platform::library_dirs().iter().map(|d| d.join(rest)).collect();
        // never from the app bundle
        let bundled = |p: &&PathBuf| crate::platform::addon_file(p.to_path_buf()).is_file();
        return paths.iter().find(bundled).cloned().ok_or_else(|| {
            format!(
                "Cannot find module '{spec}' at '{}'",
                paths.first().map_or(Path::new(rest), PathBuf::as_path).display()
            )
        });
    }
    let bare = !(spec.starts_with('/')
        || spec.starts_with('.')
        || spec.starts_with("~/")
        || spec.starts_with("file:"));
    if bare {
        if let Some(target) = import_map(spec, base) {
            return resolve_uncanonical(&target, base, kind);
        }
    }
    // NativeScript app-relative specifiers
    if let Some(rest) = spec.strip_prefix("~/") {
        let root = APP_ROOT
            .read()
            .unwrap()
            .clone()
            .unwrap_or_else(|| base.to_path_buf());
        return resolve_path(&root.join(rest))
            .ok_or_else(|| format!("Cannot find module '{spec}' from '{}'", root.display()));
    }
    // relative imports inside a remote module
    if is_url(base) && (spec.starts_with('/') || spec.starts_with("./") || spec.starts_with("../"))
    {
        let base =
            url::Url::parse(&format!("{}/", base.to_string_lossy())).map_err(|e| e.to_string())?;
        return base
            .join(spec)
            .map(|u| PathBuf::from(u.as_str()))
            .map_err(|e| e.to_string());
    }
    let found = if spec.starts_with("file://") {
        resolve_path(&file_url_to_path(spec))
    } else if spec.starts_with('/')
        || spec.starts_with("./")
        || spec.starts_with("../")
        || spec == "."
        || spec == ".."
    {
        resolve_path(&base.join(spec))
    } else {
        resolve_package(spec, base, kind)
    };
    found.ok_or_else(|| format!("Cannot find module '{spec}' from '{}'", base.display()))
}

fn looks_like_esm(source: &str) -> bool {
    // only statements count: lines that start inside a comment or template literal don't
    let (mut in_comment, mut in_template) = (false, false);
    for line in source.lines() {
        let l = line.trim_start();
        if !in_comment
            && !in_template
            && (l.starts_with("import ")
                || l.starts_with("import{")
                || l.starts_with("import*")
                || l.starts_with("export "))
            && !l.starts_with("import(")
        {
            return true;
        }
        let bytes = line.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let c = bytes[i];
            let next = bytes.get(i + 1).copied();
            if in_comment {
                if c == b'*' && next == Some(b'/') {
                    in_comment = false;
                    i += 1;
                }
            } else if in_template {
                if c == b'\\' {
                    i += 1;
                } else if c == b'`' {
                    in_template = false;
                }
            } else if c == b'/' && next == Some(b'/') {
                break;
            } else if c == b'/' && next == Some(b'*') {
                in_comment = true;
                i += 1;
            } else if c == b'`' {
                in_template = true;
            } else if c == b'"' || c == b'\'' {
                // a one-line string
                i += 1;
                while i < bytes.len() && bytes[i] != c {
                    if bytes[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            i += 1;
        }
    }
    false
}

pub fn format_of(path: &Path) -> Format {
    if is_url(path) {
        return Format::Esm;
    }
    match path.extension().and_then(|e| e.to_str()) {
        Some("mjs") => Format::Esm,
        Some("cjs") => Format::CommonJs,
        Some("json") => Format::Json,
        Some("node") => Format::Addon,
        _ => {
            for dir in lookup_dirs(path).skip(1) {
                if let Some(pkg) = read_json(&dir.join("package.json")) {
                    match pkg["type"].as_str() {
                        Some("module") => return Format::Esm,
                        Some("commonjs") => return Format::CommonJs,
                        _ => break,
                    }
                }
            }
            match vfs::read(path) {
                Ok(src) if std::str::from_utf8(&src).is_ok_and(looks_like_esm) => Format::Esm,
                _ => Format::CommonJs,
            }
        }
    }
}

/// Source of a local module (shebang commented out).
pub fn read_source(path: &Path) -> Result<String, String> {
    vfs::read_to_string(path).map(strip_shebang)
}

/// Text of a local file (JSON modules, dev tooling reads).
pub fn read_text(path: &Path) -> Result<String, String> {
    vfs::read_to_string(path)
}

/// Module bytes; zero-copy for stored bundle entries.
pub fn read_bytes(path: &Path) -> Result<vfs::Bytes<'static>, String> {
    vfs::read(path)
}

pub fn strip_shebang(src: String) -> String {
    if src.starts_with("#!") {
        format!("//{src}")
    } else {
        src
    }
}

/// Entry script for `path`: a file, or a directory resolved like `require(dir)` (package.json "main", index.js).
pub fn entry_point(path: &Path) -> Result<PathBuf, String> {
    let path = if vfs::in_bundle(path) {
        normalize(path)
    } else {
        std::fs::canonicalize(path).map_err(|e| format!("{}: {e}", path.display()))?
    };
    if vfs::is_dir(&path) {
        set_app_root(&path);
        return resolve_path(&path)
            .ok_or_else(|| format!("{}: no package.json \"main\" or index.js", path.display()));
    }
    if APP_ROOT.read().unwrap().is_none() {
        set_app_root(&dir_of(&path));
    }
    Ok(path)
}

pub fn dir_of(path: &Path) -> PathBuf {
    path.parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("/"))
}

#[cfg(test)]
mod esm_detection {
    use super::looks_like_esm;

    #[test]
    fn esm_detection_skips_comments() {
        assert!(looks_like_esm("import x from './x';"));
        assert!(looks_like_esm("const a = 1;\nexport const b = 2;"));
        assert!(!looks_like_esm(
            "/*\nexport class DOMMatrix {}\n*/\nmodule.exports = 1;"
        ));
        assert!(!looks_like_esm("const s = `\nexport default 1\n`;"));
        assert!(!looks_like_esm("// export const x = 1\nrequire('./x');"));
        assert!(!looks_like_esm("import('./lazy');"));
    }
}

#[cfg(test)]
mod query {
    use super::normalize_query;

    #[test]
    fn keeps_pairs_verbatim() {
        let strip = ["t".to_owned(), "v".to_owned(), "import".to_owned()];
        assert_eq!(normalize_query("raw", &strip).as_deref(), Some("raw"));
        assert_eq!(normalize_query("t=123&raw", &strip).as_deref(), Some("raw"));
        assert_eq!(normalize_query("import&raw", &strip).as_deref(), Some("raw"));
        assert_eq!(normalize_query("b=2&a=1", &strip).as_deref(), Some("a=1&b=2"));
        assert_eq!(normalize_query("x=%20y", &strip).as_deref(), Some("x=%20y"));
        assert_eq!(normalize_query("t=1&v=2&import", &strip), None);
        assert_eq!(normalize_query("", &strip), None);
    }
}

#[cfg(test)]
mod remote {
    use super::allowlist_match;

    #[test]
    fn allowlist_stops_at_component_boundaries() {
        let e = "https://cdn.example.com";
        assert!(allowlist_match("https://cdn.example.com", e));
        assert!(allowlist_match("https://cdn.example.com/x.js", e));
        assert!(allowlist_match("https://cdn.example.com?v=1", e));
        assert!(!allowlist_match("https://cdn.example.com.evil.com/x.js", e));
        assert!(!allowlist_match("https://cdn.example.com:9999/x.js", e));
        assert!(allowlist_match(
            "https://cdn.example.com/lib/a.js",
            "https://cdn.example.com/lib/"
        ));
        assert!(!allowlist_match(
            "https://cdn.example.com/library.js",
            "https://cdn.example.com/lib"
        ));
    }
}

#[cfg(test)]
mod system_lib {
    use super::*;

    #[test]
    fn stays_in_lib() {
        for spec in [
            "system_lib://../evil.so",
            "system_lib:///etc/x.so",
            "system_lib://a/../../b.so",
        ] {
            let err = resolve(spec, Path::new("/"), Kind::Require).unwrap_err();
            assert!(err.contains("inside lib/"), "{spec}: {err}");
        }
    }
}

#[cfg(test)]
mod node_module {
    use super::*;

    #[test]
    fn is_a_builtin_outside_the_remote_gate() {
        let path = resolve(NODE_MODULE, Path::new("/"), Kind::Import).unwrap();
        assert_eq!(path, PathBuf::from(NODE_MODULE));
        assert!(is_builtin(&path));
        assert!(is_builtin(Path::new("node:fs")) && !is_builtin(Path::new("nodes:x")));
        assert_eq!(is_builtin(Path::new("@ohos.window")), cfg!(target_env = "ohos"));
        assert!(!is_builtin(Path::new("@ohos/axios")));
    }

    #[test]
    fn require_dir_takes_a_trailing_slash_as_the_folder() {
        assert_eq!(require_dir(Path::new("/app/chunk.mjs"), "file:///app/chunk.mjs"), PathBuf::from("/app"));
        assert_eq!(require_dir(Path::new("/app"), "app:///"), PathBuf::from("/app"));
        assert_eq!(require_dir(Path::new("/app/vendor"), "/app/vendor/"), PathBuf::from("/app/vendor"));
    }

    #[test]
    fn app_urls_need_an_app_root() {
        assert_eq!(app_url_to_path("file:///x"), None);
    }
}
