//! Structured logging to stderr and a daily-rotated-by-size-free single file.

use std::fs::OpenOptions;
use std::path::Path;
use std::sync::Mutex;

/// Initialise `tracing`. Returns the log file path when file logging is active.
/// Safe to call once; later calls are ignored.
pub fn init(dir: &Path) -> Option<std::path::PathBuf> {
    let filter = tracing_subscriber::EnvFilter::try_from_env("SYNQ_LOG")
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = std::fs::create_dir_all(dir);
    let path = dir.join("synq.log");
    // Keep the log bounded: start fresh when it grows past 2 MiB (previous kept as .old).
    if std::fs::metadata(&path).map_or(false, |m| m.len() > 2 * 1024 * 1024) {
        let _ = std::fs::rename(&path, dir.join("synq.log.old"));
    }
    match OpenOptions::new().create(true).append(true).open(&path) {
        Ok(file) => {
            let _ = tracing_subscriber::fmt()
                .with_env_filter(filter)
                .with_ansi(false)
                .with_writer(Mutex::new(file))
                .try_init();
            Some(path)
        }
        Err(_) => {
            let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
            None
        }
    }
}
