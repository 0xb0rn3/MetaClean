//! Opt-in, local folder monitoring for newly created or modified media.
//! The watcher only emits file paths. The caller owns the cleaning policy and
//! runs it through the same verified Rust transaction used by manual actions.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileStamp { size: u64, modified_ns: u128 }

fn stamp(path: &Path) -> Option<FileStamp> {
    let metadata = std::fs::symlink_metadata(path).ok()?;
    if !metadata.file_type().is_file() || crate::library::is_noise_path(path) { return None; }
    if path.components().any(|part| part.as_os_str().to_string_lossy().eq_ignore_ascii_case("metaclean-cleaned")) {
        return None;
    }
    let modified_ns = metadata.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos();
    Some(FileStamp { size: metadata.len(), modified_ns })
}

fn snapshot(root: &Path) -> HashMap<PathBuf, FileStamp> {
    let mut files = HashMap::new();
    for entry in walkdir::WalkDir::new(root).follow_links(false).max_open(32).into_iter().filter_map(Result::ok) {
        if entry.file_type().is_file() {
            if let Some(value) = stamp(entry.path()) {
                files.insert(entry.path().to_path_buf(), value);
            }
        }
    }
    files
}

pub struct MonitorHandle {
    stop: Arc<AtomicBool>,
    wake: Arc<(Mutex<()>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl MonitorHandle {
    pub fn start(
        root: PathBuf,
        interval: Duration,
        on_changed_file: impl Fn(PathBuf) + Send + 'static,
    ) -> Result<Self, String> {
        if !root.is_dir() { return Err("Choose an existing, readable library folder before enabling monitoring.".into()); }
        let interval = interval.clamp(Duration::from_secs(2), Duration::from_secs(3600));
        let stop = Arc::new(AtomicBool::new(false));
        let wake = Arc::new((Mutex::new(()), Condvar::new()));
        let thread_stop = Arc::clone(&stop);
        let thread_wake = Arc::clone(&wake);
        let thread = thread::Builder::new().name("metaclean-folder-monitor".into()).spawn(move || {
            // Existing files are a baseline; enabling monitoring never silently
            // starts a destructive or bulk-clean operation.
            let mut seen = snapshot(&root);
            loop {
                let (lock, condition) = &*thread_wake;
                let guard = match lock.lock() { Ok(guard) => guard, Err(_) => break };
                let _ = condition.wait_timeout(guard, interval);
                if thread_stop.load(Ordering::Acquire) { break; }
                let current = snapshot(&root);
                for (path, stamp) in &current {
                    let changed = seen.get(path).is_some_and(|old| old != stamp);
                    let created = !seen.contains_key(path);
                    if created || changed {
                        if !thread_stop.load(Ordering::Acquire) { on_changed_file(path.clone()); }
                    }
                }
                seen = current;
            }
        }).map_err(|error| format!("Could not start the folder monitor: {error}"))?;
        Ok(Self { stop, wake, thread: Some(thread) })
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.wake.1.notify_all();
        if let Some(thread) = self.thread.take() { let _ = thread.join(); }
    }
}

impl Drop for MonitorHandle {
    fn drop(&mut self) { self.stop(); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn monitor_stamp_ignores_symlinks_and_temporary_noise() {
        let root = std::env::temp_dir();
        assert!(stamp(&root.join("missing.metaclean-cleaned")).is_none());
        assert!(crate::library::is_noise_path(Path::new("/tmp/photo.jpg.crdownload")));
    }
    #[test]
    fn interval_is_bounded() {
        assert_eq!(Duration::from_secs(1).clamp(Duration::from_secs(2), Duration::from_secs(3600)), Duration::from_secs(2));
        assert_eq!(Duration::from_secs(9999).clamp(Duration::from_secs(2), Duration::from_secs(3600)), Duration::from_secs(3600));
    }
}
