//! Minimal pure-`std` temporary file/directory shim used ONLY inside `#[cfg(test)]`
//! by the included root `src/engine/*.rs` unit tests so `selfware-mobile` requires
//! zero `tempfile` dependency in `Cargo.toml` / `Cargo.lock`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rand::Rng;

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_name(prefix: &str) -> String {
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut rnd = [0u8; 6];
    rand::rng().fill_bytes(&mut rnd);
    format!(
        "sw_mobile_{prefix}_{}_{}_{}",
        std::process::id(),
        seq,
        hex::encode(rnd)
    )
}

pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub fn tempdir() -> io::Result<TempDir> {
    let path = std::env::temp_dir().join(unique_name("dir"));
    fs::create_dir_all(&path)?;
    Ok(TempDir { path })
}

pub struct NamedTempFile {
    path: PathBuf,
}

impl NamedTempFile {
    pub fn new() -> io::Result<Self> {
        let path = std::env::temp_dir().join(unique_name("file"));
        fs::File::create(&path)?;
        Ok(Self { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for NamedTempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}
