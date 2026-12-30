//! Shared fixtures for headless transaction and window integration tests.
pub mod repository;
mod simulation;
pub use crate::{
    files::Files,
    memory_import::load as load_memory,
    simulation::{apply_project, present_project},
    storage::{SaveMode, Storage},
};
use std::{fs, path::PathBuf};

pub struct Temp(pub PathBuf);
impl Default for Temp {
    fn default() -> Self {
        Self::new()
    }
}
impl Temp {
    pub fn new() -> Self {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "slew-test-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    pub fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
impl crate::storage::Storage {
    pub fn open_legacy_fixture(&mut self, project: &slew_core::Project, path: &std::path::Path) {
        fs::write(path, slew_file::serialize(project).unwrap()).unwrap();
        self.load(path).unwrap();
    }
}

use std::{
    thread,
    time::{Duration, Instant},
};
pub const TIMEOUT: Duration = Duration::from_secs(10);
pub fn wait_until(mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < TIMEOUT, "background worker timed out");
        thread::sleep(Duration::from_millis(1));
    }
}
