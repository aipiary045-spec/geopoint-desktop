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

const MANY_KML: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
  <Document>
    <name>Many</name>
    <Folder><name>Yard</name>
      <Placemark><name>Shed F</name><Point><coordinates>0.001,0.001,0</coordinates></Point></Placemark>
      <Placemark><name>Shed B</name><Point><coordinates>0.002,0.002,0</coordinates></Point></Placemark>
      <Placemark><name>Shed D</name><Point><coordinates>0.003,0.003,0</coordinates></Point></Placemark>
      <Placemark><name>Shed A</name><Point><coordinates>0.004,0.004,0</coordinates></Point></Placemark>
      <Placemark><name>Shed E</name><Point><coordinates>0.005,0.005,0</coordinates></Point></Placemark>
      <Placemark><name>Shed C</name><Point><coordinates>0.006,0.006,0</coordinates></Point></Placemark>
      <Placemark><Point><coordinates>0.007,0.007,0</coordinates></Point></Placemark>
      <Placemark><name>Far</name><Point><coordinates>5.0,5.0,0</coordinates></Point></Placemark>
    </Folder>
  </Document>
</kml>
"##;

fn make_kmz_with(path: &Path, kml: &str) {
    let mut zw = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let opts = zip::write::SimpleFileOptions::default();
    zw.start_file("doc.kml", opts).unwrap();
    zw.write_all(kml.as_bytes()).unwrap();
    zw.finish().unwrap();
}

#[test]
fn a_preview_counts_the_area_and_names_a_few_features() {
    let (dir, src) = setup();
    let root = dir.path().join("library");
    let mut lib = Library::open(&root).unwrap();
    let imported = lib.import(&src, None).unwrap();

    let preview = lib
        .prepare_export(
            imported.dataset_id,
            &Area::Circle(Circle {
                lon: 0.0,
                lat: 0.0,
                radius_m: 1000.0,
            }),
        )
        .unwrap();

    assert_eq!(preview.features(), 1);
    assert_eq!(preview.sample, vec!["Near & shed".to_string()]);
    assert_eq!(preview.unnamed, 0);
    // The only feature in range is a point, so there is no land or road yet.
    assert_eq!(preview.totals.points, 1);
    assert_eq!(preview.totals.polygons, 0);
    assert_eq!(preview.totals.lines, 0);
    assert_eq!(preview.totals.area_m2, 0.0);
    assert_eq!(preview.totals.length_m, 0.0);

    // A preview must not write anything.
    let exports = root.join("exports");
    let written = std::fs::read_dir(&exports).map(|d| d.count()).unwrap_or(0);
    assert_eq!(written, 0, "preview must not create files");
}

#[test]
fn a_preview_of_an_empty_area_is_zero_not_an_error() {
    let (dir, src) = setup();
    let root = dir.path().join("library");
    let mut lib = Library::open(&root).unwrap();
    let imported = lib.import(&src, None).unwrap();

    let preview = lib
        .prepare_export(
            imported.dataset_id,
            &Area::Circle(Circle {
                lon: 40.0,
                lat: 40.0,
                radius_m: 500.0,
            }),
        )
        .unwrap();
    assert_eq!(preview.features(), 0);
    assert!(preview.sample.is_empty());
    assert_eq!(preview.unnamed, 0);
}

#[test]
fn a_preview_uses_the_same_polygon_selection_as_export() {
    let (dir, src) = setup();
    let root = dir.path().join("library");
    let mut lib = Library::open(&root).unwrap();
    let imported = lib.import(&src, None).unwrap();

    let area = Area::Polygon(vec![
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
    ]);
    let preview = lib.prepare_export(imported.dataset_id, &area).unwrap();
    assert_eq!(preview.features(), 1);
    assert_eq!(preview.sample, vec!["Near & shed".to_string()]);
}

#[test]
fn a_preview_caps_the_sample_and_counts_unnamed_features() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("many.kmz");
    make_kmz_with(&src, MANY_KML);
    let root = dir.path().join("library");
    let mut lib = Library::open(&root).unwrap();
    let imported = lib.import(&src, None).unwrap();

    let preview = lib
        .prepare_export(
            imported.dataset_id,
            &Area::Circle(Circle {
                lon: 0.0,
                lat: 0.0,
                radius_m: 5000.0,
            }),
        )
        .unwrap();

    assert_eq!(
        preview.features(),
        7,
        "six named sheds plus one unnamed feature"
    );
    assert_eq!(
        preview.sample,
        vec![
            "Shed A".to_string(),
            "Shed B".to_string(),
            "Shed C".to_string(),
            "Shed D".to_string(),
            "Shed E".to_string(),
        ],
        "sample is capped and sorted"
    );
    assert_eq!(preview.unnamed, 1);
}

const SHAPES_KML: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
  <Document>
    <name>Shapes</name>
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
      <Placemark><name>Far parcel</name>
        <Polygon><outerBoundaryIs><LinearRing><coordinates>
          5,5 5.01,5 5.01,5.01 5,5.01 5,5
        </coordinates></LinearRing></outerBoundaryIs></Polygon>
      </Placemark>
    </Folder>
  </Document>
</kml>
"##;

#[test]
fn a_preview_reports_land_area_and_road_length() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("shapes.kmz");
    make_kmz_with(&src, SHAPES_KML);
    let root = dir.path().join("library");
    let mut lib = Library::open(&root).unwrap();
    let imported = lib.import(&src, None).unwrap();

    let preview = lib
        .prepare_export(
            imported.dataset_id,
            &Area::Circle(Circle {
                lon: 0.005,
                lat: 0.005,
                radius_m: 2000.0,
            }),
        )
        .unwrap();

    assert_eq!(
        preview.features(),
        3,
        "square, road and gate; not the far parcel"
    );
    assert_eq!(preview.totals.polygons, 1);
    assert_eq!(preview.totals.lines, 1);
    assert_eq!(preview.totals.points, 1);

    // 0.01 degrees square at the equator is about 1.237 km²; the road is
    // about 1113 m. The measurement is a local approximation, so allow 0.5%.
    // Exporting the same area must report the same land and road, measured from
    // the file that was actually written rather than the selection.
    let out = root.join("exports").join("shapes.kmz");
    let exported = lib
        .export_area(
            imported.dataset_id,
            &Area::Circle(Circle {
                lon: 0.005,
                lat: 0.005,
                radius_m: 2000.0,
            }),
            ExportMode::WholeFeatures,
            &out,
            None,
        )
        .unwrap();
    assert!(
        (exported.summary.totals.area_m2 - preview.totals.area_m2).abs() < 1.0,
        "preview {:?} vs export {:?}",
        preview.totals,
        exported.summary.totals
    );
    assert!(
        (exported.summary.totals.length_m - preview.totals.length_m).abs() < 1.0,
        "preview {:?} vs export {:?}",
        preview.totals,
        exported.summary.totals
    );

    let area_error = (preview.totals.area_m2 - 1_237_000.0).abs() / 1_237_000.0;
    assert!(area_error < 0.005, "area {:.0} m²", preview.totals.area_m2);
    let length_error = (preview.totals.length_m - 1113.2).abs() / 1113.2;
    assert!(
        length_error < 0.005,
        "length {:.0} m",
        preview.totals.length_m
    );
}

#[test]
fn an_empty_preview_reports_no_land_or_road() {
    let (dir, src) = setup();
    let root = dir.path().join("library");
    let mut lib = Library::open(&root).unwrap();
    let imported = lib.import(&src, None).unwrap();

    let preview = lib
        .prepare_export(
            imported.dataset_id,
            &Area::Circle(Circle {
                lon: 40.0,
                lat: 40.0,
                radius_m: 500.0,
            }),
        )
        .unwrap();
    assert_eq!(preview.totals.area_m2, 0.0);
    assert_eq!(preview.totals.length_m, 0.0);
    assert!(preview.totals.is_empty());
}
