//! Linux with glibc: GLib's main loop and GObject.

pub mod glib;
pub mod gobject;
pub mod main_loop;

use std::ffi::{c_void, CStr};
use std::path::{Path, PathBuf};

/// `process.platform`, the `ns:native/<name>` namespace and the app's package.json key.
pub const NAME: &str = "linux";
pub const TITLE: &str = "Linux";
/// Specifiers of modules the system provides.
pub const MODULE_PREFIXES: &[&str] = &[];
/// Of those, the modules that load only the exports a script imports.
pub const LAZY_MODULE_PREFIX: Option<&str> = None;
pub const ICU_PACKAGE: &str = match option_env!("NS_ICU_PACKAGE") {
    Some(name) => name,
    None => "@nativescript/linux-icu",
};
/// Whether the dynamic linker finds the app's libraries by name.
pub const APP_NAMESPACE: bool = false;

fn exe_dir() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.to_path_buf())
}

/// The library this code is in, unless it's linked into the executable.
pub fn runtime_library() -> Option<PathBuf> {
    // SAFETY: dladdr fills `info` for an address in a loaded object; its strings live as long
    let path = unsafe {
        let mut info: libc::Dl_info = std::mem::zeroed();
        if libc::dladdr(runtime_library as *const c_void, &mut info) == 0 || info.dli_fname.is_null() {
            return None;
        }
        CStr::from_ptr(info.dli_fname).to_string_lossy().into_owned()
    };
    let path = std::fs::canonicalize(path).ok()?;
    (std::env::current_exe().ok()? != path).then_some(path)
}

/// Folders of the app's native libraries.
pub fn library_dirs() -> Vec<PathBuf> {
    // an app that loads the runtime, such as a .NET one, keeps its libraries together
    let next_to_runtime = runtime_library().and_then(|library| Some(library.parent()?.to_path_buf()));
    exe_dir().map(|d| d.join("lib")).into_iter().chain(next_to_runtime).collect()
}

/// Folders of the app's extra metadata.
pub fn metadata_dirs(sdk: &Path) -> Vec<PathBuf> {
    // an app that loads the runtime isn't the executable, but keeps the SDK's metadata with its own
    let next_to_sdk = sdk.parent().map(Path::to_path_buf);
    exe_dir().into_iter().chain(next_to_sdk).map(|d| d.join("metadata")).collect()
}

/// The file to load for an addon.
pub fn addon_file(path: PathBuf) -> PathBuf {
    path
}

/// Points an addon's Node-API imports at the runtime, which the dynamic linker already did.
///
/// # Safety
/// `_init` is the init function of an addon that's just loaded.
pub unsafe fn bind_addon(_init: *const c_void) {}

/// Whether V8 has to run without generating code.
pub fn jitless() -> bool {
    false
}
