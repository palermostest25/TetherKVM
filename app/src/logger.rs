//! Minimal logger: stderr plus a small log file in the data directory.
//! The file is overwritten at each start and capped at 2 MB. Nothing is
//! ever sent anywhere. Keystrokes and clipboard contents are never logged.

use std::fs::File;
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use parking_lot::Mutex;

const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

struct Logger {
    level: log::LevelFilter,
    file: Mutex<Option<File>>,
    written: AtomicU64,
    start: Instant,
}

impl log::Log for Logger {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= self.level
            && (m.target().starts_with("tetherkvm")
                || m.target().starts_with("kvm_")
                || m.level() <= log::Level::Warn)
    }

    fn log(&self, r: &log::Record) {
        if !self.enabled(r.metadata()) {
            return;
        }
        let line = format!(
            "[{:>9.3}] {:<5} {}: {}\n",
            self.start.elapsed().as_secs_f64(),
            r.level(),
            r.target(),
            r.args()
        );
        let _ = std::io::stderr().write_all(line.as_bytes());
        if self.written.load(Ordering::Relaxed) < MAX_FILE_BYTES {
            if let Some(f) = self.file.lock().as_mut() {
                let _ = f.write_all(line.as_bytes());
                self.written.fetch_add(line.len() as u64, Ordering::Relaxed);
            }
        }
    }

    fn flush(&self) {
        if let Some(f) = self.file.lock().as_mut() {
            let _ = f.flush();
        }
    }
}

pub fn log_path() -> Option<std::path::PathBuf> {
    crate::project_dirs().map(|d| d.data_local_dir().join("tetherkvm.log"))
}

pub fn init(level: Option<&str>) {
    let level = level
        .map(str::to_string)
        .or_else(|| std::env::var("TETHERKVM_LOG").ok())
        .and_then(|l| l.parse().ok())
        .unwrap_or(log::LevelFilter::Info);
    let file = log_path().and_then(|p| {
        let _ = std::fs::create_dir_all(p.parent()?);
        File::create(p).ok()
    });
    let logger = Box::leak(Box::new(Logger {
        level,
        file: Mutex::new(file),
        written: AtomicU64::new(0),
        start: Instant::now(),
    }));
    let _ = log::set_logger(logger);
    log::set_max_level(level);
}
