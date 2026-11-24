//! Checks for the first-run diagnostics panel.
//!
//! A windowed build can start on someone else's machine and then behave oddly
//! for reasons that leave no message: a WebView2 runtime that is missing or too
//! old, a library folder that antivirus or OneDrive blocks, a disk too full for
//! the next import, a crash the user did not see. None of that is reportable,
//! so this module checks it and writes one short text file that can be sent
//! instead of a screenshot.
//!
//! Everything here is plain filesystem and environment inspection: no network,
//! no map data, and the report stays on the computer that wrote it.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::{clock, startup};

/// Free space below which an import of a useful KMZ will fail.
pub const MINIMUM_FREE: u64 = 256 * 1024 * 1024;
/// Free space a 500 MB KMZ wants for decoding, indexing and validation.
pub const WARN_FREE: u64 = 3 * 1024 * 1024 * 1024;

/// What Windows says about the WebView2 runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebView2 {
    /// Installed, with the version the Edge updater registered or the newest
    /// folder found under Program Files.
    Present(String),
    /// Neither the registry keys nor the install folder exist.
    Missing,
    /// The check itself could not run; the report says why rather than
    /// pretending the runtime is absent.
    Unknown(String),
    /// Not a Windows build, so there is nothing to check.
    NotWindows,
}

/// The Windows edition and build, which is the first thing to know when a
/// WebView2 or file-permission problem only happens on some machines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OsInfo {
    pub name: String,
    pub version: Option<String>,
    pub build: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Space {
    pub free: u64,
    pub total: u64,
}

/// Counts the shell already has from the open library.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LibraryFacts {
    pub datasets: usize,
    pub features: i64,
    pub index_bytes: u64,
    pub originals_bytes: u64,
    /// True when an import holds the library and the counts could not be read.
    pub locked: bool,
}

/// How a check came out, in the three levels the panel colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Ok,
    Warn,
    Bad,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Ok => "ok",
            Level::Warn => "warn",
            Level::Bad => "bad",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub label: &'static str,
    pub level: Level,
    pub detail: String,
}

/// One collected snapshot. Built by [`collect`], rendered by [`report`].
#[derive(Debug, Clone)]
pub struct Diagnostics {
    pub version: String,
    pub arch: String,
    pub time: String,
    pub os: OsInfo,
    pub webview2: WebView2,
    pub data_root: PathBuf,
    pub library_root: PathBuf,
    pub logs_dir: PathBuf,
    pub data_writable: Result<(), String>,
    pub library_writable: Result<(), String>,
    pub space: Option<Space>,
    pub facts: LibraryFacts,
    pub crash_reports: Vec<(String, u64)>,
    pub latest_crash: Option<String>,
    /// The last launch as recorded in `logs/startup.log`, last attempt only.
    pub startup_log: Option<String>,
    pub startup_path: PathBuf,
}

impl Diagnostics {
    /// Every check, in the order the panel and the report show them.
    pub fn checks(&self) -> Vec<Check> {
        let out = vec![
            Check {
                label: "WebView2 runtime",
                level: match &self.webview2 {
                    WebView2::Present(_) => Level::Ok,
                    WebView2::Missing => Level::Bad,
                    WebView2::Unknown(_) | WebView2::NotWindows => Level::Warn,
                },
                detail: match &self.webview2 {
                    WebView2::Present(v) => {
                        format!("version {v}. GeoPoint is drawing its window on this runtime now.")
                    }
                    WebView2::Missing => "not found in the registry or Program Files. \
                         GeoPoint needs the WebView2 runtime to show a window; install \
                         the Evergreen runtime from Microsoft and start GeoPoint again."
                        .to_string(),
                    WebView2::Unknown(why) => format!("could not be checked: {why}"),
                    WebView2::NotWindows => {
                        "this is not a Windows build, so there is nothing to check".to_string()
                    }
                },
            },
            Check {
                label: "App data folder",
                level: level_of(&self.data_writable),
                detail: folder_detail(&self.data_root, &self.data_writable),
            },
            Check {
                label: "Library folder",
                level: level_of(&self.library_writable),
                detail: folder_detail(&self.library_root, &self.library_writable),
            },
            match self.space {
                Some(space) => space_check(space.free, space.total),
                None => Check {
                    label: "Free space",
                    level: Level::Warn,
                    detail: format!("could not be read for {}", self.library_root.display()),
                },
            },
            if self.crash_reports.is_empty() {
                Check {
                    label: "Crash reports",
                    level: Level::Ok,
                    detail: "none recorded by this installation".to_string(),
                }
            } else {
                Check {
                    label: "Crash reports",
                    level: Level::Warn,
                    detail: format!(
                        "{} in {}. The newest is copied into the report.",
                        plural(self.crash_reports.len(), "report"),
                        self.logs_dir.display()
                    ),
                }
            },
            match &self.startup_log {
                None => Check {
                    label: "Last start",
                    level: Level::Warn,
                    detail: format!(
                        "nothing recorded in {} — this build may not have logged a launch",
                        self.startup_path.display()
                    ),
                },
                Some(text) if startup::reached_window(text) => Check {
                    label: "Last start",
                    level: Level::Ok,
                    detail: "reached the window loop; the attempt is in the report".to_string(),
                },
                Some(_) => Check {
                    label: "Last start",
                    level: Level::Warn,
                    detail: "the last launch stopped before the window opened — that attempt is \
                             in the report, and is the thing worth sending"
                        .to_string(),
                },
            },
            if self.facts.locked {
                Check {
                    label: "Library",
                    level: Level::Warn,
                    detail: "an import is running, so the counts below come from disk only"
                        .to_string(),
                }
            } else {
                Check {
                    label: "Library",
                    level: Level::Ok,
                    detail: format!(
                        "{}, {} features",
                        plural(self.facts.datasets, "dataset"),
                        thousands(self.facts.features)
                    ),
                }
            },
        ];
        out
    }

    /// The worst level, so the UI can summarise in one word.
    pub fn overall(&self) -> Level {
        let mut worst = Level::Ok;
        for check in self.checks() {
            worst = match (worst, check.level) {
                (Level::Bad, _) | (_, Level::Bad) => Level::Bad,
                (Level::Warn, _) | (_, Level::Warn) => Level::Warn,
                _ => Level::Ok,
            };
        }
        worst
    }
}

/// Inspect the machine and the two folders GeoPoint uses.
pub fn collect(data_root: &Path, library_root: &Path, facts: LibraryFacts) -> Diagnostics {
    let logs_dir = data_root.join("logs");
    let crash_reports = crash_reports(&logs_dir);
    let latest_crash = crash_reports
        .last()
        .and_then(|(name, _)| fs::read_to_string(logs_dir.join(name)).ok())
        .map(|text| first_lines(&text, 18));
    let startup_path = logs_dir.join("startup.log");
    let startup_log = startup::last_attempt(&startup_path, 40);
    Diagnostics {
        version: env!("CARGO_PKG_VERSION").to_string(),
        arch: std::env::consts::ARCH.to_string(),
        time: clock::utc_now(),
        os: os_info(),
        webview2: webview2(),
        data_root: data_root.to_path_buf(),
        library_root: library_root.to_path_buf(),
        logs_dir,
        data_writable: check_writable(data_root),
        library_writable: check_writable(library_root),
        space: space_of(library_root),
        facts,
        crash_reports,
        latest_crash,
        startup_log,
        startup_path,
    }
}

/// The one-page report. Plain text on purpose: it pastes into a message, and
/// it opens in Notepad on any Windows machine.
pub fn report(d: &Diagnostics) -> String {
    let mut text = String::new();
    text.push_str("GeoPoint diagnostics\n");
    text.push_str("====================\n\n");
    text.push_str(&format!(
        "GeoPoint {} ({})    written {}\n",
        d.version, d.arch, d.time
    ));
    text.push_str(&format!("{}\n", os_line(&d.os)));
    text.push_str(&format!(
        "WebView2 runtime: {}\n\n",
        match &d.webview2 {
            WebView2::Present(v) => v.clone(),
            WebView2::Missing => "NOT FOUND".to_string(),
            WebView2::Unknown(why) => format!("unknown ({why})"),
            WebView2::NotWindows => "not applicable".to_string(),
        }
    ));

    text.push_str("Folders\n");
    text.push_str(&format!("  app data  {}\n", d.data_root.display()));
    text.push_str(&format!("  library   {}\n", d.library_root.display()));
    text.push_str(&format!(
        "  logs      {} ({})\n",
        d.logs_dir.display(),
        plural(d.crash_reports.len(), "file")
    ));
    text.push_str(&format!(
        "  free      {}\n\n",
        match d.space {
            Some(s) => format!("{} of {}", human_bytes(s.free), human_bytes(s.total)),
            None => "unknown".to_string(),
        }
    ));

    text.push_str("Library\n");
    if d.facts.locked {
        text.push_str("  counts unavailable while an import runs\n");
    } else {
        text.push_str(&format!(
            "  {} and {} features\n",
            plural(d.facts.datasets, "dataset"),
            thousands(d.facts.features)
        ));
    }
    text.push_str(&format!(
        "  index {}, originals {}\n\n",
        human_bytes(d.facts.index_bytes),
        human_bytes(d.facts.originals_bytes)
    ));

    text.push_str("Checks\n");
    for check in d.checks() {
        text.push_str(&format!(
            "  [{:<4}] {} — {}\n",
            check.level.as_str(),
            check.label,
            check.detail
        ));
    }

    text.push_str("\nMost recent crash report\n");
    text.push_str("------------------------\n");
    match &d.latest_crash {
        Some(crash) => {
            if let Some((name, _)) = d.crash_reports.last() {
                text.push_str(&format!("{name}\n"));
            }
            text.push_str(crash);
            if !crash.ends_with('\n') {
                text.push('\n');
            }
        }
        None => text.push_str("none — this installation has not crashed\n"),
    }

    text.push_str("\nLast startup attempt\n");
    text.push_str("--------------------\n");
    match &d.startup_log {
        Some(attempt) => text.push_str(attempt),
        None => text.push_str(&format!(
            "nothing recorded in {}\n",
            d.startup_path.display()
        )),
    }

    text.push_str(
        "\nNot covered by this report: whether an import is fast enough, whether an\n\
         export opens in Google Earth, and anything about the KMZ itself. Those\n\
         need a real file on a Windows desktop.\n\n\
         This file stayed on this computer. GeoPoint never sends it anywhere.\n",
    );
    text
}

/// Write the report where the user can find it, with the fallbacks that keep a
/// blocked library folder from losing the report.
pub fn write_report(preferred: &Path, fallback: &Path, text: &str) -> std::io::Result<PathBuf> {
    let name = format!(
        "geopoint-diagnostics-{}.txt",
        clock::utc_stamp(clock::now_secs()).0
    );
    let mut last = None;
    for dir in [preferred, fallback] {
        if check_writable(dir).is_err() {
            continue;
        }
        let path = dir.join(&name);
        match crate::write_atomic(&path, text.as_bytes()) {
            Ok(()) => return Ok(path),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("no folder accepted the diagnostics report")))
}

/// Prove the folder accepts a file by writing and reading one back.
///
/// This is the check antivirus "controlled folder access", OneDrive placeholder
/// folders and read-only drives fail, and none of them report anything useful
/// at import time.
pub fn check_writable(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("could not create it: {e}"))?;
    let probe = dir.join(".geopoint-write-test");
    let result = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&probe)?;
        file.write_all(b"geopoint")?;
        file.sync_all()?;
        drop(file);
        if fs::read(&probe)? != b"geopoint" {
            return Err(std::io::Error::other("the file read back changed"));
        }
        Ok(())
    })();
    let _ = fs::remove_file(&probe);
    result.map_err(|e| e.to_string())
}

/// Free and total space of the volume holding `dir`, when it can be read.
pub fn space_of(dir: &Path) -> Option<Space> {
    let free = fs4::available_space(dir).ok()?;
    let total = fs4::total_space(dir).ok()?;
    Some(Space { free, total })
}

/// The free-space check on its own, so its thresholds can be tested without
/// filling a disk.
pub fn space_check(free: u64, total: u64) -> Check {
    let detail = if total > 0 {
        format!("{} free of {}", human_bytes(free), human_bytes(total))
    } else {
        format!("{} free", human_bytes(free))
    };
    if free < MINIMUM_FREE {
        Check {
            label: "Free space",
            level: Level::Bad,
            detail: format!(
                "{detail} — too little to import anything. Free some space on that drive."
            ),
        }
    } else if free < WARN_FREE {
        Check {
            label: "Free space",
            level: Level::Warn,
            detail: format!(
                "{detail} — a 500 MB KMZ needs about 3.2 GB while it is decoded and \
                 validated. Smaller files are fine."
            ),
        }
    } else {
        Check {
            label: "Free space",
            level: Level::Ok,
            detail,
        }
    }
}

/// Crash reports in `logs`, oldest first, by the count in their names.
pub fn crash_reports(logs: &Path) -> Vec<(String, u64)> {
    let mut out: Vec<(String, u64)> = match fs::read_dir(logs) {
        Ok(entries) => entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !name.starts_with("crash-") || !name.ends_with(".txt") {
                    return None;
                }
                Some((name, entry.metadata().ok().map(|m| m.len()).unwrap_or(0)))
            })
            .collect(),
        Err(_) => Vec::new(),
    };
    // `crash-<nanoseconds>-<attempt>.txt` sorts chronologically once the fixed
    // prefix is stripped and the stamps are compared as numbers.
    out.sort_by_key(|(name, _)| stamp_of(name));
    out
}

fn stamp_of(name: &str) -> u128 {
    name.trim_start_matches("crash-")
        .split('-')
        .next()
        .and_then(|s| s.parse::<u128>().ok())
        .unwrap_or(0)
}

fn first_lines(text: &str, limit: usize) -> String {
    let mut out = String::new();
    for line in text.lines().take(limit) {
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn level_of(result: &Result<(), String>) -> Level {
    match result {
        Ok(()) => Level::Ok,
        Err(_) => Level::Bad,
    }
}

fn folder_detail(path: &Path, result: &Result<(), String>) -> String {
    match result {
        Ok(()) => format!("{} accepted a test file", path.display()),
        Err(e) => format!("{} — {e}", path.display()),
    }
}

/// Six-figure feature totals grouped, so "523671" reads as 523,671.
fn thousands(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    if n < 0 {
        format!("-{out}")
    } else {
        out
    }
}

fn plural(n: usize, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}

/// Byte count in the units the rest of the UI uses.
pub fn human_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} B")
    } else if b < KB * KB {
        format!("{:.1} KB", b / KB)
    } else if b < KB * KB * KB {
        format!("{:.1} MB", b / (KB * KB))
    } else {
        format!("{:.2} GB", b / (KB * KB * KB))
    }
}

fn os_line(os: &OsInfo) -> String {
    let mut line = os.name.clone();
    if let Some(version) = &os.version {
        line.push(' ');
        line.push_str(version);
    }
    if let Some(build) = &os.build {
        line.push_str(&format!(", build {build}"));
    }
    line
}

/* -------------------------------------------------------------------------
 * Machine probes. The Windows ones shell out to `reg.exe` and read Program
 * Files instead of linking the registry API: the parsing is tested on any
 * machine, and a probe that cannot run says so instead of guessing.
 * ---------------------------------------------------------------------- */

/// The WebView2 runtime this build uses.
pub fn webview2() -> WebView2 {
    probe_webview2()
}

#[cfg(windows)]
fn probe_webview2() -> WebView2 {
    // The Evergreen runtime registers itself under the Edge updater, once in
    // the 32-bit view of HKLM, once in the native view, and once per user for
    // a per-user install. Any of them is the runtime Tauri will use.
    const CLIENT: &str = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
    let keys = [
        format!(r"HKLM\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{CLIENT}"),
        format!(r"HKLM\SOFTWARE\Microsoft\EdgeUpdate\Clients\{CLIENT}"),
        format!(r"HKCU\Software\Microsoft\EdgeUpdate\Clients\{CLIENT}"),
    ];
    let mut problem = None;
    for key in &keys {
        match reg_value(key, "pv") {
            Ok(Some(version)) if !version.trim().is_empty() => {
                return WebView2::Present(version.trim().to_string());
            }
            Ok(_) => {}
            Err(e) => problem = Some(e),
        }
    }
    if let Some(version) = installed_webview2_version() {
        return WebView2::Present(version);
    }
    match problem {
        // The keys were readable and did not have the runtime: that is a real
        // "missing", and it is the one worth acting on.
        None => WebView2::Missing,
        Some(e) => WebView2::Unknown(e),
    }
}

#[cfg(not(windows))]
fn probe_webview2() -> WebView2 {
    WebView2::NotWindows
}

#[cfg(windows)]
fn installed_webview2_version() -> Option<String> {
    // A fixed-version (non-Evergreen) deployment is not in the registry; its
    // folder is the only trace.
    let base =
        std::env::var_os("ProgramFiles(x86)").or_else(|| std::env::var_os("ProgramFiles"))?;
    let app = PathBuf::from(base)
        .join("Microsoft")
        .join("EdgeWebView")
        .join("Application");
    let mut versions: Vec<(Vec<u32>, String)> = fs::read_dir(app)
        .ok()?
        .flatten()
        .filter(|entry| entry.path().join("msedgewebview2.exe").is_file())
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let parts: Option<Vec<u32>> = name.split('.').map(|p| p.parse().ok()).collect();
            parts.map(|p| (p, name))
        })
        .collect();
    versions.sort();
    versions.pop().map(|(_, name)| name)
}

#[cfg(windows)]
fn reg_query(key: &str, name: &str) -> Result<Option<String>, String> {
    let output = std::process::Command::new("reg.exe")
        .args(["query", key, "/v", name])
        .output()
        .map_err(|e| format!("could not run reg.exe: {e}"))?;
    if !output.status.success() {
        // A missing key and a missing value both exit non-zero; both mean
        // "nothing registered here", not a broken check.
        return Ok(None);
    }
    Ok(Some(String::from_utf8_lossy(&output.stdout).into_owned()))
}

#[cfg(windows)]
fn reg_value(key: &str, name: &str) -> Result<Option<String>, String> {
    Ok(reg_query(key, name)?.and_then(|text| parse_reg_value(&text, name)))
}

/// The revision (`UBR`) is a `REG_DWORD`, not a string: reading it as one is
/// what turns "build 26100" into "build 26100.2314".
#[cfg(windows)]
fn reg_dword(key: &str, name: &str) -> Result<Option<u32>, String> {
    Ok(reg_query(key, name)?.and_then(|text| parse_reg_dword(&text, name)))
}

/// Pull one value out of `reg query` output.
///
/// The layout is one indented line per value, `<name> <type> <data>`, and value
/// names never contain spaces, so splitting is enough. Only strings carry the
/// versions this module wants.
pub fn parse_reg_value(output: &str, name: &str) -> Option<String> {
    for line in output.lines() {
        let mut fields = line.split_whitespace();
        if fields.next() != Some(name) {
            continue;
        }
        let kind = fields.next()?;
        if kind != "REG_SZ" && kind != "REG_EXPAND_SZ" {
            continue;
        }
        let data: Vec<&str> = fields.collect();
        if data.is_empty() {
            continue;
        }
        return Some(data.join(" "));
    }
    None
}

/// Pull a `REG_DWORD` out of `reg query` output.
///
/// `reg` prints these in hex — `    UBR    REG_DWORD    0x4a3f` — so the digits
/// after `0x` are hex, and a value printed without the prefix is decimal. The
/// result is the number, not the text: it is formatted back with a dot.
pub fn parse_reg_dword(output: &str, name: &str) -> Option<u32> {
    for line in output.lines() {
        let mut fields = line.split_whitespace();
        if fields.next() != Some(name) || fields.next() != Some("REG_DWORD") {
            continue;
        }
        let data = fields.next()?;
        let (radix, digits) = match data.strip_prefix("0x").or_else(|| data.strip_prefix("0X")) {
            Some(hex) => (16, hex),
            None => (10, data),
        };
        return u32::from_str_radix(digits, radix).ok();
    }
    None
}

/// The Windows edition and build, read from the same registry key Settings
/// shows as "Windows specifications".
pub fn os_info() -> OsInfo {
    os_probe()
}

#[cfg(windows)]
fn os_probe() -> OsInfo {
    const KEY: &str = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let mut name = reg_value(KEY, "ProductName")
        .ok()
        .flatten()
        .unwrap_or_else(|| "Windows".to_string());
    let build = reg_value(KEY, "CurrentBuild").ok().flatten();
    let ubr = reg_dword(KEY, "UBR").ok().flatten();
    let version = reg_value(KEY, "DisplayVersion").ok().flatten();
    // Windows 11 keeps reporting "Windows 10 Pro" in ProductName; the build
    // number is the reliable discriminator.
    let build_number = build
        .as_deref()
        .and_then(|b| b.parse::<u32>().ok())
        .unwrap_or(0);
    if build_number >= 22_000 {
        name = name.replace("Windows 10", "Windows 11");
    }
    OsInfo {
        name,
        version,
        build: match (build, ubr) {
            (Some(b), Some(u)) => Some(format!("{b}.{u}")),
            (Some(b), None) => Some(b),
            _ => None,
        },
    }
}

#[cfg(not(windows))]
fn os_probe() -> OsInfo {
    OsInfo {
        name: std::env::consts::OS.to_string(),
        version: None,
        build: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(datasets: usize, features: i64) -> LibraryFacts {
        LibraryFacts {
            datasets,
            features,
            index_bytes: 12_582_912,
            originals_bytes: 92_274_688,
            locked: false,
        }
    }

    fn sample(dir: &Path) -> Diagnostics {
        collect(dir, dir, facts(2, 14_301))
    }

    #[test]
    fn a_healthy_folder_is_writable_and_a_file_path_is_not() {
        let dir = tempfile::tempdir().unwrap();
        assert!(check_writable(dir.path()).is_ok());
        // The probe must not stay behind.
        assert!(!dir.path().join(".geopoint-write-test").exists());

        let file = dir.path().join("not-a-folder");
        fs::write(&file, b"x").unwrap();
        assert!(check_writable(&file).is_err());
    }

    #[test]
    fn the_report_names_the_version_folders_and_counts() {
        let dir = tempfile::tempdir().unwrap();
        let text = report(&sample(dir.path()));

        assert!(text.contains(&format!("GeoPoint {}", env!("CARGO_PKG_VERSION"))));
        assert!(text.contains(dir.path().to_str().unwrap()));
        assert!(text.contains("2 datasets"));
        assert!(text.contains("14,301 features"), "{text}");
        assert!(text.contains("12.0 MB"), "{text}");
        assert!(text.contains("accepted a test file"));
        assert!(text.contains("none — this installation has not crashed"));
        // The report must admit what it cannot see.
        assert!(text.contains("Not covered by this report"));
    }

    #[test]
    fn a_crash_report_is_summarised_and_attached() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("logs");
        fs::create_dir_all(&logs).unwrap();
        fs::write(
            logs.join("crash-1700000000000000000-0.txt"),
            "GeoPoint crash report\nmessage: the map exploded\nstack\n",
        )
        .unwrap();

        let d = collect(dir.path(), dir.path(), facts(1, 5));
        let text = report(&d);
        assert!(text.contains("crash-1700000000000000000-0.txt"), "{text}");
        assert!(text.contains("the map exploded"));
        assert!(text.contains("[warn] Crash reports"), "{text}");
        assert_eq!(d.overall(), Level::Warn);
    }

    #[test]
    fn a_blocked_folder_makes_the_overall_check_bad() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("library-missing");
        fs::write(&file, b"x").unwrap();
        let mut d = collect(dir.path(), &file, facts(0, 0));
        // collect() created the data root, so only the library is broken.
        assert!(d.library_writable.is_err());
        assert_eq!(d.overall(), Level::Bad);
        let text = report(&d);
        assert!(text.contains("[bad ] Library folder"), "{text}");
        // Sanity: the good folder is still reported as good.
        assert!(d.data_writable.is_ok());
        d.facts.datasets = 9;
    }

    #[test]
    fn a_locked_library_says_so_instead_of_reporting_zero() {
        let dir = tempfile::tempdir().unwrap();
        let locked = LibraryFacts {
            locked: true,
            ..facts(0, 0)
        };
        let d = collect(dir.path(), dir.path(), locked);
        let text = report(&d);
        assert!(
            text.contains("counts unavailable while an import runs"),
            "{text}"
        );
        let check = d
            .checks()
            .into_iter()
            .find(|c| c.label == "Library")
            .unwrap();
        assert_eq!(check.level, Level::Warn);
    }

    #[test]
    fn free_space_levels_match_what_an_import_needs() {
        assert_eq!(space_check(50 * 1024 * 1024, 0).level, Level::Bad);
        assert_eq!(space_check(WARN_FREE - 1, WARN_FREE).level, Level::Warn);
        assert_eq!(space_check(WARN_FREE, WARN_FREE).level, Level::Ok);

        let bad = space_check(1, 0);
        assert!(
            bad.detail.contains("too little to import"),
            "{}",
            bad.detail
        );
        let warn = space_check(WARN_FREE - 1, WARN_FREE);
        assert!(warn.detail.contains("3.2 GB"), "{}", warn.detail);
    }

    #[test]
    fn counts_are_grouped_for_reading() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1_000), "1,000");
        assert_eq!(thousands(14_301), "14,301");
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(thousands(-4_200), "-4,200");
    }

    #[test]
    fn bytes_read_as_the_units_a_person_uses() {
        assert_eq!(human_bytes(0), "0 B");
        assert_eq!(human_bytes(512), "512 B");
        assert_eq!(human_bytes(1536), "1.5 KB");
        assert_eq!(human_bytes(12 * 1024 * 1024), "12.0 MB");
        assert_eq!(human_bytes(3 * 1024 * 1024 * 1024), "3.00 GB");
    }

    #[test]
    fn reg_query_output_yields_the_version_and_nothing_else() {
        let output = "\r\nHKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Microsoft\\EdgeUpdate\\Clients\\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}\r\n    pv    REG_SZ    131.0.2903.112\r\n\r\n";
        assert_eq!(
            parse_reg_value(output, "pv").as_deref(),
            Some("131.0.2903.112")
        );
        // A DWORD or another value name must not be mistaken for the version.
        let other = "    pv    REG_DWORD    0x1\r\n    Name    REG_SZ    Edge\r\n";
        assert_eq!(parse_reg_value(other, "pv"), None);
        assert_eq!(parse_reg_value("", "pv"), None);
    }

    #[test]
    fn the_report_prefers_the_library_and_falls_back_when_it_is_blocked() {
        let good = tempfile::tempdir().unwrap();
        let blocked = good.path().join("blocked");
        fs::write(&blocked, b"x").unwrap();

        let path = write_report(&blocked, good.path(), "report body").unwrap();
        assert_eq!(path.parent(), Some(good.path()));
        assert_eq!(fs::read_to_string(&path).unwrap(), "report body");
        assert!(path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("geopoint-diagnostics-"));

        // And the preferred folder is used when it works.
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let path = write_report(first.path(), second.path(), "x").unwrap();
        assert_eq!(path.parent(), Some(first.path()));
    }

    #[test]
    fn a_report_is_never_left_half_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_report(dir.path(), dir.path(), "complete").unwrap();
        let leftovers: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".part"))
            .collect();
        assert!(leftovers.is_empty());
        assert_eq!(fs::read_to_string(path).unwrap(), "complete");
    }

    #[test]
    fn a_build_string_includes_the_revision() {
        let line = os_line(&OsInfo {
            name: "Windows 11 Pro".to_string(),
            version: Some("24H2".to_string()),
            build: Some("26100.2314".to_string()),
        });
        assert_eq!(line, "Windows 11 Pro 24H2, build 26100.2314");
    }

    #[test]
    fn a_reg_dword_is_read_as_a_number() {
        // `reg query` prints DWORDs in hex, padded to eight digits.
        let output = "\r\nHKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\r\n    UBR    REG_DWORD    0x00004a3f\r\n\r\n";
        assert_eq!(parse_reg_dword(output, "UBR"), Some(19007));
        // The short form, a decimal, and the string parser must not be fooled.
        assert_eq!(
            parse_reg_dword("    UBR    REG_DWORD    0x4a3f\n", "UBR"),
            Some(19007)
        );
        assert_eq!(
            parse_reg_dword("    UBR    REG_DWORD    19007\n", "UBR"),
            Some(19007)
        );
        assert_eq!(parse_reg_dword("    UBR    REG_SZ    19007\n", "UBR"), None);
        assert_eq!(parse_reg_dword("", "UBR"), None);
        assert_eq!(
            parse_reg_value("    UBR    REG_DWORD    0x4a3f\n", "UBR"),
            None
        );
    }

    #[test]
    fn the_report_carries_the_last_startup_attempt() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("logs");
        fs::create_dir_all(&logs).unwrap();
        fs::write(
            logs.join("startup.log"),
            "2026-11-24 22:00:00 UTC +000001ms  start        GeoPoint 0.1.2\n\
             2026-11-24 22:00:00 UTC +000003ms  data-dir     C:\\\\Users\\\\me\\\\AppData\n\
             2026-11-24 22:00:00 UTC +000009ms  lock         acquired\n",
        )
        .unwrap();

        let d = collect(dir.path(), dir.path(), facts(0, 0));
        let text = report(&d);
        assert!(text.contains("Last startup attempt"), "{text}");
        assert!(text.contains("lock         acquired"), "{text}");
        assert!(text.contains("start        GeoPoint"), "{text}");

        let check = d
            .checks()
            .into_iter()
            .find(|c| c.label == "Last start")
            .unwrap();
        assert_eq!(check.level, Level::Warn);
        assert!(
            check.detail.contains("stopped before the window"),
            "{}",
            check.detail
        );
    }
}
