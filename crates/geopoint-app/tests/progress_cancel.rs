//! Progress phases and cancellation at the library boundary.

mod common;

use std::sync::atomic::AtomicBool;

use common::make_kmz;
use geopoint_app::area::{Area, ExportMode};
use geopoint_app::{ExportPhase, ImportPhase, Library, LibraryError};
use geopoint_core::search::Circle;

const KML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2"><Document>
  <Placemark id="a"><name>Shed</name><Point><coordinates>0,0,0</coordinates></Point></Placemark>
  <Placemark id="b"><name>Barn</name><Point><coordinates>0.01,0.01,0</coordinates></Point></Placemark>
</Document></kml>
"#;

#[test]
fn import_reports_each_phase_and_the_feature_count() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("input.kmz");
    make_kmz(&src, KML);
    let total = std::fs::metadata(&src).unwrap().len();
    let mut lib = Library::open(&dir.path().join("library")).unwrap();

    let mut phases = Vec::new();
    let mut features = 0;
    let mut indexing_bytes = 0;
    let mut indexing_total = 0;
    let summary = lib
        .import_with(&src, Some("Phases"), &AtomicBool::new(false), &mut |p| {
            phases.push(p.phase);
            if p.phase == ImportPhase::Indexing {
                // Indexing measures decoded KML, not the compressed archive.
                features = p.features;
                indexing_bytes = indexing_bytes.max(p.done);
                indexing_total = p.total;
            } else {
                assert_eq!(p.total, total, "wrong total size in {p:?}");
            }
        })
        .unwrap();

    assert_eq!(summary.features, 2);
    assert_eq!(phases.first(), Some(&ImportPhase::Reading));
    assert!(phases.contains(&ImportPhase::Copying), "{phases:?}");
    assert!(phases.contains(&ImportPhase::Indexing), "{phases:?}");
    assert_eq!(phases.last(), Some(&ImportPhase::Verifying));
    assert_eq!(features, 2);
    assert_eq!(indexing_total, KML.len() as u64);
    assert!(indexing_bytes > 0);
    assert!(
        indexing_bytes <= indexing_total,
        "read {indexing_bytes} bytes of a {indexing_total}-byte KML"
    );
}

#[test]
fn a_cancelled_import_leaves_nothing_behind() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("input.kmz");
    make_kmz(&src, KML);
    let mut lib = Library::open(&dir.path().join("library")).unwrap();
    let cancel = AtomicBool::new(true);

    let err = lib
        .import_with(&src, Some("Never"), &cancel, &mut |_| {})
        .unwrap_err();

    assert!(matches!(err, LibraryError::Cancelled), "{err}");
    assert!(lib.datasets().unwrap().is_empty());
    assert_eq!(
        std::fs::read_dir(lib.root().join("originals"))
            .unwrap()
            .count(),
        0,
        "an original was stored for a cancelled import"
    );
    assert_eq!(
        std::fs::read_dir(lib.root().join("scratch"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn export_reports_selection_writing_and_validation() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("input.kmz");
    make_kmz(&src, KML);
    let mut lib = Library::open(&dir.path().join("library")).unwrap();
    let imported = lib.import(&src, Some("Areas")).unwrap();
    let area = Area::Circle(Circle {
        lon: 0.005,
        lat: 0.005,
        radius_m: 50_000.0,
    });
    let out = dir.path().join("export.kmz");
    let mut phases = Vec::new();

    lib.export_area_progress(
        imported.dataset_id,
        &area,
        ExportMode::WholeFeatures,
        &out,
        None,
        &mut |phase| phases.push(phase),
    )
    .unwrap();

    assert_eq!(
        phases,
        vec![
            ExportPhase::Selecting,
            ExportPhase::Writing,
            ExportPhase::Validating
        ]
    );
    assert!(out.is_file());
}
