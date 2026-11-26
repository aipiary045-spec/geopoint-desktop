//! The export-ready result set: one object that the KMZ, CSV and HTML writers
//! all describe, and that an Export Center can hold before writing.

mod common;

use geopoint_app::area::{Area, ExportMode};
use geopoint_app::Library;
use geopoint_core::search::Circle;

const KML: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
  <Document>
    <name>Field</name>
    <Folder><name>Parcels</name>
      <Placemark><name>Square parcel</name>
        <Polygon><outerBoundaryIs><LinearRing><coordinates>
          0,0 0.01,0 0.01,0.01 0,0.01 0,0
        </coordinates></LinearRing></outerBoundaryIs></Polygon>
      </Placemark>
      <Placemark><name>Access road</name>
        <LineString><coordinates>0,0 0.01,0</coordinates></LineString>
      </Placemark>
      <Placemark><name>Gate</name><Point><coordinates>0.005,0.005,0</coordinates></Point></Placemark>
      <Placemark><Point><coordinates>0.002,0.002,0</coordinates></Point></Placemark>
      <Placemark><name>Far parcel</name>
        <Polygon><outerBoundaryIs><LinearRing><coordinates>
          5,5 5.01,5 5.01,5.01 5,5.01 5,5
        </coordinates></LinearRing></outerBoundaryIs></Polygon>
      </Placemark>
      <Placemark><name>Note only</name>
        <description>No geometry, so no area can select it.</description>
      </Placemark>
    </Folder>
  </Document>
</kml>
"##;

fn library() -> (tempfile::TempDir, Library, i64) {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("input.kmz");
    common::make_kmz(&src, KML);
    let root = dir.path().join("library");
    let mut lib = Library::open(&root).unwrap();
    let imported = lib
        .import(&src, Some("Field".to_string()).as_deref())
        .unwrap();
    (dir, lib, imported.dataset_id)
}

fn circle() -> Area {
    Area::Circle(Circle {
        lon: 0.005,
        lat: 0.005,
        radius_m: 2_000.0,
    })
}

/// Two measurements agree when they are within 0.5% of each other.
fn close(a: f64, b: f64) {
    let scale = a.abs().max(b.abs()).max(1.0);
    assert!(
        (a - b).abs() / scale < 0.005,
        "expected {a} and {b} to agree"
    );
}

#[test]
fn the_selection_is_what_every_writer_says_it_is() {
    let (dir, lib, dataset) = library();
    let out_dir = dir.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();
    let selection = lib.prepare_export(dataset, &circle()).unwrap();

    assert_eq!(selection.dataset_name, "Field");
    assert_eq!(
        selection.features(),
        4,
        "parcel, road, gate and the unnamed point; not the far parcel"
    );
    assert!(!selection.is_empty());
    assert_eq!(
        selection.sample,
        ["Access road", "Gate", "Square parcel"],
        "named features, sorted"
    );
    assert_eq!(selection.unnamed, 1);
    assert_eq!(
        selection.unplaced, 1,
        "the note has no location, so no area can select it"
    );
    assert_eq!(selection.totals.polygons, 1);
    assert_eq!(selection.totals.lines, 1);
    assert_eq!(selection.totals.points, 2);
    assert!(selection.totals.area_m2 > 1_000_000.0);
    assert!(selection.totals.length_m > 1_000.0);

    // Preparing is a read: nothing may appear on disk.
    let kmz = out_dir.join("area.kmz");
    assert!(!kmz.exists(), "prepare_export must not write a file");

    // The table has one row per selected feature.
    let csv = out_dir.join("area.csv");
    let table = lib.export_selection_csv(&selection, &csv).unwrap();
    assert_eq!(table.rows, selection.features());

    // The summary reports the object's numbers without re-measuring them.
    let html = out_dir.join("summary.html");
    let summary = lib.export_selection_summary(&selection, &html).unwrap();
    assert_eq!(summary.features, selection.features());
    assert_eq!(summary.totals, selection.totals);
    let page = std::fs::read_to_string(&html).unwrap();
    assert!(
        page.contains("Left out (no location)"),
        "every report states what it omitted"
    );

    // The KMZ written from the same area holds the same features and measures
    // the same, this time on the re-imported file rather than the index.
    let exported = lib
        .export_area(dataset, &circle(), ExportMode::WholeFeatures, &kmz, None)
        .unwrap();
    assert_eq!(exported.selected, selection.features());
    assert_eq!(exported.summary.features, selection.features());
    close(exported.summary.totals.area_m2, selection.totals.area_m2);
    close(exported.summary.totals.length_m, selection.totals.length_m);
}

#[test]
fn an_area_with_nothing_in_it_is_an_empty_selection() {
    let (dir, lib, dataset) = library();
    let selection = lib
        .prepare_export(
            dataset,
            &Area::Circle(Circle {
                lon: 20.0,
                lat: 20.0,
                radius_m: 100.0,
            }),
        )
        .unwrap();

    assert!(selection.is_empty());
    assert_eq!(selection.features(), 0);
    assert!(selection.sample.is_empty());
    assert_eq!(selection.unnamed, 0);
    assert!(selection.totals.is_empty());
    assert_eq!(selection.dataset_name, "Field");
    // The dataset still has the note, even though this area selects nothing.
    assert_eq!(selection.unplaced, 1);

    let csv = dir.path().join("empty.csv");
    let table = lib.export_selection_csv(&selection, &csv).unwrap();
    assert_eq!(table.rows, 0);
    let text = std::fs::read_to_string(&csv).unwrap();
    assert_eq!(text.lines().count(), 1, "header only");
}

#[test]
fn the_area_entry_points_still_go_through_the_selection() {
    let (dir, lib, dataset) = library();
    let csv = dir.path().join("area.csv");
    let table = lib.export_area_csv(dataset, &circle(), &csv).unwrap();
    assert_eq!(table.rows, 4);

    let html = dir.path().join("summary.html");
    let summary = lib.export_area_summary(dataset, &circle(), &html).unwrap();
    assert_eq!(summary.features, 4);
    assert_eq!(summary.totals.polygons, 1);
}
