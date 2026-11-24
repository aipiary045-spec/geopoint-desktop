//! Export built from the SQLite index, and validated by re-importing.

use std::io::Write;
use std::path::{Path, PathBuf};

use geopoint_core::export::{export_dataset, DatasetExportOptions};
use geopoint_core::ingest::ingest;
use geopoint_core::kmz::{read_kml, ArchiveLimits};
use geopoint_core::store::Store;
use geopoint_core::validate::validate_dataset_export;
use zip::write::SimpleFileOptions;

const ICON: &[u8] = b"\x89PNG\r\n\x1a\nicon";

const KML: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2" xmlns:gx="http://www.google.com/kml/ext/2.2">
  <Document>
    <name>Parcels</name>
    <Schema id="schema1" name="Parcel"><SimpleField name="owner" type="string"/></Schema>
    <Style id="plain"/>
    <Style id="shared"><IconStyle><Icon><href>files/icon.png</href></Icon></IconStyle></Style>
    <StyleMap id="map1"><Pair><key>normal</key><styleUrl>#shared</styleUrl></Pair></StyleMap>
    <GroundOverlay>
      <name>Overlay</name>
      <Icon><href>files/icon.png</href></Icon>
      <LatLonBox><north>54</north><south>53</south><east>0</east><west>-2</west></LatLonBox>
    </GroundOverlay>
    <NetworkLink><name>Feed</name><Link><href>http://example.com/x.kml</href></Link></NetworkLink>
    <Folder>
      <name>North</name>
      <description>Northern district</description>
      <visibility>1</visibility>
      <Placemark id="e"/>
      <Placemark id="d">
        <name>Point D</name>
        <Point><coordinates>9.0,19.0,0</coordinates></Point>
      </Placemark>
      <Folder>
        <name>Inner</name>
        <Placemark id="a">
          <name>Inner parcel &amp; shed</name>
          <description><![CDATA[<b>Owner</b> <img src="files/icon.png"/>]]></description>
          <styleUrl>#map1</styleUrl>
          <ExtendedData>
            <Data name="owner"><value>Ann</value></Data>
            <SchemaData schemaUrl="#schema1"><SimpleData name="zone">A1</SimpleData></SchemaData>
          </ExtendedData>
          <Polygon>
            <outerBoundaryIs><LinearRing>
              <coordinates>-1.5,53.4,0 -1.4,53.4,0 -1.4,53.5,0 -1.5,53.4,0</coordinates>
            </LinearRing></outerBoundaryIs>
            <innerBoundaryIs><LinearRing>
              <coordinates>-1.46,53.44,0 -1.42,53.44,0 -1.42,53.47,0 -1.46,53.44,0</coordinates>
            </LinearRing></innerBoundaryIs>
          </Polygon>
        </Placemark>
      </Folder>
      <Placemark id="b">
        <name>Point B</name>
        <Point><coordinates>10.0,20.0,5</coordinates></Point>
      </Placemark>
    </Folder>
    <Placemark id="c">
      <name>Track C</name>
      <gx:Track><gx:coord>1 2 0</gx:coord></gx:Track>
    </Placemark>
  </Document>
</kml>
"##;

fn fixture(dir: &Path) -> PathBuf {
    let path = dir.join("source.kmz");
    let mut zw = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let opts = SimpleFileOptions::default();
    zw.start_file("doc.kml", opts).unwrap();
    zw.write_all(KML.as_bytes()).unwrap();
    zw.start_file("files/icon.png", opts).unwrap();
    zw.write_all(ICON).unwrap();
    zw.finish().unwrap();
    path
}

struct Case {
    store: Store,
    source: PathBuf,
    dir: tempfile::TempDir,
}

fn setup() -> Case {
    let dir = tempfile::tempdir().unwrap();
    let source = fixture(dir.path());
    let mut store = Store::open(&dir.path().join("library.db")).unwrap();
    ingest(
        &source,
        &mut store,
        &dir.path().join("scratch"),
        "source",
        &ArchiveLimits::default(),
    )
    .unwrap();
    Case { store, source, dir }
}

#[test]
fn exports_whole_dataset_with_resources_and_validates() {
    let case = setup();
    let before = std::fs::read(&case.source).unwrap();
    let out = case.dir.path().join("out.kmz");

    let report = export_dataset(
        &case.store,
        1,
        &case.source,
        &out,
        &DatasetExportOptions {
            provenance: Some("Made by GeoPoint".into()),
            ..Default::default()
        },
    )
    .unwrap();

    assert_eq!(report.features, 6, "five placemarks plus the overlay");
    assert_eq!(report.folders, 2);
    assert_eq!(report.styles, 4);
    assert_eq!(report.resources.len(), 1);
    assert_eq!(report.resources[0].output_entry, "files/icon.png");
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert!(report.source_unchanged);

    // doc.kml first, resource kept at its original path.
    let mut zip = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    assert_eq!(zip.by_index(0).unwrap().name(), "doc.kml");
    assert!(zip.by_name("files/icon.png").is_ok());

    let xml = read_kml(&out).unwrap();
    assert!(xml.contains("<Folder>"));
    assert!(xml.contains("<name>North</name>"));
    assert!(xml.contains("<visibility>1</visibility>"));
    assert!(xml.contains("<name>Inner</name>"));
    assert!(xml.contains("Inner parcel &amp; shed"));
    assert!(xml.contains("<b>Owner</b>"));
    assert!(xml.contains("xmlns:gx="));
    assert!(xml.contains("Made by GeoPoint"));

    // The overlay is a selected feature now, and unmodelled document-level
    // elements (the NetworkLink) are carried across too.
    assert!(xml.contains("<GroundOverlay>"), "overlay lost");
    assert!(xml.contains("<LatLonBox>"), "overlay footprint lost");
    assert!(xml.contains("<NetworkLink>"), "network link lost");
    // Self-closing elements must survive too.
    assert!(xml.contains(r#"<Style id="plain"/>"#), "empty style lost");
    assert!(
        xml.contains(r#"<Placemark id="e"/>"#),
        "empty placemark lost"
    );

    // Siblings keep their original order: the placemark that came before the
    // Inner folder is still before it, and Point B still follows it.
    let pos = |needle: &str| {
        xml.find(needle)
            .unwrap_or_else(|| panic!("missing {needle}"))
    };
    assert!(pos("Point D") < pos("<name>Inner</name>"), "order lost");
    assert!(pos("<name>Inner</name>") < pos("Point B"), "order lost");
    assert!(
        pos("GroundOverlay") < pos("<name>North</name>"),
        "document order lost"
    );

    // Original bytes untouched.
    assert_eq!(std::fs::read(&case.source).unwrap(), before);

    let v = validate_dataset_export(&case.store, 1, &out, &case.dir.path().join("verify"), None)
        .unwrap();
    assert!(v.ok, "{:?}", v.mismatches);
    assert_eq!(v.exported_features, 6, "five placemarks plus the overlay");
}

#[test]
fn selection_keeps_only_ancestors_of_chosen_features() {
    let case = setup();
    let rows = case.store.export_features(1, None).unwrap();
    // The placemark inside North, not the one inside North/Inner.
    let point = rows
        .iter()
        .find(|r| r.name.as_deref() == Some("Point B"))
        .unwrap()
        .id;
    let out = case.dir.path().join("point.kmz");

    let report = export_dataset(
        &case.store,
        1,
        &case.source,
        &out,
        &DatasetExportOptions {
            feature_ids: Some(vec![point]),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(report.features, 1);
    assert_eq!(report.folders, 1, "only North is an ancestor");

    let xml = read_kml(&out).unwrap();
    assert!(xml.contains("<name>Point B</name>"));
    assert!(xml.contains("<name>North</name>"));
    assert!(!xml.contains("Inner"), "pruned folder leaked into output");
    assert!(!xml.contains("Track C"));

    let v = validate_dataset_export(
        &case.store,
        1,
        &out,
        &case.dir.path().join("verify"),
        Some(&[point]),
    )
    .unwrap();
    assert!(v.ok, "{:?}", v.mismatches);
    assert_eq!(v.exported_features, 1);
}

#[test]
fn empty_selection_is_refused() {
    let case = setup();
    let err = export_dataset(
        &case.store,
        1,
        &case.source,
        &case.dir.path().join("empty.kmz"),
        &DatasetExportOptions {
            feature_ids: Some(vec![]),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(format!("{err}").contains("no features selected"), "{err}");
}

#[test]
fn clipped_export_drops_geometry_outside_the_region_and_keeps_the_rest() {
    use geopoint_core::clip::ClipRegion;
    use geopoint_core::search::Circle;

    let case = setup();
    let out = case.dir.path().join("clipped.kmz");
    let region = ClipRegion::from_circle(&Circle {
        lon: -1.45,
        lat: 53.45,
        radius_m: 3000.0,
    });
    let report = export_dataset(
        &case.store,
        1,
        &case.source,
        &out,
        &DatasetExportOptions {
            clip: Some(region),
            ..Default::default()
        },
    )
    .unwrap();

    // The far point at 9,19 has no geometry left, so it is reported and gone.
    assert!(
        report.clipped_away >= 1,
        "clipped_away = {}",
        report.clipped_away
    );
    assert!(
        report.warnings.iter().any(|w| w.contains("omitted")),
        "{:?}",
        report.warnings
    );

    let mut zip = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    let name = (0..zip.len())
        .map(|i| zip.by_index(i).unwrap().name().to_string())
        .find(|n| n.ends_with(".kml"))
        .unwrap();
    let mut kml = String::new();
    std::io::Read::read_to_string(&mut zip.by_name(&name).unwrap(), &mut kml).unwrap();

    assert!(!kml.contains("9.0,19.0"), "far point should be gone");
    assert!(kml.contains("Inner parcel &amp; shed"), "name must survive");
    assert!(kml.contains("Ann"), "ExtendedData must survive");
    assert!(
        kml.contains("<Polygon>"),
        "polygon should be clipped, not dropped"
    );
}
