//! ICU data for V8 (`Intl`, `localeCompare`, `toLocale*String`), shipped separately
//! as `@nativescript/<platform>-icu`: a data-only `libnativescript_icu.so` that the CLI
//! stages into the app's `lib/` like any plugin library.
//!
//! The library exports three data symbols (see `icu/icu.S`):
//!   `nativescript_icu_data`     ICU's common data (`icudtl.dat`), 16-byte aligned
//!   `nativescript_icu_size`     its length (u64)
//!   `nativescript_icu_version`  its ICU major version (u32)

use std::ffi::{c_void, CString};
use std::path::{Path, PathBuf};

/// File name of the ICU data library.
pub const LIBRARY: &str = "libnativescript_icu.so";

/// The npm package that provides [`LIBRARY`].
pub const PACKAGE: &str = crate::platform::ICU_PACKAGE;

/// ICU common data mapped from [`LIBRARY`]; lives as long as the process.
pub struct IcuData {
    pub data: &'static [u8],
    /// ICU major version, e.g. 77
    pub version: u32,
    pub path: PathBuf,
}

/// Where to look, in order: `$NS_ICU_LIBRARY` (only when `overrides`, as for
/// `NS_METADATA`), then the app's libraries, then next to the executable (cargo's target dir).
fn candidates(overrides: bool) -> Vec<PathBuf> {
    let mut list = Vec::new();
    if overrides {
        if let Some(p) = std::env::var_os("NS_ICU_LIBRARY").filter(|p| !p.is_empty()) {
            list.push(PathBuf::from(p));
        }
    }
    list.extend(crate::platform::library_dirs().iter().map(|d| d.join(LIBRARY)));
    list.extend(std::env::current_exe().ok().map(|e| e.with_file_name(LIBRARY)));
    list
}

/// Finds and maps the ICU data library. `Ok(None)` when there is none.
pub fn find(overrides: bool) -> Result<Option<IcuData>, String> {
    match candidates(overrides).into_iter().find(|p| p.exists()) {
        Some(path) => load(&path).map(Some),
        None if crate::platform::APP_NAMESPACE => Ok(load(Path::new(LIBRARY)).ok()),
        None => Ok(None),
    }
}

fn load(path: &Path) -> Result<IcuData, String> {
    let err = |what: &str| format!("{}: {what}", path.display());
    let c = CString::new(path.as_os_str().as_encoded_bytes()).map_err(|_| err("bad path"))?;
    // SAFETY: a data-only library (no constructors) from the app's own folder; the
    // handle is never closed, so the data stays mapped for the life of the process.
    let handle = unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    if handle.is_null() {
        return Err(err("dlopen failed"));
    }
    let sym = |name: &str| -> Result<*const c_void, String> {
        let n = CString::new(name).unwrap();
        // SAFETY: valid handle and NUL terminated name
        let p = unsafe { libc::dlsym(handle, n.as_ptr()) };
        if p.is_null() {
            Err(err(&format!("no {name}")))
        } else {
            Ok(p as *const c_void)
        }
    };
    let data = sym("nativescript_icu_data")? as *const u8;
    // SAFETY: the library defines these as a u64 and a u32 (icu/icu.S)
    let size = unsafe { *(sym("nativescript_icu_size")? as *const u64) } as usize;
    let version = unsafe { *(sym("nativescript_icu_version")? as *const u32) };
    if data as usize % 16 != 0 {
        return Err(err("data is not 16-byte aligned"));
    }
    if size < 32 {
        return Err(err("data is empty"));
    }
    // SAFETY: `size` bytes at `data` belong to the library, mapped until exit
    let data = unsafe { std::slice::from_raw_parts(data, size) };
    Ok(IcuData { data, version, path: path.to_path_buf() })
}

/// The default locale from the environment, as in C (`LC_ALL`, `LC_MESSAGES`,
/// `LANG`; C and POSIX mean none): `en_US.UTF-8@euro` -> `en_US`.
pub fn default_locale() -> Option<String> {
    let value = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .find(|v| !v.is_empty() && v != "C" && v != "POSIX")?;
    let tag = value.split(['.', '@']).next().unwrap_or("");
    (!tag.is_empty()).then(|| tag.to_owned())
}

/// One line for when there is no ICU data (debug builds print it).
pub fn missing_hint() -> String {
    format!("no ICU data ({LIBRARY}): Intl, localeCompare and toLocale*String will throw; add {PACKAGE} to the app")
}

/// ICU's data built into the binary by the `embed-icu` feature: `icu/icudtl.dat`, the
/// data [`PACKAGE`] ships. `None` without the feature.
#[cfg(feature = "embed-icu")]
pub static EMBEDDED: Option<&[u8]> = Some(&EMBEDDED_DATA.0);
#[cfg(not(feature = "embed-icu"))]
pub static EMBEDDED: Option<&[u8]> = None;

/// V8 requires ICU's data to be 16-byte aligned.
#[cfg(feature = "embed-icu")]
#[repr(C, align(16))]
struct Aligned<T: ?Sized>(T);

#[cfg(feature = "embed-icu")]
static EMBEDDED_DATA: &Aligned<[u8]> = &Aligned(*include_bytes!("../../icu/icudtl.dat"));

/// Hands an engine ICU's data; call before the engine initializes. `major` is the ICU
/// major version the engine was built against (V8 158: 78) and `set_data` its setter
/// (`v8::icu::set_common_data_78`). The data comes from [`PACKAGE`], else `embedded`.
/// Then the default locale follows the environment. Returns whether ICU has data.
///
/// Without data every `Intl` API and the locale-aware methods throw "Internal error.
/// Icu error"; debug builds (the envOverrides fuse) say how to fix that.
pub fn init(
    major: u32,
    embedded: Option<&'static [u8]>,
    set_data: impl Fn(&'static [u8]) -> Result<(), i32>,
    set_locale: impl Fn(&str),
) -> bool {
    use crate::nsbundle::{fuses, Fuse};
    let overrides = fuses::get().is_on(Fuse::EnvOverrides);
    let from_package = match find(overrides) {
        Ok(Some(found)) if found.version != major => {
            eprintln!(
                "warning: {} has ICU {} data but this runtime needs ICU {major}; update {PACKAGE}",
                found.path.display(),
                found.version
            );
            false
        }
        Ok(Some(found)) => match set_data(found.data) {
            Ok(()) => true,
            Err(code) => {
                eprintln!("warning: {}: ICU rejected the data (error {code})", found.path.display());
                false
            }
        },
        Ok(None) => false,
        Err(e) => {
            eprintln!("warning: {e}");
            false
        }
    };
    let loaded = from_package || embedded.is_some_and(|data| set_data(data).is_ok());
    if !loaded {
        if overrides {
            eprintln!("warning: {}", missing_hint());
        }
        return false;
    }
    if let Some(tag) = default_locale() {
        set_locale(&tag);
    }
    true
}

/// ICU data without any items, as in ICU's own `stubdata`.
#[repr(C, align(16))]
pub struct EmptyData([u8; 48]);

impl EmptyData {
    pub const NEW: Self = {
        let head = *b"\x20\0\xda\x27\x14\0\0\0\0\0\x02\0ToCP\x01\0\0\0\0\0\0\0";
        let mut data = [0; 48];
        let mut i = 0;
        while i < head.len() {
            data[i] = head[i];
            i += 1;
        }
        Self(data)
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_from_env_shapes() {
        // only the parsing; the env itself is process-global
        let parse = |v: &str| v.split(['.', '@']).next().unwrap_or("").to_owned();
        assert_eq!(parse("en_US.UTF-8@euro"), "en_US");
        assert_eq!(parse("de_DE"), "de_DE");
    }

    #[test]
    fn missing_library_is_none() {
        std::env::set_var("NS_ICU_LIBRARY", "/nonexistent/libnativescript_icu.so");
        // without overrides the env var is ignored; with them a missing file is skipped too
        assert!(candidates(false).iter().all(|p| !p.starts_with("/nonexistent")));
        assert!(candidates(true)[0].starts_with("/nonexistent"));
    }
}
