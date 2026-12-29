//! HarmonyOS and OpenHarmony: musl, and an event loop of our own that ArkTS's can drive.

mod addon;
pub mod arkts;
pub mod frames;
mod jit;
pub mod main_loop;
pub mod uv;

pub use addon::{addon_file, bind_addon};
pub use jit::jitless;

use std::ffi::{c_void, CStr};
use std::path::{Path, PathBuf};

/// `process.platform`, the `ns:native/<name>` namespace and the app's package.json key.
pub const NAME: &str = "harmonyos";
pub const TITLE: &str = "HarmonyOS";
/// Specifiers of modules the system provides.
pub const MODULE_PREFIXES: &[&str] = &["@ohos.", "@kit.", "@hms.", "@system.", "@arkts."];
/// Of those, the modules that load only the exports a script imports.
pub const LAZY_MODULE_PREFIX: Option<&str> = Some("@kit.");
pub const ICU_PACKAGE: &str = "@nativescript/harmonyos-icu";
/// Whether the dynamic linker finds the app's libraries by name.
pub const APP_NAMESPACE: bool = true;

/// Folder of the library, or executable, this code is in.
fn library_dir() -> Option<PathBuf> {
    // SAFETY: dladdr fills `info` for an address in a loaded object; its strings live as long
    let path = unsafe {
        let mut info: libc::Dl_info = std::mem::zeroed();
        if libc::dladdr(library_dir as *const c_void, &mut info) == 0 || info.dli_fname.is_null() {
            return None;
        }
        CStr::from_ptr(info.dli_fname).to_string_lossy().into_owned()
    };
    // an executable may be named as it was run
    let path = std::fs::canonicalize(&path).or_else(|_| std::env::current_exe()).ok()?;
    Some(path.parent()?.to_path_buf())
}

/// Folders of the app's native libraries.
pub fn library_dirs() -> Vec<PathBuf> {
    library_dir().map(|d| vec![d.join("lib"), d]).unwrap_or_default()
}

/// Folders of the app's extra metadata.
pub fn metadata_dirs(sdk: &Path) -> Vec<PathBuf> {
    let exe = std::env::current_exe().ok();
    [exe.as_deref(), Some(sdk)].into_iter().flatten().filter_map(|p| Some(p.parent()?.join("metadata"))).collect()
}
