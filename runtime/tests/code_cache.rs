use nativescript_runtime::{MetaFile, Runtime};
use std::path::Path;

mod common;

fn launch(app: &Path, cache: &Path) {
    let mut rt = Runtime::new(MetaFile::open(common::metadata()).unwrap()).unwrap();
    rt.cache_code(cache.into());
    rt.run_file(app).unwrap();
    rt.run_event_loop().unwrap();
}

fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| (e.file_name().into_string().unwrap(), std::fs::read(e.path()).unwrap()))
        .collect();
    files.sort();
    files
}

#[test]
fn bytecode_survives_launches_and_damage() {
    if !common::metadata().exists() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("ns-code-cache-{}", std::process::id()));
    let cache = dir.join("cache");
    std::fs::create_dir_all(&cache).unwrap();
    let filler = "// padding\n".repeat(4000);
    let main = dir.join("main.mjs");
    std::fs::write(dir.join("lib.cjs"), format!("exports.answer = () => 42;\n{filler}")).unwrap();
    // alive until the cache is written
    std::fs::write(&main, format!("import lib from './lib.cjs';\nif (lib.answer() !== 42) throw new Error('wrong');\nsetTimeout(() => {{}}, 3500);\n{filler}")).unwrap();
    std::fs::write(cache.join("stale.v8"), "stale").unwrap();

    launch(&main, &cache);
    let written = files(&cache);
    assert_eq!(written.len(), 2);

    for (name, data) in &written {
        let mut damaged = data.clone();
        damaged[data.len() / 2] ^= 0xff;
        std::fs::write(cache.join(name), damaged).unwrap();
    }
    launch(&main, &cache);
    let rewritten = files(&cache);
    assert!(rewritten.iter().zip(&written).all(|(a, b)| a.0 == b.0 && a.1.len() == b.1.len()));

    let modified = |name: &str| std::fs::metadata(cache.join(name)).unwrap().modified().unwrap();
    let before: Vec<_> = written.iter().map(|f| modified(&f.0)).collect();
    launch(&main, &cache);
    assert_eq!(before, written.iter().map(|f| modified(&f.0)).collect::<Vec<_>>(), "the cache was not used");
    std::fs::remove_dir_all(&dir).unwrap();
}
