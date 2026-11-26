//! Measure a 100 000-feature workbook: wall time per phase and peak bytes the
//! process allocated, so Phase 6's "no OOM at 100k" criterion has a number.
//!
//! Run with:
//!
//! ```text
//! cargo run --release -p geopoint-app --bin bench_xlsx
//! ```
//!
//! It builds a synthetic KML in a temporary folder, imports it through the same
//! path as a user's file, selects everything, writes the XLSX workbook and
//! prints one line per phase. The allocator counter is deliberately measured
//! above each phase's own baseline, so the import does not hide the export.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use geopoint_app::area::Area;
use geopoint_app::Library;
use geopoint_core::search::Circle;

/// Features in the dataset and in the selection.
const FEATURES: usize = 100_000;
/// Points per KML folder; 1 000 keeps the document tree realistic.
const FOLDER_SIZE: usize = 1_000;

struct Counting;

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn grew(bytes: usize) {
    let current = CURRENT.fetch_add(bytes, Ordering::Relaxed) + bytes;
    PEAK.fetch_max(current, Ordering::Relaxed);
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = System.alloc(layout);
        if !p.is_null() {
            grew(layout.size());
        }
        p
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = System.alloc_zeroed(layout);
        if !p.is_null() {
            grew(layout.size());
        }
        p
    }

    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        System.dealloc(p, layout);
        CURRENT.fetch_sub(layout.size(), Ordering::Relaxed);
    }

    unsafe fn realloc(&self, p: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let np = System.realloc(p, layout, new_size);
        if !np.is_null() {
            if new_size >= layout.size() {
                grew(new_size - layout.size());
            } else {
                CURRENT.fetch_sub(layout.size() - new_size, Ordering::Relaxed);
            }
        }
        np
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Start a phase with its peak reset to what is already live.
fn phase_start() -> (Instant, usize) {
    let base = CURRENT.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    (Instant::now(), base)
}

/// Print one phase's wall time and how far its allocation peaked above the
/// bytes that were already live when it began.
fn phase_end(label: &str, (started, base): (Instant, usize)) -> Duration {
    let took = started.elapsed();
    let peak = PEAK.load(Ordering::Relaxed);
    println!(
        "{label}: {:.2} s, peak allocation {:.1} MB above its start ({:.1} MB live)",
        took.as_secs_f64(),
        (peak.saturating_sub(base)) as f64 / 1_048_576.0,
        base as f64 / 1_048_576.0,
    );
    took
}

fn kml(features: usize) -> String {
    let mut text = String::with_capacity(features * 240);
    text.push_str(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <kml xmlns=\"http://www.opengis.net/kml/2.2\"><Document><name>100k field</name>",
    );
    for i in 0..features {
        if i % FOLDER_SIZE == 0 {
            if i > 0 {
                text.push_str("</Folder>");
            }
            text.push_str(&format!(
                "<Folder><name>Block {}</name>",
                i / FOLDER_SIZE + 1
            ));
        }
        let lon = -4.0 + (i % 800) as f64 * 0.01;
        let lat = -2.0 + (i / 800) as f64 * 0.01;
        text.push_str(&format!(
            "<Placemark id=\"f{i}\"><name>Feature {i}</name>\
             <description>Valve {i} on the gathering line</description>\
             <ExtendedData><Data name=\"ref\"><value>{i}</value></Data></ExtendedData>\
             <Point><coordinates>{lon:.4},{lat:.4},0</coordinates></Point></Placemark>"
        ));
    }
    text.push_str("</Folder></Document></kml>");
    text
}

fn peak_rss_mb() -> Option<f64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            let kb: f64 = rest.trim().trim_end_matches(" kB").trim().parse().ok()?;
            return Some(kb / 1024.0);
        }
    }
    None
}

fn main() {
    let root = std::env::temp_dir().join(format!("geopoint-bench-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let source = root.join("field.kml");
    let library_root = root.join("library");
    let output = root.join("field.xlsx");

    let phase = phase_start();
    let text = kml(FEATURES);
    std::fs::write(&source, &text).unwrap();
    drop(text);
    phase_end("write 100k-row KML", phase);
    println!(
        "source: {:.1} MB",
        std::fs::metadata(&source).unwrap().len() as f64 / 1_048_576.0
    );

    let mut lib = Library::open(&library_root).unwrap();

    let phase = phase_start();
    let imported = lib.import(&source, Some("100k field")).unwrap();
    phase_end("import into the index", phase);
    assert_eq!(imported.features, FEATURES, "not every feature imported");

    let phase = phase_start();
    let selection = lib
        .prepare_export(
            imported.dataset_id,
            &Area::Circle(Circle {
                lon: 0.0,
                lat: -1.4,
                radius_m: 1_000_000.0,
            }),
        )
        .unwrap();
    phase_end("select and measure the area", phase);
    assert_eq!(
        selection.features(),
        FEATURES,
        "the area did not select every feature"
    );
    println!(
        "selection: {} features, {:.0} m², {:.0} m lines",
        selection.features(),
        selection.totals.area_m2,
        selection.totals.length_m
    );

    let phase = phase_start();
    let never = AtomicBool::new(false);
    let mut last = (0usize, 0usize);
    let report = lib
        .export_selection_xlsx_with(&selection, &output, &never, &mut |p| {
            last = (p.done, p.total);
        })
        .unwrap();
    phase_end("write the XLSX workbook", phase);
    println!("progress ended at {} of {} features", last.0, last.1);

    // Cancellation at scale: stop after half the rows and prove nothing is left.
    let stopped_output = root.join("cancelled.xlsx");
    let cancel = AtomicBool::new(false);
    let phase = phase_start();
    let stopped = lib.export_selection_xlsx_with(&selection, &stopped_output, &cancel, &mut |p| {
        if p.done >= FEATURES / 2 {
            cancel.store(true, Ordering::Relaxed);
        }
    });
    phase_end("cancel the 100k workbook halfway", phase);
    println!(
        "cancelled: {}, file left behind: {}",
        stopped.is_err(),
        stopped_output.exists()
    );
    assert_eq!(report.features, FEATURES);
    assert_eq!(report.attributes, FEATURES, "one attribute per feature");
    assert_eq!(report.folders, FEATURES / FOLDER_SIZE);

    println!(
        "workbook: {:.1} MB, {} feature rows, {} attribute rows, {} folders, {} sheets",
        std::fs::metadata(&output).unwrap().len() as f64 / 1_048_576.0,
        report.features,
        report.attributes,
        report.folders,
        report.sheets.len()
    );
    if let Some(rss) = peak_rss_mb() {
        println!("process peak RSS (all phases): {rss:.1} MB");
    }

    let _ = std::fs::remove_dir_all(&root);
}
