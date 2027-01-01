use nativescript_napi::{MetaFile, Runtime};
use std::path::Path;
use std::sync::Arc;

fn launch(metadata: &Path, app: &Path, cache: &Path) {
    let rt = Runtime::new(Arc::new(MetaFile::open(metadata).unwrap().into()), "v8").unwrap();
    rt.cache_code(cache.into(), nativescript_v8::CODE);
    rt.run_file(app).unwrap();
    rt.run_event_loop().unwrap();
}

fn files(dir: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    std::fs::read_dir(dir).unwrap().flatten().map(|e| (e.path(), std::fs::read(e.path()).unwrap())).collect()
}

#[test]
fn code_survives_launches_and_damage() {
    let metadata = format!("{}/../../metadata-generator/tests/TestOutput/metadata-{}.bin", env!("CARGO_MANIFEST_DIR"), std::env::consts::ARCH);
    let metadata = Path::new(&metadata);
    if !metadata.exists() {
        return;
    }
    nativescript_v8::init("");
    let dir = std::env::temp_dir().join(format!("ns-v8-code-cache-{}", std::process::id()));
    let cache = dir.join("cache");
    std::fs::create_dir_all(&cache).unwrap();
    let app = dir.join("main.js");
    // alive until the cache is written
    std::fs::write(&app, format!("const answer = () => 42;\nif (answer() !== 42) throw new Error('wrong');\nsetTimeout(() => {{}}, 3500);\n{}", "// padding\n".repeat(4000))).unwrap();
    std::fs::write(cache.join("stale.v8"), "stale").unwrap();

    launch(metadata, &app, &cache);
    let written = files(&cache);
    assert_eq!(written.len(), 1);
    let (file, data) = &written[0];

    let mut damaged = data.clone();
    damaged[data.len() / 2] ^= 0xff;
    std::fs::write(file, &damaged).unwrap();
    launch(metadata, &app, &cache);
    assert_ne!(files(&cache)[0].1, damaged);

    let modified = || std::fs::metadata(file).unwrap().modified().unwrap();
    let before = modified();
    launch(metadata, &app, &cache);
    assert_eq!(before, modified(), "the cache was not used");
    std::fs::remove_dir_all(&dir).unwrap();
}
