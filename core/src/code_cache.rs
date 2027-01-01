//! The files that keep an engine's compiled code of the app's scripts between launches.

use std::io::Write;
use std::path::Path;
use std::time::Duration;

/// Smaller sources compile faster than a file opens.
pub const MIN_SOURCE: usize = 32 * 1024;
/// Late enough to include the functions of the first screen.
pub const WRITE_DELAY: Duration = Duration::from_secs(3);

pub fn hash(seed: u64, bytes: &[u8]) -> u64 {
    let step = |h: u64, v: u64| (h.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95);
    let mut chunks = bytes.chunks_exact(8);
    let mut h = step(seed, bytes.len() as u64);
    for chunk in &mut chunks {
        h = step(h, u64::from_le_bytes(chunk.try_into().unwrap()));
    }
    chunks.remainder().iter().fold(h, |h, b| step(h, (*b).into()))
}

/// The file's data before its checksum. Engines don't notice damaged data.
pub fn read(file: &Path) -> Option<Vec<u8>> {
    let mut data = std::fs::read(file).ok()?;
    let sum = data.len().checked_sub(8)?;
    let stored = u64::from_le_bytes(data[sum..].try_into().unwrap());
    data.truncate(sum);
    (hash(0, &data) == stored).then_some(data)
}

/// Writes the files with their checksums, and removes the ones of other scripts.
pub fn write(dir: &Path, used: &[String], files: &[(String, Vec<u8>)]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    for (name, data) in files {
        let partial = dir.join(format!("{name}.{}", std::process::id()));
        let mut file = std::fs::File::create(&partial)?;
        file.write_all(data)?;
        file.write_all(&hash(0, data).to_le_bytes())?;
        drop(file);
        std::fs::rename(&partial, dir.join(name))?;
    }
    for entry in std::fs::read_dir(dir)?.flatten() {
        if !used.iter().any(|name| entry.file_name() == name.as_str()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn keeps_files_and_notices_damage() {
        let dir = std::env::temp_dir().join(format!("ns-code-cache-{}", std::process::id()));
        super::write(&dir, &["a".into()], &[("a".into(), b"some code".to_vec())]).unwrap();
        assert_eq!(super::read(&dir.join("a")).unwrap(), b"some code");
        super::write(&dir, &["b".into()], &[("b".into(), b"other".to_vec())]).unwrap();
        assert!(super::read(&dir.join("a")).is_none());
        std::fs::write(dir.join("b"), b"damaged, and long enough").unwrap();
        assert!(super::read(&dir.join("b")).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
