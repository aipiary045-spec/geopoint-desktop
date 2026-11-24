//! CSV and HTML summaries describe the same selection the KMZ would contain.

mod common;

use geopoint_app::area::Area;
use geopoint_app::Library;
use geopoint_core::search::Circle;

const KML: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
  <Document>
    <name>Reports</name>
    <Folder><name>A &amp; B</name>
      <Placemark id="near"><name>Café, "North"</name>
        <description>Tin roof, a door
and a window</description>
        <ExtendedData><Data name="height"><value>3.2</value></Data></ExtendedData>
        <Point><coordinates>0.001,0.001,0</coordinates></Point>
      </Placemark>
      <Placemark id="near2"><name>Second shed</name>
        <Point><coordinates>0,0,0</coordinates></Point>
      </Placemark>
    </Folder>
    <Placemark id="far"><name>Far field</name>
      <Point><coordinates>1,1,0</coordinates></Point>
    </Placemark>
  </Document>
</kml>
"##;

fn library() -> (tempfile::TempDir, Library, i64) {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("input.kmz");
    common::make_kmz(&src, KML);
    let root = dir.path().join("library");
    let mut lib = Library::open(&root).unwrap();
    let summary = lib.import(&src, Some("Reports")).unwrap();
    (dir, lib, summary.dataset_id)
}

fn circle() -> Area {
    Area::Circle(Circle {
        lon: 0.0,
        lat: 0.0,
        radius_m: 5_000.0,
    })
}

#[test]
fn csv_has_a_header_and_one_row_per_selected_feature() {
    let (dir, lib, dataset) = library();
    let out = dir.path().join("area.csv");
    let report = lib.export_area_csv(dataset, &circle(), &out).unwrap();

    assert_eq!(report.rows, 2);
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.starts_with('\u{feff}'), "Excel needs the UTF-8 BOM");
    assert!(text.contains("\"Name\",\"Folder\",\"Type\""));

    // Two rows plus the header, with CRLF line endings.
    let lines: Vec<&str> = text.trim_end().split("\r\n").collect();
    assert_eq!(lines.len(), 3, "header + two rows, got {lines:?}");

    assert!(
        text.contains("\"Café, \"\"North\"\"\""),
        "commas and quotes must be escaped: {text}"
    );
    assert!(
        text.contains("height=3.2"),
        "attributes travel with the row"
    );
    assert!(!text.contains("Far field"), "outside features never appear");

    // A description with a newline stays inside one quoted field.
    assert!(text.contains("\"Tin roof, a door\nand a window\""));

    assert!(
        !dir.path().join("area.part").exists(),
        "no partial file left"
    );
}

#[test]
fn an_empty_area_writes_a_header_only_table() {
    let (dir, lib, dataset) = library();
    let out = dir.path().join("empty.csv");
    let report = lib
        .export_area_csv(
            dataset,
            &Area::Circle(Circle {
                lon: 40.0,
                lat: 40.0,
                radius_m: 1_000.0,
            }),
            &out,
        )
        .unwrap();
    assert_eq!(report.rows, 0);
    let text = std::fs::read_to_string(&out).unwrap();
    let lines: Vec<&str> = text.trim_end().split("\r\n").collect();
    assert_eq!(lines.len(), 1);
}

#[test]
fn the_summary_names_the_dataset_the_area_and_the_counts() {
    let (dir, lib, dataset) = library();
    let out = dir.path().join("summary.html");
    let report = lib.export_area_summary(dataset, &circle(), &out).unwrap();

    assert_eq!(report.features, 2);
    let html = std::fs::read_to_string(&out).unwrap();
    assert!(html.starts_with("<!doctype html>"));
    assert!(html.contains("<title>GeoPoint summary — Reports</title>"));
    assert!(html.contains("0.00000, 0.00000 within 5000 m"));
    assert!(html.contains("<td>2</td>"));
    // A folder name with an ampersand must not become an entity by accident.
    assert!(html.contains("A &amp; B"), "folder name should be escaped");
    assert!(!html.contains("Far field"));
    assert!(html.contains("Land and road"));
    assert!(!dir.path().join("summary.part").exists());
}

#[test]
fn a_polygon_area_is_described_by_its_shape() {
    let (dir, lib, dataset) = library();
    let out = dir.path().join("poly.html");
    let area = Area::Polygon(vec![
        geopoint_core::search::Point {
            lon: -0.01,
            lat: -0.01,
        },
        geopoint_core::search::Point {
            lon: 0.01,
            lat: -0.01,
        },
        geopoint_core::search::Point {
            lon: 0.01,
            lat: 0.01,
        },
        geopoint_core::search::Point {
            lon: -0.01,
            lat: 0.01,
        },
    ]);
    let report = lib.export_area_summary(dataset, &area, &out).unwrap();
    assert_eq!(report.features, 2);
    assert!(report.totals.points >= 2);
    let html = std::fs::read_to_string(&out).unwrap();
    assert!(html.contains("drawn outline, 4 corners"));
}
