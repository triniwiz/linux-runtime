use std::path::PathBuf;

/// The metadata of the platform's own test or generator script.
pub fn metadata() -> PathBuf {
    let arch = std::env::consts::ARCH;
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(if cfg!(target_env = "ohos") {
        format!("../target/metadata/{arch}/metadata.bin")
    } else {
        format!("../metadata-generator/tests/TestOutput/metadata-{arch}.bin")
    })
}
