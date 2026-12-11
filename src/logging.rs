//! Per-launch log file, so a problem on Sean's PC leaves something to read.
//!
//! Each launch writes `%LOCALAPPDATA%\BS-VChanger-Rust\logs\bs-vchanger-<UTC time>.log`
//! and the newest [`KEEP`] files are kept. A panic is written there too before
//! the process ends, since a release build aborts on panic and has no console.
//! Back-ported from BS-VChanger-and-ChatBot (`DIVERGENCES.md` #4).
//!
//! Hand-rolled rather than `env_logger` + `chrono`: it is one small file and it
//! adds a single dependency (`log`), which keeps this build as lean as it is.
//! **Never log from an audio callback** — a log line is file I/O behind a lock.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use log::{Level, LevelFilter, Log, Metadata, Record};

/// How many log files to keep, newest first.
const KEEP: usize = 20;
const PREFIX: &str = "bs-vchanger-";

struct FileLogger {
    file: Mutex<File>,
}

impl Log for FileLogger {
    fn enabled(&self, meta: &Metadata) -> bool {
        meta.level() <= Level::Info || meta.target().starts_with("bs_vchanger")
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) { return; }
        if let Ok(mut f) = self.file.lock() {
            let _ = writeln!(f, "{} {:<5} {}", stamp(SystemTime::now()), record.level(), record.args());
        }
    }

    fn flush(&self) {
        if let Ok(mut f) = self.file.lock() { let _ = f.flush(); }
    }
}

/// Folder the log files go in.
pub fn log_dir() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA")
        .or_else(|_| std::env::var("APPDATA"))
        .unwrap_or_else(|_| ".".into());
    PathBuf::from(base).join("BS-VChanger-Rust").join("logs")
}

/// Opens this launch's log file and installs the logger and the panic hook.
/// Failing to log must never stop the app, so every error here is swallowed.
pub fn init() {
    let dir = log_dir();
    if fs::create_dir_all(&dir).is_err() { return; }
    let name = format!("{PREFIX}{}.log", file_stamp(SystemTime::now()));
    let Ok(file) = File::create(dir.join(name)) else { return };
    prune(&dir, KEEP);

    if log::set_boxed_logger(Box::new(FileLogger { file: Mutex::new(file) })).is_ok() {
        log::set_max_level(LevelFilter::Debug);
    }

    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!("PANIC: {info}");
        log::logger().flush();
        previous(info);
    }));

    log::info!("BS-VChanger {} starting", env!("CARGO_PKG_VERSION"));
}

/// Deletes all but the newest `keep` log files. Names sort by time, so the
/// newest are last alphabetically.
fn prune(dir: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut logs: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.file_name().and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with(PREFIX) && n.ends_with(".log")))
        .collect();
    logs.sort();
    let excess = logs.len().saturating_sub(keep);
    for old in &logs[..excess] {
        let _ = fs::remove_file(old);
    }
}

/// `2026-12-11 04:05:06Z` — UTC, so no time-zone library is needed.
fn stamp(t: SystemTime) -> String {
    let (y, mo, d, h, mi, s) = utc_parts(t);
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}Z")
}

/// `20261211-040506` — sorts in time order and is safe in a file name.
fn file_stamp(t: SystemTime) -> String {
    let (y, mo, d, h, mi, s) = utc_parts(t);
    format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}")
}

/// Splits a time into UTC calendar parts (Howard Hinnant's `civil_from_days`).
fn utc_parts(t: SystemTime) -> (i64, u32, u32, u32, u32, u32) {
    let secs = t.duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let sod  = secs.rem_euclid(86_400) as u32;
    let z    = days + 719_468;
    let era  = z.div_euclid(146_097);
    let doe  = z.rem_euclid(146_097);
    let yoe  = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy  = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp   = (5 * doy + 2) / 153;
    let d    = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m    = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y    = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, sod / 3_600, sod % 3_600 / 60, sod % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn at(secs: u64) -> SystemTime { UNIX_EPOCH + Duration::from_secs(secs) }

    #[test]
    fn utc_dates_are_right() {
        assert_eq!(stamp(at(0)), "1970-01-01 00:00:00Z");
        // 2000-02-29 12:34:56 UTC — a leap day in a century leap year.
        assert_eq!(stamp(at(951_827_696)), "2000-02-29 12:34:56Z");
        // 2026-12-11 04:05:06 UTC
        assert_eq!(stamp(at(1_796_961_906)), "2026-12-11 04:05:06Z");
        assert_eq!(file_stamp(at(1_796_961_906)), "20261211-040506");
    }

    #[test]
    fn prune_keeps_the_newest_and_leaves_other_files() {
        let dir = std::env::temp_dir().join(format!("bsvc-log-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        for i in 0..5 {
            File::create(dir.join(format!("{PREFIX}2026120{i}-000000.log"))).unwrap();
        }
        File::create(dir.join("notes.txt")).unwrap();

        prune(&dir, 2);

        let mut left: Vec<String> = fs::read_dir(&dir).unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, vec![
            format!("{PREFIX}20261203-000000.log"),
            format!("{PREFIX}20261204-000000.log"),
            "notes.txt".to_string(),
        ]);
        let _ = fs::remove_dir_all(&dir);
    }
}
