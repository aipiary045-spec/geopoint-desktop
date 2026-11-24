//! The main promise: pick an area, get a KMZ with everything the original held
//! for that area, and nothing from outside it.

use std::io::Write;
use std::path::{Path, PathBuf};

use geopoint_app::area::{Area, AreaError, ExportMode};
use geopoint_app::Library;
use geopoint_core::search::{Circle, Point};

const KML: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
  <Document>
    <name>Site</name>
    <Style id="shed"><IconStyle><Icon><href>files/icon.png</href></Icon></IconStyle></Style>
    <Folder>
      <name>Outer</name>
      <description>outer notes</description>
      <Folder>
        <name>Inner</name>
        <Placemark id="near">
          <name>Near &amp; shed</name>
          <description><![CDATA[<b>Owner</b>]]></description>
          <styleUrl>#shed</styleUrl>
          <ExtendedData><Data name="owner"><value>Ann</value></Data></ExtendedData>
          <Point><coordinates>0.0,0.0,12</coordinates></Point>
        </Placemark>
      </Folder>
      <Placemark id="far">
        <name>Far field</name>
        <Point><coordinates>5.0,5.0,0</coordinates></Point>
      </Placemark>
    </Folder>
  </Document>
</kml>
"##;

fn make_kmz(path: &Path) {
    let mut zw = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let opts = zip::write::SimpleFileOptions::default();
    zw.start_file("doc.kml", opts).unwrap();
    zw.write_all(KML.as_bytes()).unwrap();
    zw.start_file("files/icon.png", opts).unwrap();
    zw.write_all(b"\x89PNG\r\n\x1a\nicon").unwrap();
    zw.finish().unwrap();
}

fn setup() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("input.kmz");
    make_kmz(&src);
    (dir, src)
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

fn has_entry(path: &Path, wanted: &str) -> bool {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    (0..zip.len()).any(|i| zip.by_index(i).unwrap().name() == wanted)
}

#[test]
fn a_radius_around_coordinates_exports_everything_inside() {
    let (dir, src) = setup();
    let root = dir.path().join("library");
    let mut lib = Library::open(&root).unwrap();
    let imported = lib.import(&src, Some("Site")).unwrap();

    let out = root.join("exports").join("area.kmz");
    let result = lib
        .export_area(
            imported.dataset_id,
            &Area::Circle(Circle {
                lon: 0.0,
                lat: 0.0,
                radius_m: 1000.0,
            }),
            ExportMode::WholeFeatures,
            &out,
            Some("Made by GeoPoint".into()),
        )
        .unwrap();

    assert_eq!(result.selected, 1, "only the near shed is in the area");
    assert_eq!(result.summary.features, 1);
    assert!(
        result.summary.validation_ok,
        "{:?}",
        result.summary.mismatches
    );

    // Everything the original held for that feature must be in the new file.
    let kml = read_kml(&out);
    assert!(kml.contains("Near &amp; shed"), "name lost");
    assert!(kml.contains("<![CDATA[<b>Owner</b>]]>"), "description lost");
    assert!(
        kml.contains("<styleUrl>#shed</styleUrl>"),
        "style link lost"
    );
    assert!(
        kml.contains(r#"<Data name="owner"><value>Ann</value></Data>"#),
        "ExtendedData lost"
    );
    assert!(kml.contains("<Style id=\"shed\">"), "style definition lost");
    assert!(kml.contains("<name>Outer</name>"), "ancestor folder lost");
    assert!(kml.contains("<name>Inner</name>"), "nested folder lost");
    assert!(
        kml.contains("<description>outer notes</description>"),
        "folder metadata lost"
    );
    assert!(has_entry(&out, "files/icon.png"), "resource lost");

    // And nothing from outside the area.
    assert!(
        !kml.contains("Far field"),
        "feature outside the area leaked in"
    );
    assert!(!kml.contains("5.0,5.0"), "outside coordinates leaked in");
}

#[test]
fn a_drawn_polygon_selects_the_same_way() {
    let (dir, src) = setup();
    let root = dir.path().join("library");
    let mut lib = Library::open(&root).unwrap();
    let imported = lib.import(&src, None).unwrap();

    let out = root.join("exports").join("poly.kmz");
    let result = lib
        .export_area(
            imported.dataset_id,
            &Area::Polygon(vec![
                Point {
                    lon: -1.0,
                    lat: -1.0,
                },
                Point {
                    lon: 1.0,
                    lat: -1.0,
                },
                Point { lon: 1.0, lat: 1.0 },
                Point {
                    lon: -1.0,
                    lat: 1.0,
                },
            ]),
            ExportMode::WholeFeatures,
            &out,
            None,
        )
        .unwrap();

    assert_eq!(result.selected, 1);
    let kml = read_kml(&out);
    assert!(kml.contains("Near &amp; shed"));
    assert!(!kml.contains("Far field"));
}

#[test]
fn clip_mode_drops_what_is_outside_and_still_validates() {
    let (dir, src) = setup();
    let root = dir.path().join("library");
    let mut lib = Library::open(&root).unwrap();
    let imported = lib.import(&src, None).unwrap();

    let out = root.join("exports").join("clipped.kmz");
    let result = lib
        .export_area(
            imported.dataset_id,
            &Area::Circle(Circle {
                lon: 0.0,
                lat: 0.0,
                radius_m: 1000.0,
            }),
            ExportMode::ClipToArea,
            &out,
            None,
        )
        .unwrap();

    assert_eq!(result.mode, ExportMode::ClipToArea);
    assert!(
        result.summary.validation_ok,
        "{:?}",
        result.summary.mismatches
    );
    let kml = read_kml(&out);
    assert!(!kml.contains("Far field"));
}

#[test]
fn an_area_with_nothing_in_it_says_so() {
    let (dir, src) = setup();
    let root = dir.path().join("library");
    let mut lib = Library::open(&root).unwrap();
    let imported = lib.import(&src, None).unwrap();

    let err = lib
        .export_area(
            imported.dataset_id,
            &Area::Circle(Circle {
                lon: 40.0,
                lat: 40.0,
                radius_m: 500.0,
            }),
            ExportMode::WholeFeatures,
            &root.join("exports").join("empty.kmz"),
            None,
        )
        .unwrap_err();
    assert!(matches!(err, AreaError::NothingSelected), "{err}");
}
