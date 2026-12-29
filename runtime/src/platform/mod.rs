//! What differs between the systems. Each has a module here with the same names, and only code
//! below `platform` may use the others.

#[cfg(not(target_env = "ohos"))]
mod linux;
#[cfg(not(target_env = "ohos"))]
pub use linux::*;

#[cfg(target_env = "ohos")]
mod ohos;
#[cfg(target_env = "ohos")]
pub use ohos::*;
