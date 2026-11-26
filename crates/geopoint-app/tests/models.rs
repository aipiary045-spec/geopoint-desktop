//! A `Model` placemark carries a location; the area journey must include it.

mod common;

use common::{make_kmz, read_kml};
use geopoint_app::area::{Area, ExportMode};
use geopoint_app::Library;
use geopoint_core::search::Circle;
use std::path::Path;

const KML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
  <Document>
    <Placemark id="turbine"><name>Wind turbine</name>
      <Model>
        <Location><longitude>0.5000</longitude><latitude>0.5000</latitude></Location>
        <Link><href>files/turbine.dae</href></Link>
      </Model>
    </Placemark>
    <Placemark id="far"><name>Far field</name>
      <Point><coordinates>5.0,5.0,0</coordinates></Point></Placemark>
  </Document>
</kml>
"#;

fn library(dir: &Path) -> (Library, i64) {
    let src = dir.join("input.kmz");
    make_kmz(&src, KML);
    let root = dir.join("library");
    let mut lib = Library::open(&root).unwrap();
    let imported = lib.import(&src, Some("Models")).unwrap();
    (lib, imported.dataset_id)
}

#[test]
fn a_model_is_previewed_and_exported() {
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
        "model not selected by its own location"
    );
    assert_eq!(preview.sample, vec!["Wind turbine".to_string()]);
    assert_eq!(preview.totals.points, 1);

    let out = dir.path().join("library/exports/model.kmz");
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
    assert!(kml.contains("<Model>"), "model element lost in export");
    assert!(
        kml.contains("<longitude>0.5000</longitude>"),
        "model location rewritten"
    );
    assert!(
        !kml.contains("Far field"),
        "feature outside the area leaked in"
    );
}
