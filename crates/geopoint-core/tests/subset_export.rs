//! End-to-end tests for subset KMZ export and its validation.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use geopoint_core::export::{export_subset, SubsetOptions};
use geopoint_core::kmz::read_kml;
use geopoint_core::tree::Document;
use geopoint_core::validate::validate_subset;
use zip::write::SimpleFileOptions;

const ICON: &[u8] = b"\x89PNG\r\n\x1a\nicon-bytes-0123456789";
const PHOTO: &[u8] = b"\xff\xd8\xff\xe0jpeg-bytes";

const KML: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2"
     xmlns:gx="http://www.google.com/kml/ext/2.2"
     xmlns:vendor="http://example.com/vendor">
  <Document>
    <name>Parcels</name>
    <Schema id="schema1" name="Parcel"><SimpleField name="owner" type="string"/></Schema>
    <Style id="shared"><IconStyle><Icon><href>files/icon.png</href></Icon></IconStyle></Style>
    <StyleMap id="map1">
      <Pair><key>normal</key><styleUrl>#shared</styleUrl></Pair>
    </StyleMap>
    <Folder>
      <name>North</name>
      <description>Northern district</description>
      <Folder><name>Deep</name>
        <Folder><name>Deeper</name>
          <Placemark id="p-inner">
            <name>Inner parcel &amp; shed</name>
            <description><![CDATA[<b>Owner</b> <img src="files/icon.png"/>]]></description>
            <styleUrl>#map1</styleUrl>
            <ExtendedData>
              <SchemaData schemaUrl="#schema1">
                <SimpleData name="owner">Ann</SimpleData>
              </SchemaData>
            </ExtendedData>
            <Polygon>
              <outerBoundaryIs><LinearRing>
                <coordinates>-1.500000,53.400000,0 -1.400000,53.400000,0 -1.400000,53.500000,0 -1.500000,53.400000,0</coordinates>
              </LinearRing></outerBoundaryIs>
            </Polygon>
          </Placemark>
          <Placemark id="p-out">
            <name>Other point</name>
            <Point><coordinates>10.000000,20.000000,5</coordinates></Point>
          </Placemark>
          <Placemark id="p-track">
            <name>Tracked</name>
            <gx:Track>
              <when>2024-01-01T00:00:00Z</when>
              <gx:coord>-1.45 53.45 100</gx:coord>
            </gx:Track>
            <vendor:custom prop="keep">vendor payload</vendor:custom>
          </Placemark>
        </Folder>
      </Folder>
    </Folder>
    <GroundOverlay><name>overlay</name><Icon><href>files/photo.jpg</href></Icon></GroundOverlay>
    <NetworkLink><name>remote</name><Link><href>http://example.com/data.kml</href></Link></NetworkLink>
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
    zw.start_file("files/photo.jpg", opts).unwrap();
    zw.write_all(PHOTO).unwrap();
    zw.finish().unwrap();
    path
}

fn zip_entries(path: &Path) -> Vec<String> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let names: Vec<String> = z.file_names().map(|s| s.to_string()).collect();
    let _ = &mut z;
    names
}

fn entry_bytes(path: &Path, name: &str) -> Vec<u8> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut e = z.by_name(name).unwrap();
    let mut out = Vec::new();
    e.read_to_end(&mut out).unwrap();
    out
}

#[test]
fn exports_every_feature_by_default() {
    let dir = tempfile::tempdir().unwrap();
    let src = fixture(dir.path());
    let out = dir.path().join("all.kmz");

    let report = export_subset(&src, &out, &SubsetOptions::default()).unwrap();

    // Three placemarks plus the GroundOverlay.
    assert_eq!(report.features, 4);
    assert_eq!(report.folders, 3, "North/Deep/Deeper retained");
    assert!(report.source_unchanged);

    let doc = Document::parse(&read_kml(&out).unwrap()).unwrap();
    let idx = doc.index();
    let names: Vec<_> = idx
        .features
        .iter()
        .map(|f| f.name.clone().unwrap())
        .collect();
    assert_eq!(
        names,
        vec!["Inner parcel & shed", "Other point", "Tracked", "overlay"]
    );
}

#[test]
fn doc_kml_is_the_first_and_only_kml_entry() {
    let dir = tempfile::tempdir().unwrap();
    let src = fixture(dir.path());
    let out = dir.path().join("all.kmz");
    export_subset(&src, &out, &SubsetOptions::default()).unwrap();

    let names = zip_entries(&out);
    assert_eq!(names.first().map(String::as_str), Some("doc.kml"));
    assert_eq!(
        names.iter().filter(|n| n.ends_with(".kml")).count(),
        1,
        "exactly one .kml entry"
    );
}

#[test]
fn subset_keeps_only_ancestor_folders_and_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let src = fixture(dir.path());
    let out = dir.path().join("one.kmz");

    export_subset(
        &src,
        &out,
        &SubsetOptions {
            include_ids: Some(vec![0]),
            ..Default::default()
        },
    )
    .unwrap();

    let doc = Document::parse(&read_kml(&out).unwrap()).unwrap();
    let idx = doc.index();
    assert_eq!(idx.features.len(), 1);
    assert_eq!(
        idx.features[0].folder_path,
        vec![
            "North".to_string(),
            "Deep".to_string(),
            "Deeper".to_string()
        ]
    );
    assert_eq!(idx.folders.len(), 3);
    let xml = read_kml(&out).unwrap();
    assert!(xml.contains("Northern district"), "folder description kept");
    assert!(!xml.contains("Other point"), "unselected feature absent");
    assert!(xml.contains("<Placemark id=\"p-inner\">"));
}

#[test]
fn style_and_schema_closure_is_complete() {
    let dir = tempfile::tempdir().unwrap();
    let src = fixture(dir.path());
    let out = dir.path().join("one.kmz");
    export_subset(
        &src,
        &out,
        &SubsetOptions {
            include_ids: Some(vec![0]),
            ..Default::default()
        },
    )
    .unwrap();

    let xml = read_kml(&out).unwrap();
    assert!(
        xml.contains(r#"<StyleMap id="map1">"#),
        "referenced StyleMap"
    );
    assert!(xml.contains(r#"<Style id="shared">"#), "transitive Style");
    assert!(xml.contains(r#"<Schema id="schema1""#), "Schema re-emitted");
    assert!(xml.contains("<SimpleData name=\"owner\">Ann</SimpleData>"));
}

#[test]
fn resources_are_copied_byte_identical_and_paths_preserved() {
    let dir = tempfile::tempdir().unwrap();
    let src = fixture(dir.path());
    let out = dir.path().join("one.kmz");
    let report = export_subset(
        &src,
        &out,
        &SubsetOptions {
            include_ids: Some(vec![0]),
            ..Default::default()
        },
    )
    .unwrap();

    assert_eq!(entry_bytes(&out, "files/icon.png"), ICON);
    assert_eq!(read_kml(&out).unwrap().matches("files/icon.png").count(), 2);
    assert!(report
        .resources
        .iter()
        .any(|r| r.output_entry == "files/icon.png" && !r.rewritten));
}

#[test]
fn unknown_namespace_prefix_is_declared_on_the_output_root() {
    let dir = tempfile::tempdir().unwrap();
    let src = fixture(dir.path());
    let out = dir.path().join("track.kmz");
    export_subset(
        &src,
        &out,
        &SubsetOptions {
            include_ids: Some(vec![2]),
            ..Default::default()
        },
    )
    .unwrap();

    let xml = read_kml(&out).unwrap();
    let root = xml.lines().take(3).collect::<String>();
    assert!(
        root.contains("xmlns:vendor=\"http://example.com/vendor\""),
        "{root}"
    );
    assert!(xml.contains("<vendor:custom prop=\"keep\">vendor payload</vendor:custom>"));
    assert!(xml.contains("<gx:coord>-1.45 53.45 100</gx:coord>"));
}

#[test]
fn coordinates_are_byte_identical() {
    let dir = tempfile::tempdir().unwrap();
    let src = fixture(dir.path());
    let out = dir.path().join("one.kmz");
    export_subset(
        &src,
        &out,
        &SubsetOptions {
            include_ids: Some(vec![1]),
            ..Default::default()
        },
    )
    .unwrap();

    let xml = read_kml(&out).unwrap();
    assert!(xml.contains("<coordinates>10.000000,20.000000,5</coordinates>"));
}

#[test]
fn non_portable_constructs_are_reported_not_silently_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let src = fixture(dir.path());
    let out = dir.path().join("all.kmz");
    let report = export_subset(&src, &out, &SubsetOptions::default()).unwrap();

    let warnings = report.warnings.join("\n");
    assert!(warnings.contains("NetworkLink"), "{warnings}");
    let xml = read_kml(&out).unwrap();
    assert!(!xml.contains("NetworkLink"));
    // An overlay is a selected feature now, so it is kept rather than warned
    // about; a NetworkLink still cannot be part of a standalone file.
    assert!(xml.contains("<GroundOverlay>"));
}

#[test]
fn validation_round_trips_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let src = fixture(dir.path());
    let out = dir.path().join("all.kmz");
    export_subset(&src, &out, &SubsetOptions::default()).unwrap();

    let report = validate_subset(&src, &out, &[0, 1, 2, 3]).unwrap();
    assert!(report.ok, "mismatches: {:#?}", report.mismatches);
    assert_eq!(report.exported_features, 4);
}

#[test]
fn validation_detects_a_tampered_export() {
    let dir = tempfile::tempdir().unwrap();
    let src = fixture(dir.path());
    let out = dir.path().join("tampered.kmz");

    // Write an export that is missing one feature, by hand.
    let mut zw = zip::ZipWriter::new(std::fs::File::create(&out).unwrap());
    zw.start_file("doc.kml", SimpleFileOptions::default())
        .unwrap();
    let broken = KML.replace("<Placemark id=\"p-out\">", "<Placemark id=\"renamed\">");
    zw.write_all(broken.as_bytes()).unwrap();
    zw.finish().unwrap();

    let report = validate_subset(&src, &out, &[0, 1]).unwrap();
    assert!(!report.ok);
    assert!(!report.mismatches.is_empty());
}

#[test]
fn original_is_never_modified_and_no_part_file_survives() {
    let dir = tempfile::tempdir().unwrap();
    let src = fixture(dir.path());
    let before = std::fs::read(&src).unwrap();
    let out = dir.path().join("all.kmz");

    export_subset(&src, &out, &SubsetOptions::default()).unwrap();

    assert_eq!(
        std::fs::read(&src).unwrap(),
        before,
        "source bytes unchanged"
    );
    assert!(out.exists());
    assert!(!dir.path().join("all.kmz.part").exists());
}

#[test]
fn empty_selection_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let src = fixture(dir.path());
    let out = dir.path().join("none.kmz");

    let err = export_subset(
        &src,
        &out,
        &SubsetOptions {
            include_ids: Some(vec![]),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(matches!(
        err,
        geopoint_core::export::ExportError::EmptySelection
    ));
    assert!(!out.exists());
}
