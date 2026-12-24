//! Files shared with the app and the script: replaced whole, read and appended without blocking anyone, the config lock.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

const SHARE_ALL: u32 = 7;

/// written to a temp file next to it, then moved over it: a reader never sees half a file
pub fn write_atomic(p: &Path, text: &str) -> Result<(), String> {
    let mut t = p.as_os_str().to_owned();
    t.push(format!(".{}.tmp", std::process::id()));
    let t = PathBuf::from(t);
    std::fs::write(&t, text).map_err(|e| e.to_string())?;
    let mut last = String::new();
    // a reader without delete sharing blocks the move for a moment
    for i in 0..5 {
        match std::fs::rename(&t, p) {
            Ok(_) => return Ok(()),
            Err(e) => last = e.to_string(),
        }
        std::thread::sleep(Duration::from_millis(10 * (i + 1)));
    }
    let _ = std::fs::remove_file(&t);
    Err(last)
}
pub fn append(p: &Path, text: &str) -> std::io::Result<()> {
    let mut f = OpenOptions::new().append(true).create(true).share_mode(SHARE_ALL).open(p)?;
    f.write_all(text.as_bytes())
}
pub fn read(p: &Path) -> Result<String, String> {
    let mut b = vec![];
    OpenOptions::new().read(true).share_mode(SHARE_ALL).open(p).and_then(|mut f| f.read_to_end(&mut b)).map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&b).trim_start_matches('\u{feff}').to_string())
}
/// the last `n` bytes and the file's length
pub fn tail(p: &Path, n: u64) -> std::io::Result<(Vec<u8>, u64)> {
    let mut f = OpenOptions::new().read(true).share_mode(SHARE_ALL).open(p)?;
    let len = f.metadata()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(n)))?;
    let mut b = vec![];
    f.take(n).read_to_end(&mut b)?;
    Ok((b, len))
}
/// the first line of a file (at most 1 KB)
pub fn read_head(p: &Path) -> String {
    let mut b = vec![];
    if let Ok(f) = OpenOptions::new().read(true).share_mode(SHARE_ALL).open(p) {
        let _ = f.take(1024).read_to_end(&mut b);
    }
    String::from_utf8_lossy(&b).trim_start_matches('\u{feff}').lines().next().unwrap_or("").to_string()
}
/// last write time, 100 ns steps; None when the file is not there
pub fn mtime(p: &Path) -> Option<u64> {
    std::fs::metadata(p).ok().map(|m| m.last_write_time())
}
pub fn len(p: &Path) -> u64 {
    std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}
pub fn with_ext(p: &Path, ext: &str) -> PathBuf {
    let mut t = p.as_os_str().to_owned();
    t.push(ext);
    PathBuf::from(t)
}
pub fn move_over(a: &Path, b: &Path) -> Result<(), String> {
    std::fs::rename(a, b).map_err(|e| e.to_string())
}

/// fan-curve.json.lock held open while a writer reads, changes and replaces the config; gone when dropped
pub struct Lock(#[allow(dead_code)] File);
pub fn lock_config(cfg: &Path, mut beat: impl FnMut()) -> Result<Lock, String> {
    let lp = with_ext(cfg, ".lock");
    for _ in 0..50 {
        // FILE_FLAG_DELETE_ON_CLOSE
        if let Ok(f) = OpenOptions::new().read(true).write(true).create(true).share_mode(0).custom_flags(0x0400_0000).open(&lp) {
            return Ok(Lock(f));
        }
        beat();
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(format!("config lock {} busy for 5 s", lp.display()))
}
