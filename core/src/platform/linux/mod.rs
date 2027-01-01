//! Linux with glibc: GLib's main loop and GObject.

pub mod glib;
pub mod gobject;
pub mod main_loop;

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

/// Folders of the app's native libraries.
pub fn library_dirs() -> Vec<PathBuf> {
    exe_dir().map(|d| d.join("lib")).into_iter().collect()
}

/// Folders of the app's extra metadata.
pub fn metadata_dirs(_sdk: &Path) -> Vec<PathBuf> {
    exe_dir().map(|d| d.join("metadata")).into_iter().collect()
}

/// The file to load for an addon.
pub fn addon_file(path: PathBuf) -> PathBuf {
    path
}

/// Points an addon's Node-API imports at the runtime, which the dynamic linker already did.
///
/// # Safety
/// `_init` is the init function of an addon that's just loaded.
pub unsafe fn bind_addon(_init: *const std::ffi::c_void) {}

/// Whether V8 has to run without generating code.
pub fn jitless() -> bool {
    false
}
