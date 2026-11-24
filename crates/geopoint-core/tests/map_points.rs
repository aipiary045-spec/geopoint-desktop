//! The map needs bounded answers, never the dataset.

use std::io::Write;

use geopoint_core::ingest::ingest;
use geopoint_core::kmz::ArchiveLimits;
use geopoint_core::store::Store;

const KML: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
  <Document>
    <name>Spots</name>
    <Folder><name>Yard</name>
      <Placemark><name>Near</name><Point><coordinates>0.001,0.001,0</coordinates></Point></Placemark>
      <Placemark><name>Also near</name><Point><coordinates>0.002,0.002,0</coordinates></Point></Placemark>
      <Placemark><name>Far</name><Point><coordinates>5,5,0</coordinates></Point></Placemark>
    </Folder>
  </Document>
</kml>
"##;

fn setup() -> (tempfile::TempDir, Store, i64) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("spots.kmz");
    let mut zw = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let opts = zip::write::SimpleFileOptions::default();
    zw.start_file("doc.kml", opts).unwrap();
    zw.write_all(KML.as_bytes()).unwrap();
    zw.finish().unwrap();

    let mut store = Store::open(&dir.path().join("lib.db")).unwrap();
    let report = ingest(
        &path,
        &mut store,
        &dir.path().join("scratch"),
        "spots",
        &ArchiveLimits::default(),
    )
    .unwrap();
    (dir, store, report.dataset_id)
}

#[test]
fn only_features_inside_the_viewport_are_returned() {
    let (_dir, store, dataset) = setup();
    let points = store
        .map_points(dataset, (-0.01, -0.01, 0.01, 0.01), 100)
        .unwrap();
    assert_eq!(points.len(), 2, "{points:?}");
    assert!(points.iter().all(|p| p.name.as_deref() != Some("Far")));
    assert!(points.iter().all(|p| (p.lon - 5.0).abs() > 1.0));
}

#[test]
fn the_result_is_capped() {
    let (_dir, store, dataset) = setup();
    let points = store
        .map_points(dataset, (-10.0, -10.0, 10.0, 10.0), 1)
        .unwrap();
    assert_eq!(points.len(), 1);
}

#[test]
fn an_empty_viewport_returns_nothing() {
    let (_dir, store, dataset) = setup();
    let points = store
        .map_points(dataset, (20.0, 20.0, 21.0, 21.0), 100)
        .unwrap();
    assert!(points.is_empty());
}
