//! Crash reports.
//!
//! A windowed Windows app has nowhere to print a panic, so a crash currently
//! looks like the app vanishing. The shell installs a panic hook pointing at
//! `<app data>/logs`, and every panic leaves a small text file there with the
//! message, location and backtrace. Reports never overwrite each other, and a
//! failure to write one never masks the original panic.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Install a panic hook that writes a report and then defers to the previous
/// hook, so terminal output stays intact when running from a console.
pub fn install_panic_hook(log_dir: &Path) -> std::io::Result<()> {
    fs::create_dir_all(log_dir)?;
    let dir = log_dir.to_path_buf();
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = payload(info);
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".to_string());
        let backtrace = std::backtrace::Backtrace::force_capture().to_string();
        let _ = write_report(&dir, &message, &location, &backtrace);
        previous(info);
    }));
    Ok(())
}

/// Write one report. Exposed so the reporting format can be tested without
/// deliberately crashing the test process.
pub fn write_report(
    log_dir: &Path,
    message: &str,
    location: &str,
    backtrace: &str,
) -> std::io::Result<PathBuf> {
    fs::create_dir_all(log_dir)?;
    let report = format!(
        "GeoPoint crash report\nversion: {}\ntime: {}\nmessage: {message}\nlocation: {location}\n\n{backtrace}\n",
        env!("CARGO_PKG_VERSION"),
        timestamp(),
    );
    // `create_new` keeps two panics in the same nanosecond from overwriting
    // each other; a short suffix loop is enough in practice.
    let stamp = timestamp_nanos();
    for attempt in 0..50u32 {
        let path = log_dir.join(format!("crash-{stamp}-{attempt}.txt"));
        match OpenOptions::new().create_new(true).write(true).open(&path) {
            Ok(mut file) => {
                file.write_all(report.as_bytes())?;
                file.flush()?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "could not choose a crash report file name",
    ))
}

fn payload(info: &std::panic::PanicHookInfo<'_>) -> String {
    if let Some(s) = info.payload().downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = info.payload().downcast_ref::<String>() {
        s.clone()
    } else {
        "panic with a non-string payload".to_string()
    }
}

fn timestamp() -> String {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => format!("{} ms since the Unix epoch (UTC)", d.as_millis()),
        Err(_) => "unknown time".to_string(),
    }
}

fn timestamp_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_is_written_with_the_message_and_location() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("logs");
        let path = write_report(&logs, "disk melted", "src/main.rs:12:5", "stack").unwrap();

        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("GeoPoint crash report"));
        assert!(text.contains("message: disk melted"));
        assert!(text.contains("location: src/main.rs:12:5"));
        assert!(text.contains("stack"));
        assert!(path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("crash-"));
    }

    #[test]
    fn two_reports_do_not_overwrite_each_other() {
        let dir = tempfile::tempdir().unwrap();
        let a = write_report(dir.path(), "first", "a.rs:1:1", "").unwrap();
        let b = write_report(dir.path(), "second", "b.rs:2:2", "").unwrap();
        assert_ne!(a, b);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn a_panic_is_captured_and_the_previous_hook_restored() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("logs");
        let previous = std::panic::take_hook();
        install_panic_hook(&logs).unwrap();
        let caught = std::panic::catch_unwind(|| panic!("the map exploded"));
        std::panic::set_hook(previous);
        assert!(caught.is_err());

        let report = fs::read_dir(&logs)
            .unwrap()
            .map(|e| fs::read_to_string(e.unwrap().path()).unwrap())
            .find(|t| t.contains("the map exploded"))
            .expect("panic hook wrote no report");
        assert!(report.contains("crash.rs"), "{report}");
    }
}
