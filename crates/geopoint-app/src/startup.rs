//! A breadcrumb for the launch itself.
//!
//! A windowed build that dies before its window appears leaves nothing to send:
//! no console, no crash report (a failed DLL load or a WebView2 that never comes
//! up is not a Rust panic), and the user has nothing to look at. This module
//! appends one timestamped line per startup stage to `logs/startup.log`, so the
//! last line before silence names where the launch stopped.
//!
//! Writing a breadcrumb must never be able to stop the launch, so every
//! failure here is swallowed. The file is capped and rotated rather than
//! growing forever, and the diagnostics report carries the last attempt.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use crate::clock;

/// Rotate rather than append forever: a startup log is a handful of lines per
/// launch, and anything above this is history nobody needs to send.
pub const MAX_BYTES: u64 = 256 * 1024;
/// The stage column, padded so the log lines up when read in Notepad.
const STAGE_WIDTH: usize = 12;

/// One startup log file, shared by the shell for the life of the process.
#[derive(Debug)]
pub struct StartupLog {
    /// Empty when the folder could not be resolved: notes are then dropped.
    path: Mutex<PathBuf>,
    started: Instant,
}

impl StartupLog {
    /// Open (or create) `logs/startup.log` inside `log_dir`.
    ///
    /// Never fails: a breadcrumb that cannot be written is worth less than the
    /// launch it would otherwise block.
    pub fn open(log_dir: &Path) -> Self {
        let path = log_dir.join("startup.log");
        if fs::create_dir_all(log_dir).is_ok() {
            rotate_if_large(&path);
            Self {
                path: Mutex::new(path),
                started: Instant::now(),
            }
        } else {
            Self::none()
        }
    }

    /// A log that writes nowhere, for when even the app data folder is unknown.
    pub fn none() -> Self {
        Self {
            path: Mutex::new(PathBuf::new()),
            started: Instant::now(),
        }
    }

    /// The file currently written to, when there is one.
    pub fn path(&self) -> Option<PathBuf> {
        let path = self.path.lock().ok()?.clone();
        if path.as_os_str().is_empty() {
            None
        } else {
            Some(path)
        }
    }

    /// Move later notes to the folder Tauri actually resolved.
    ///
    /// The first lines have to be written before Tauri exists, to a folder
    /// computed from the same rule Tauri uses; if the two ever disagree, the
    /// real folder wins from that point and the log says where the early lines
    /// are, rather than the report silently missing them.
    pub fn retarget(&self, log_dir: &Path) {
        if fs::create_dir_all(log_dir).is_err() {
            return;
        }
        let path = log_dir.join("startup.log");
        rotate_if_large(&path);
        // Take the guard in its own scope: `note` locks the same mutex.
        let moved = if let Ok(mut slot) = self.path.lock() {
            let previous = slot.clone();
            if previous == path {
                None
            } else {
                *slot = path;
                Some(previous)
            }
        } else {
            None
        };
        if let Some(previous) = moved {
            self.note(
                "data-dir",
                &format!(
                    "writing here from now on (early lines are in {})",
                    previous.display()
                ),
            );
        }
    }

    /// Append one stage line. Errors are dropped on purpose.
    pub fn note(&self, stage: &str, detail: &str) {
        let path = match self.path.lock() {
            Ok(path) => path.clone(),
            Err(_) => return,
        };
        if path.as_os_str().is_empty() {
            return;
        }
        let line = format!(
            "{} +{:06}ms  {:<width$} {}\n",
            clock::utc_now(),
            self.started.elapsed().as_millis(),
            stage,
            detail,
            width = STAGE_WIDTH,
        );
        let _ = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut file| {
                file.write_all(line.as_bytes())?;
                file.flush()
            });
    }
}

/// The folder Tauri will use for app data, computed before Tauri exists.
///
/// Tauri's `app_data_dir` is the platform data folder joined with the bundle
/// identifier. Applying the same rule here is what allows the first line to be
/// written before the runtime and the webview are initialised; `setup` compares
/// the two and says so if they ever differ.
pub fn data_dir_for(identifier: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA").map(|dir| PathBuf::from(dir).join(identifier))
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(|home| {
            PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join(identifier)
        })
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(|home| PathBuf::from(home).join(".local").join("share"))
            })
            .map(|dir| dir.join(identifier))
    }
}

/// Keep the log small by moving the whole file aside once, not by trimming the
/// attempt a crash might be in the middle of.
fn rotate_if_large(path: &Path) {
    let too_big = fs::metadata(path)
        .map(|m| m.len() > MAX_BYTES)
        .unwrap_or(false);
    if !too_big {
        return;
    }
    let old = path.with_file_name("startup.1.log");
    let _ = fs::remove_file(&old);
    let _ = fs::rename(path, old);
}

/// The last launch recorded in `startup.log`, at most `max_lines` lines.
///
/// Each launch begins with a `start` line, so everything after the last one is
/// one attempt — which is the thing to send, not months of successful starts.
pub fn last_attempt(path: &Path, max_lines: usize) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let lines: Vec<&str> = text.lines().collect();
    if lines.is_empty() {
        return None;
    }
    let start = lines
        .iter()
        .rposition(|line| stage_of(line) == Some("start"))
        .unwrap_or(0);
    let attempt = &lines[start..];
    let mut out = String::new();
    // First line, a marker, then the end: the start line names the launch and
    // its version, the end names where it stopped.
    if attempt.len() > max_lines && max_lines > 2 {
        out.push_str(attempt[0]);
        out.push('\n');
        out.push_str(&format!(
            "… {} earlier lines of this launch not shown\n",
            attempt.len() - max_lines
        ));
        for line in &attempt[attempt.len() - (max_lines - 2)..] {
            out.push_str(line);
            out.push('\n');
        }
    } else {
        for line in attempt {
            out.push_str(line);
            out.push('\n');
        }
    }
    Some(out)
}

/// Whether the recorded attempt got as far as the window loop.
///
/// A launch that reached `ready` and then exited is a normal session; one that
/// stopped earlier is the case worth reporting.
pub fn reached_window(text: &str) -> bool {
    text.lines().any(|line| stage_of(line) == Some("ready"))
}

/// The stage column: `date time UTC +ms stage detail`, so the fifth field.
fn stage_of(line: &str) -> Option<&str> {
    line.split_whitespace().nth(4)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    #[test]
    fn notes_are_appended_in_order_with_their_stage() {
        let dir = tempfile::tempdir().unwrap();
        let log = StartupLog::open(dir.path());
        log.note("start", "GeoPoint 0.1.2");
        log.note("lock", "acquired");

        let text = read(&log.path().unwrap());
        let stages: Vec<&str> = text.lines().filter_map(stage_of).collect();
        assert_eq!(stages, ["start", "lock"]);
        assert!(text.contains("GeoPoint 0.1.2"));
        // Every line is timestamped, so a stale log is obvious.
        assert!(text.starts_with("20"), "{text}");
        assert!(text.contains(" UTC "));
    }

    #[test]
    fn a_disabled_log_writes_nothing_and_still_answers() {
        let log = StartupLog::none();
        assert_eq!(log.path(), None);
        log.note("start", "nowhere");
        // No panic, no file: that is the whole contract.
    }

    #[test]
    fn retargeting_moves_later_lines_and_says_where_the_early_ones_are() {
        let early = tempfile::tempdir().unwrap();
        let real = tempfile::tempdir().unwrap();
        let log = StartupLog::open(early.path());
        log.note("start", "GeoPoint");
        log.retarget(real.path());
        log.note("ready", "event loop");

        let first = read(&early.path().join("startup.log"));
        assert!(first.contains("start"));
        assert!(!first.contains("ready"));

        let second = read(&real.path().join("startup.log"));
        assert!(second.contains("early lines are in"));
        assert!(second.contains(early.path().to_str().unwrap()));
        assert!(second.contains("ready"));
    }

    #[test]
    fn the_report_gets_the_last_launch_not_the_whole_history() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("startup.log");
        fs::write(
            &path,
            "2026-11-01 10:00:00 UTC +000001ms  start        old launch\n\
             2026-11-01 10:00:00 UTC +000009ms  ready        old\n\
             2026-11-24 22:00:00 UTC +000001ms  start        new launch\n\
             2026-11-24 22:00:00 UTC +000004ms  lock         acquired\n",
        )
        .unwrap();

        let text = last_attempt(&path, 40).unwrap();
        assert!(!text.contains("old launch"), "{text}");
        assert!(text.contains("new launch"));
        assert!(text.contains("lock"));
        assert!(!reached_window(&text));
    }

    #[test]
    fn a_long_attempt_keeps_its_first_line_and_the_end() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("startup.log");
        let mut body = String::from("2026-11-24 22:00:00 UTC +000001ms  start        launch\n");
        for i in 0..60 {
            body.push_str(&format!(
                "2026-11-24 22:00:00 UTC +{i:06}ms  stage        line {i}\n"
            ));
        }
        body.push_str("2026-11-24 22:00:00 UTC +009999ms  ready        event loop\n");
        fs::write(&path, body).unwrap();

        let text = last_attempt(&path, 10).unwrap();
        assert_eq!(text.lines().count(), 10, "{text}");
        assert!(text.contains("launch"));
        assert!(text.contains("not shown"));
        assert!(text.contains("ready"));
    }

    #[test]
    fn the_early_folder_follows_the_bundle_identifier() {
        // Whichever platform folder is available, the identifier is the leaf,
        // so the early log and `app_data_dir` can only differ above it.
        if let Some(dir) = data_dir_for("com.geopoint.desktop") {
            assert!(dir.ends_with("com.geopoint.desktop"), "{}", dir.display());
        }
    }

    #[test]
    fn an_empty_or_missing_log_is_absent_rather_than_empty_text() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(last_attempt(&dir.path().join("startup.log"), 40), None);
        let empty = dir.path().join("startup.log");
        fs::write(&empty, "").unwrap();
        assert_eq!(last_attempt(&empty, 40), None);
    }

    #[test]
    fn a_reached_window_loop_reads_as_success() {
        let text = "2026-11-24 22:00:00 UTC +000001ms  start        launch\n\
                    2026-11-24 22:00:00 UTC +000900ms  ready        event loop is running\n\
                    2026-11-24 22:10:00 UTC +600000ms  exit         clean exit\n";
        assert!(reached_window(text));
    }

    #[test]
    fn a_large_log_rotates_once_and_starts_over() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("startup.log");
        fs::write(&path, vec![b'x'; MAX_BYTES as usize + 1]).unwrap();
        rotate_if_large(&path);

        assert!(!path.exists());
        assert!(dir.path().join("startup.1.log").exists());
        // The next launch appends to a fresh file instead of the archive.
        let log = StartupLog::open(dir.path());
        log.note("start", "fresh");
        assert!(read(&log.path().unwrap()).contains("fresh"));
    }
}
