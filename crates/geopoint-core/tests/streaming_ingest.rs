//! Streaming ingest must produce the same features, paths and attributes as the
//! in-memory tree index, while keeping the original markup for export.

use std::io::Write;
use std::path::{Path, PathBuf};

use geopoint_core::ingest::ingest;
use geopoint_core::kmz::{read_kml, ArchiveLimits};
use geopoint_core::store::Store;
use geopoint_core::tree::Document;
use zip::write::SimpleFileOptions;

const ICON: &[u8] = b"\x89PNG\r\n\x1a\nicon";

const KML: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2" xmlns:gx="http://www.google.com/kml/ext/2.2"
     xmlns:vendor="urn:example:vendor">
  <Document>
    <name>Parcels</name>
    <Schema id="schema1" name="Parcel"><SimpleField name="owner" type="string"/></Schema>
    <Style id="shared"><IconStyle><Icon><href>files/icon.png</href></Icon></IconStyle></Style>
    <StyleMap id="map1"><Pair><key>normal</key><styleUrl>#shared</styleUrl></Pair></StyleMap>
    <GroundOverlay>
      <name>Drone photo</name>
      <Icon><href>files/icon.png</href></Icon>
      <LatLonBox><north>54</north><south>53</south><east>0</east><west>-2</west></LatLonBox>
    </GroundOverlay>
    <vendor:Widget kind="gauge"/>
    <Folder>
      <name>North</name>
      <description>Northern district</description>
      <visibility>1</visibility>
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

struct Ingested {
    store: Store,
    features: usize,
    folders: usize,
    styles: usize,
    source: PathBuf,
    source_bytes: Vec<u8>,
}

fn run(dir: &Path) -> Ingested {
    let source = fixture(dir);
    let source_bytes = std::fs::read(&source).unwrap();
    let mut store = Store::open(&dir.join("library.db")).unwrap();
    let report = ingest(
        &source,
        &mut store,
        &dir.join("scratch"),
        "fixture",
        &ArchiveLimits::default(),
    )
    .unwrap();
    Ingested {
        store,
        features: report.features,
        folders: report.folders,
        styles: report.styles,
        source,
        source_bytes,
    }
}

#[test]
fn ingests_counts_folders_and_styles() {
    let dir = tempfile::tempdir().unwrap();
    let i = run(dir.path());
    // Three placemarks plus the GroundOverlay, which is an indexed item too.
    assert_eq!(i.features, 4);
    assert_eq!(i.folders, 2, "North / Inner");
    assert_eq!(i.styles, 3, "Style + StyleMap + Schema");
    assert_eq!(i.store.style_count(1).unwrap(), 3);
}

#[test]
fn feature_fields_and_paths_match_the_tree_index() {
    let dir = tempfile::tempdir().unwrap();
    let i = run(dir.path());
    let doc = Document::parse(&read_kml(&i.source).unwrap()).unwrap();
    let idx = doc.index();

    let rows = i.store.features_all(1, 100).unwrap();
    assert_eq!(rows.len(), idx.features.len());

    for (row, want) in rows.iter().zip(idx.features.iter()) {
        assert_eq!(row.name, want.name, "name order/content");
        assert_eq!(row.geom_type, want.geom_type, "geometry type");
        assert_eq!(
            i.store.folder_path_for(row.id).unwrap(),
            if want.folder_path.is_empty() {
                None
            } else {
                Some(want.folder_path.join(" / "))
            }
        );
        let mut got = i.store.attributes(row.id).unwrap();
        let mut expected = want.attributes.clone();
        got.sort();
        expected.sort();
        assert_eq!(got, expected, "attributes for {:?}", want.name);
    }
}

#[test]
fn folder_metadata_and_namespaces_are_captured() {
    let dir = tempfile::tempdir().unwrap();
    let i = run(dir.path());
    let folders = i.store.folder_rows(1).unwrap();

    let north = folders
        .iter()
        .find(|f| f.name.as_deref() == Some("North"))
        .expect("North folder row");
    assert_eq!(north.path, "North");
    assert_eq!(north.description.as_deref(), Some("Northern district"));
    let items = i.store.folder_items(1).unwrap();
    let meta: String = items
        .iter()
        .filter(|(id, _, _)| *id == north.id)
        .map(|(_, _, xml)| xml.as_str())
        .collect();
    assert!(meta.contains("<name>North</name>"), "{meta}");
    assert!(
        meta.contains("<description>Northern district</description>"),
        "{meta}"
    );
    assert!(meta.contains("<visibility>1</visibility>"), "{meta}");
    assert!(north
        .raw_start_tag
        .as_deref()
        .unwrap_or_default()
        .starts_with("<Folder>"));

    let inner = folders
        .iter()
        .find(|f| f.name.as_deref() == Some("Inner"))
        .expect("Inner folder row");
    assert_eq!(inner.path, "North / Inner");
    assert_eq!(inner.parent_id, Some(north.id));

    // Namespace declarations observed in the document are kept for export.
    let ns = i.store.dataset_namespaces(1).unwrap();
    assert!(
        ns.iter()
            .any(|(p, u)| p == "gx" && u.contains("google.com/kml/ext")),
        "{ns:?}"
    );
}

#[test]
fn every_feature_has_export_payload() {
    let dir = tempfile::tempdir().unwrap();
    let i = run(dir.path());
    let rows = i.store.export_features(1, None).unwrap();
    assert_eq!(rows.len(), 4);
    for row in &rows {
        let raw = row.raw_xml.as_deref().unwrap_or_default();
        assert!(
            raw.starts_with("<Placemark") || raw.starts_with("<GroundOverlay"),
            "{raw:.80}"
        );
        assert!(
            raw.ends_with("</Placemark>") || raw.ends_with("</GroundOverlay>"),
            "{raw:.80}"
        );
    }
    // Restricting to ids returns just those features, in document order.
    let one = i
        .store
        .export_features(1, Some(&[rows[2].id, rows[0].id]))
        .unwrap();
    assert_eq!(one.len(), 2);
    assert_eq!(one[0].id, rows[0].id);
    assert_eq!(one[1].id, rows[2].id);
}

#[test]
fn unsupported_elements_are_reported_without_inflating_children() {
    let dir = tempfile::tempdir().unwrap();
    let source = fixture(dir.path());
    let mut store = Store::open(&dir.path().join("lib.db")).unwrap();
    let report = ingest(
        &source,
        &mut store,
        &dir.path().join("scratch"),
        "report",
        &ArchiveLimits::default(),
    )
    .unwrap();

    let names: Vec<&str> = report.unsupported.iter().map(|(n, _)| n.as_str()).collect();
    assert!(names.contains(&"vendor:Widget"), "{names:?}");
    // An overlay footprint is modelled, so neither it nor its parts are listed.
    assert!(!names.contains(&"GroundOverlay"), "{names:?}");
    assert!(!names.contains(&"LatLonBox"), "{names:?}");
    assert!(!names.contains(&"north"), "{names:?}");
    // Modelled elements are never listed.
    assert!(!names.contains(&"Placemark"), "{names:?}");
    assert!(!names.contains(&"coordinates"), "{names:?}");

    // And the report survives in the index for the UI to show later.
    let stored = store.unsupported(report.dataset_id).unwrap();
    assert!(stored.iter().any(|(n, _)| n == "vendor:Widget"));
}

#[test]
fn original_markup_is_stored_for_export() {
    let dir = tempfile::tempdir().unwrap();
    let i = run(dir.path());
    let rows = i.store.features_all(1, 100).unwrap();
    let first = rows
        .iter()
        .find(|r| r.name.as_deref() == Some("Inner parcel & shed"))
        .expect("inner parcel row")
        .id;
    let raw = i.store.feature_raw_xml(first).unwrap().unwrap();
    assert!(raw.starts_with(r#"<Placemark id="a">"#), "{raw:.120}");
    assert!(raw.contains("<![CDATA[<b>Owner</b> <img src=\"files/icon.png\"/>]]>"));
    assert!(raw.contains("<innerBoundaryIs>"));
    assert!(raw.ends_with("</Placemark>"));
    // Coordinates survive byte-for-byte.
    assert!(raw.contains("-1.5,53.4,0"));
}

#[test]
fn source_archive_is_not_modified() {
    let dir = tempfile::tempdir().unwrap();
    let i = run(dir.path());
    assert_eq!(std::fs::read(&i.source).unwrap(), i.source_bytes);
}

#[test]
fn doctype_is_rejected_before_any_rows_are_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("evil.kml");
    std::fs::write(
        &path,
        r#"<?xml version="1.0"?><!DOCTYPE kml [<!ENTITY x "y">]><kml><Document><Placemark/></Document></kml>"#,
    )
    .unwrap();
    let mut store = Store::open(&dir.path().join("lib.db")).unwrap();
    let err = ingest(
        &path,
        &mut store,
        &dir.path().join("scratch"),
        "evil",
        &ArchiveLimits::default(),
    )
    .unwrap_err();
    assert!(format!("{err}").contains("DOCTYPE"), "{err}");
    // Nothing was committed.
    assert_eq!(
        store
            .features_in_bbox(1, -180.0, -90.0, 180.0, 90.0, 10)
            .unwrap_or_default()
            .len(),
        0
    );
}

#[test]
fn bare_kml_file_can_be_ingested() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plain.kml");
    std::fs::write(&path, KML).unwrap();
    let mut store = Store::open(&dir.path().join("lib2.db")).unwrap();
    let report = ingest(
        &path,
        &mut store,
        &dir.path().join("scratch"),
        "plain",
        &ArchiveLimits::default(),
    )
    .unwrap();
    assert_eq!(report.features, 4);
    assert_eq!(report.kml_bytes, KML.len() as u64);
}
