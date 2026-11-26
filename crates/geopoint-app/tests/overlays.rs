//! A `GroundOverlay` is an item an area contains, so it must reach preview and
//! export like any other feature.

mod common;

use common::read_kml;
use geopoint_app::area::{Area, ExportMode};
use geopoint_app::Library;
use geopoint_core::search::Circle;
use std::io::Write;
use std::path::Path;

const KML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
  <Document>
    <GroundOverlay id="drone">
      <name>Drone photo</name>
      <Icon><href>files/photo.jpg</href></Icon>
      <LatLonBox><north>1</north><south>0</south><east>1</east><west>0</west></LatLonBox>
    </GroundOverlay>
    <Placemark id="far"><name>Far field</name>
      <Point><coordinates>5.0,5.0,0</coordinates></Point></Placemark>
  </Document>
</kml>
"#;

fn library(dir: &Path) -> (Library, i64) {
    let src = dir.join("input.kmz");
    let mut zw = zip::ZipWriter::new(std::fs::File::create(&src).unwrap());
    let opts = zip::write::SimpleFileOptions::default();
    zw.start_file("doc.kml", opts).unwrap();
    zw.write_all(KML.as_bytes()).unwrap();
    zw.start_file("files/photo.jpg", opts).unwrap();
    zw.write_all(b"\xff\xd8\xff\xe0photo").unwrap();
    zw.finish().unwrap();

    let root = dir.join("library");
    let mut lib = Library::open(&root).unwrap();
    let imported = lib.import(&src, Some("Overlays")).unwrap();
    (lib, imported.dataset_id)
}

#[test]
fn an_overlay_is_previewed_and_exported_with_its_markup() {
    let dir = tempfile::tempdir().unwrap();
    let (lib, dataset) = library(dir.path());

    let area = Area::Circle(Circle {
        lon: 0.5,
        lat: 0.5,
        radius_m: 100.0,
    });
    let preview = lib.prepare_export(dataset, &area).unwrap();
    assert_eq!(
        preview.features(),
        1,
        "overlay not selected by its footprint"
    );
    assert_eq!(preview.sample, vec!["Drone photo".to_string()]);
    assert_eq!(preview.totals.polygons, 1);

    let out = dir.path().join("library/exports/overlay.kmz");
    let result = lib
        .export_area(dataset, &area, ExportMode::WholeFeatures, &out, None)
        .unwrap();
    assert_eq!(result.selected, 1);
    assert!(
        result.summary.validation_ok,
        "{:?}",
        result.summary.mismatches
    );

    let kml = read_kml(&out);
    assert!(kml.contains("<GroundOverlay"), "overlay lost in export");
    assert!(
        kml.contains(
            "<LatLonBox><north>1</north><south>0</south><east>1</east><west>0</west></LatLonBox>"
        ),
        "footprint rewritten"
    );
    assert!(
        kml.contains("<Icon><href>files/photo.jpg</href></Icon>"),
        "overlay image reference lost"
    );
    assert!(kml.contains("<name>Drone photo</name>"));
    assert!(!kml.contains("Far field"), "outside feature leaked in");
    assert!(
        result.summary.resources >= 1,
        "overlay image was not carried across"
    );
}

#[test]
fn an_overlay_outside_the_area_is_not_exported() {
    let dir = tempfile::tempdir().unwrap();
    let (lib, dataset) = library(dir.path());

    let area = Area::Circle(Circle {
        lon: 5.0,
        lat: 5.0,
        radius_m: 100.0,
    });
    let out = dir.path().join("library/exports/far.kmz");
    let result = lib
        .export_area(dataset, &area, ExportMode::WholeFeatures, &out, None)
        .unwrap();
    assert_eq!(result.selected, 1);
    let kml = read_kml(&out);
    assert!(!kml.contains("GroundOverlay"), "outside overlay exported");
    assert!(kml.contains("Far field"));
}
