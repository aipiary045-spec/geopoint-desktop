//! Export jobs must report how far they have got and stop when asked, without
//! leaving a file that looks finished.

mod common;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use geopoint_app::area::{Area, ExportMode};
use geopoint_app::{ExportPhase, Library, LibraryError};
use geopoint_core::search::Circle;

/// Enough features to cross both a 256-row progress step and a 400-feature
/// load chunk, so neither granularity can hide a bug.
const FEATURES: usize = 600;

fn kml() -> String {
    let mut text = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2"><Document><name>Many</name>
<Folder><name>Points</name>"#,
    );
    for i in 0..FEATURES {
        let lon = (i % 30) as f64 * 0.0005;
        let lat = (i / 30) as f64 * 0.0005;
        text.push_str(&format!(
            "<Placemark><name>Point {i}</name><Point><coordinates>{lon},{lat},0</coordinates></Point></Placemark>"
        ));
    }
    text.push_str("</Folder></Document></kml>");
    text
}

fn library() -> (tempfile::TempDir, Library, i64) {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("input.kmz");
    common::make_kmz(&src, &kml());
    let mut lib = Library::open(&dir.path().join("library")).unwrap();
    let imported = lib.import(&src, Some("Many")).unwrap();
    (dir, lib, imported.dataset_id)
}

/// An area that holds every feature in the fixture.
fn circle() -> Area {
    Area::Circle(Circle {
        lon: 0.005,
        lat: 0.005,
        radius_m: 2_000.0,
    })
}

fn assert_no_file(path: &Path) {
    assert!(!path.exists(), "a cancelled export left {}", path.display());
    assert!(
        !path.with_extension("part").exists(),
        "a cancelled export left the temporary file beside {}",
        path.display()
    );
}

#[test]
fn csv_reports_progress_that_reaches_the_total() {
    let (dir, lib, dataset) = library();
    let selection = lib.prepare_export(dataset, &circle()).unwrap();
    assert_eq!(selection.features(), FEATURES);

    let never = AtomicBool::new(false);
    let mut seen = Vec::new();
    let out = dir.path().join("all.csv");
    let report = lib
        .export_selection_csv_with(&selection, &out, &never, &mut |p| seen.push(p))
        .unwrap();

    assert_eq!(report.rows, FEATURES);
    assert!(!seen.is_empty());
    assert!(seen.iter().all(|p| p.phase == ExportPhase::Writing));
    assert!(
        seen.windows(2).all(|w| w[1].done >= w[0].done),
        "progress went backwards"
    );
    let last = seen.last().unwrap();
    assert_eq!(last.done, FEATURES);
    assert_eq!(last.total, FEATURES);
    let text = std::fs::read_to_string(&out).unwrap();
    assert_eq!(
        text.lines().count(),
        FEATURES + 1,
        "header plus one row each"
    );
}

#[test]
fn cancelling_csv_leaves_no_file() {
    let (dir, lib, dataset) = library();
    let selection = lib.prepare_export(dataset, &circle()).unwrap();
    let out = dir.path().join("cancelled.csv");
    let cancel = AtomicBool::new(false);

    let result = lib.export_selection_csv_with(&selection, &out, &cancel, &mut |p| {
        if p.done >= 256 {
            // Stand-in for the user pressing Cancel while it runs.
            cancel.store(true, Ordering::Relaxed);
        }
    });

    assert!(matches!(result, Err(LibraryError::Cancelled)), "{result:?}");
    assert_no_file(&out);
}

#[test]
fn cancelling_the_workbook_leaves_no_file() {
    let (dir, lib, dataset) = library();
    let selection = lib.prepare_export(dataset, &circle()).unwrap();
    let out = dir.path().join("cancelled.xlsx");
    let cancel = AtomicBool::new(false);

    let result = lib.export_selection_xlsx_with(&selection, &out, &cancel, &mut |p| {
        if p.done >= 256 {
            cancel.store(true, Ordering::Relaxed);
        }
    });

    assert!(matches!(result, Err(LibraryError::Cancelled)), "{result:?}");
    assert_no_file(&out);
}

#[test]
fn cancelling_the_pdf_leaves_no_file() {
    let (dir, lib, dataset) = library();
    let selection = lib.prepare_export(dataset, &circle()).unwrap();
    let out = dir.path().join("cancelled.pdf");
    let cancel = AtomicBool::new(false);

    let result = lib.export_selection_pdf_with(&selection, &out, &cancel, &mut |p| {
        if p.done >= 256 {
            cancel.store(true, Ordering::Relaxed);
        }
    });

    assert!(matches!(result, Err(LibraryError::Cancelled)), "{result:?}");
    assert_no_file(&out);
}

#[test]
fn cancelling_the_kmz_stops_between_load_chunks() {
    let (dir, lib, dataset) = library();
    let out = dir.path().join("cancelled.kmz");
    let cancel = AtomicBool::new(false);

    let result = lib.export_area_cancellable(
        dataset,
        &circle(),
        ExportMode::WholeFeatures,
        &out,
        None,
        &cancel,
        &mut |p| {
            if p.done >= 400 {
                // The next 400-feature load chunk is never fetched.
                cancel.store(true, Ordering::Relaxed);
            }
        },
    );

    assert!(
        matches!(
            result,
            Err(geopoint_app::area::AreaError::Library(
                LibraryError::Cancelled
            ))
        ),
        "{result:?}"
    );
    assert_no_file(&out);
}

#[test]
fn a_cancelled_export_does_not_touch_an_earlier_file() {
    let (dir, lib, dataset) = library();
    let selection = lib.prepare_export(dataset, &circle()).unwrap();
    let out = dir.path().join("previous.csv");
    std::fs::write(&out, "an earlier export").unwrap();

    let cancel = AtomicBool::new(false);
    let result = lib.export_selection_csv_with(&selection, &out, &cancel, &mut |p| {
        if p.done >= 256 {
            cancel.store(true, Ordering::Relaxed);
        }
    });

    assert!(matches!(result, Err(LibraryError::Cancelled)), "{result:?}");
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "an earlier export");
}

#[test]
fn a_flag_set_before_the_job_starts_writes_nothing() {
    let (dir, lib, dataset) = library();
    let selection = lib.prepare_export(dataset, &circle()).unwrap();
    let out = dir.path().join("never.csv");
    let cancel = AtomicBool::new(true);

    let result = lib.export_selection_csv_with(&selection, &out, &cancel, &mut |_| {});

    assert!(matches!(result, Err(LibraryError::Cancelled)), "{result:?}");
    assert_no_file(&out);
}
