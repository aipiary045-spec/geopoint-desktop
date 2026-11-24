//! A `gx:Track` from a real file must reach the preview and the export.
//!
//! The core tests cover indexing and selection; this covers the journey the
//! user actually takes: import, preview an area that crosses the track, then
//! export it with the track's own markup intact.

use std::io::Write;
use std::path::Path;

use geopoint_app::area::{Area, ExportMode};
use geopoint_app::Library;
use geopoint_core::search::Circle;

const KML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2" xmlns:gx="http://www.google.com/kml/ext/2.2">
  <Document>
    <Placemark id="track"><name>Morning ride</name>
      <description>GPS log from the moor</description>
      <gx:Track>
        <when>2024-01-01T09:00:00Z</when><gx:coord>-1.5000 53.4000 90</gx:coord>
        <when>2024-01-01T09:05:00Z</when><gx:coord>-1.4900 53.4000 92</gx:coord>
        <when>2024-01-01T09:10:00Z</when><gx:coord>-1.4800 53.4000 94</gx:coord>
      </gx:Track>
    </Placemark>
    <Placemark id="far"><name>Far field</name>
      <Point><coordinates>2.0,2.0,0</coordinates></Point></Placemark>
  </Document>
</kml>
"#;

fn make_kmz(path: &Path) {
    let mut zw = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let opts = zip::write::SimpleFileOptions::default();
    zw.start_file("doc.kml", opts).unwrap();
    zw.write_all(KML.as_bytes()).unwrap();
    zw.finish().unwrap();
}

fn read_kml(path: &Path) -> String {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let name = (0..zip.len())
        .map(|i| zip.by_index(i).unwrap().name().to_string())
        .find(|n| n.ends_with(".kml"))
        .unwrap();
    let mut kml = String::new();
    std::io::Read::read_to_string(&mut zip.by_name(&name).unwrap(), &mut kml).unwrap();
    kml
}

/// 50 m around the middle of the track: no track point is that close, so only
/// the segment-crossing test can select it.
fn crossing_circle() -> Area {
    Area::Circle(Circle {
        lon: -1.4950,
        lat: 53.4000,
        radius_m: 50.0,
    })
}

#[test]
fn a_track_is_previewed_and_exported() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("input.kmz");
    make_kmz(&src);
    let root = dir.path().join("library");
    let mut lib = Library::open(&root).unwrap();
    let imported = lib.import(&src, Some("Tracks")).unwrap();

    let preview = lib
        .preview_area(imported.dataset_id, &crossing_circle())
        .unwrap();
    assert_eq!(preview.count, 1, "track not selected by a crossing area");
    assert_eq!(preview.sample, vec!["Morning ride".to_string()]);
    // Whole-feature export: the full ~1.33 km track is counted, not just the
    // part inside the 50 m circle.
    assert!(
        (1_250.0..1_400.0).contains(&preview.totals.length_m),
        "preview length {} m is not the whole track",
        preview.totals.length_m
    );

    let out = root.join("exports").join("track.kmz");
    let result = lib
        .export_area(
            imported.dataset_id,
            &crossing_circle(),
            ExportMode::WholeFeatures,
            &out,
            Some("Made by GeoPoint".into()),
        )
        .unwrap();
    assert_eq!(result.selected, 1);
    assert!(
        result.summary.validation_ok,
        "{:?}",
        result.summary.mismatches
    );

    let kml = read_kml(&out);
    assert!(kml.contains("<gx:Track>"), "track element lost in export");
    assert!(
        kml.contains("<gx:coord>-1.5000 53.4000 90</gx:coord>"),
        "track coordinates were rewritten"
    );
    assert!(
        kml.contains("<when>2024-01-01T09:00:00Z</when>"),
        "times lost"
    );
    assert!(
        !kml.contains("Far field"),
        "feature outside the area leaked in"
    );
}

#[test]
fn a_track_outside_the_area_is_not_previewed() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("input.kmz");
    make_kmz(&src);
    let root = dir.path().join("library");
    let mut lib = Library::open(&root).unwrap();
    let imported = lib.import(&src, Some("Tracks")).unwrap();

    let preview = lib
        .preview_area(
            imported.dataset_id,
            &Area::Circle(Circle {
                lon: -1.4,
                lat: 53.4,
                radius_m: 100.0,
            }),
        )
        .unwrap();
    assert_eq!(preview.count, 0);
    assert_eq!(preview.totals.length_m, 0.0);
}
