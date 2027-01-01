//! Engine independent core shared by the V8 and Node-API runtimes.

pub mod base64;
pub mod bundle;
pub mod call;
pub mod closure;
pub mod code_cache;
pub mod config;
pub mod icu;
#[cfg(feature = "net")]
pub mod inspector;
pub mod longdouble;
pub mod native;
#[cfg(feature = "net")]
pub mod net;
pub mod nsbundle;
pub mod platform;
pub mod resolve;
pub mod subtle;
pub mod text;

pub use platform::main_loop;

pub use native::{align_up, dlerror, set_library_dirs, Field, Layout, Native, RecordLayout};
pub use nativescript_metadata as metadata;
