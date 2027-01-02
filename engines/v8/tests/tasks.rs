use nativescript_napi::{MetaFile, Runtime};
use std::path::Path;
use std::sync::Arc;

/// V8 finishes async compiles on its own threads, so the result has to wake the loop.
#[test]
fn background_results_wake_the_loop() {
    let metadata = format!("{}/../../metadata-generator/tests/TestOutput/metadata-{}.bin", env!("CARGO_MANIFEST_DIR"), std::env::consts::ARCH);
    let metadata = Path::new(&metadata);
    if !metadata.exists() {
        return;
    }
    nativescript_v8::init("");
    let rt = Runtime::new(Arc::new(MetaFile::open(metadata).unwrap().into()), "v8").unwrap();
    rt.run_script(
        r#"(() => {
          if (typeof WebAssembly === 'undefined') return; // jitless
          // (func (export "ans") (result i32) i32.const 42)
          const bytes = new Uint8Array([
            0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00,
            0x01, 0x05, 0x01, 0x60, 0x00, 0x01, 0x7f,
            0x03, 0x02, 0x01, 0x00,
            0x07, 0x07, 0x01, 0x03, 0x61, 0x6e, 0x73, 0x00, 0x00,
            0x0a, 0x06, 0x01, 0x04, 0x00, 0x41, 0x2a, 0x0b,
          ]);
          const timeout = setTimeout(() => { throw new Error('compile result not delivered'); }, 5000);
          WebAssembly.instantiate(bytes).then(({ instance }) => {
            clearTimeout(timeout);
            if (instance.exports.ans() !== 42) throw new Error('wrong result');
          });
        })()"#,
        "tasks.js",
    )
    .unwrap();
    rt.run_event_loop().unwrap();
}
