mod config;
mod paths;
mod rules;
mod scan;
mod snapshot;
mod text;
mod transfer;
#[cfg(windows)]
mod windows;
use anyhow::{Context, Result, ensure};
pub use config::*;
pub use rules::{append_rule, ensure_rules};
pub use scan::*;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed},
    },
};
pub use text::Lang;
pub use transfer::sync;

impl Lang {
    pub fn format(self, key: &str, values: &[&dyn std::fmt::Display]) -> String {
        let mut parts = self.get(key).split("{}");
        let mut out = parts.next().unwrap().to_owned();
        for value in values {
            out.push_str(&value.to_string());
            out.push_str(parts.next().unwrap_or(""));
        }
        out
    }
}
#[derive(Default)]
pub struct Progress {
    pub cancel: AtomicBool,
    pub bytes: AtomicU64,
    pub done: AtomicUsize,
    pub total: AtomicUsize,
    pub status: Mutex<String>,
    pub active: Mutex<std::collections::HashMap<std::thread::ThreadId, PathBuf>>,
    pub failed: AtomicUsize,
}
impl Progress {
    fn check(&self) -> Result<()> {
        ensure!(!self.cancel.load(Relaxed), "Cancelled");
        Ok(())
    }
}
fn key(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    if cfg!(windows) { s.to_lowercase() } else { s }
}
fn canonical_key(p: &Path) -> String {
    key(p).replace('/', std::path::MAIN_SEPARATOR_STR)
}
fn atomic(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    tmp.write_all(data)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}
pub fn initialize(dir: &Path) -> Result<()> {
    rules::Rules::load(dir)?;
    snapshot::open(dir)?;
    Ok(())
}
#[cfg(test)]
mod tests;
