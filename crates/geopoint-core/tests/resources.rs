//! Resource references must survive the trip: copied where the file points,
//! and the written href must match where the resource actually is.

use std::io::Write;

use geopoint_core::export::{export_dataset, DatasetExportOptions};
use geopoint_core::ingest::ingest;
use geopoint_core::kmz::ArchiveLimits;
use geopoint_core::store::Store;
use geopoint_core::validate::validate_dataset_export;

const KML: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
  <Document>
    <name>Icons</name>
    <Style id="dotslash"><IconStyle><Icon><href>./files/dot.png</href></Icon></IconStyle></Style>
    <Style id="backslash"><IconStyle><Icon><href>files\back.png</href></Icon></IconStyle></Style>
    <Style id="encoded"><IconStyle><Icon><href>files/my%20space.png</href></Icon></IconStyle></Style>
    <Style id="plain"><IconStyle><Icon><href>files/plain.png</href></Icon></IconStyle></Style>
    <Style id="outside"><IconStyle><Icon><href>../outside.png</href></Icon></IconStyle></Style>
    <Style id="missing"><IconStyle><Icon><href>files/missing.png</href></Icon></IconStyle></Style>
    <Folder><name>Yard</name>
      <Placemark><name>A</name><Point><coordinates>0,0,0</coordinates></Point></Placemark>
    </Folder>
  </Document>
</kml>
"##;

fn fixture(dir: &std::path::Path) -> std::path::PathBuf {
    let path = dir.join("icons.kmz");
    let mut zw = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let opts = zip::write::SimpleFileOptions::default();
    zw.start_file("doc.kml", opts).unwrap();
    zw.write_all(KML.as_bytes()).unwrap();
    for (name, bytes) in [
        ("files/dot.png", &b"dot"[..]),
        ("files/back.png", &b"back"[..]),
        ("files/my space.png", &b"space"[..]),
        ("files/plain.png", &b"plain"[..]),
    ] {
        zw.start_file(name, opts).unwrap();
        zw.write_all(bytes).unwrap();
    }
    zw.finish().unwrap();
    path
}

fn entries(path: &std::path::Path) -> Vec<String> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    (0..zip.len())
        .map(|i| zip.by_index(i).unwrap().name().to_string())
        .collect()
}

fn exported() -> (
    tempfile::TempDir,
    geopoint_core::export::ExportReport,
    String,
) {
    let dir = tempfile::tempdir().unwrap();
    let source = fixture(dir.path());
    let mut store = Store::open(&dir.path().join("lib.db")).unwrap();
    ingest(
        &source,
        &mut store,
        &dir.path().join("scratch"),
        "icons",
        &ArchiveLimits::default(),
    )
    .unwrap();
    let out = dir.path().join("out.kmz");
    let report =
        export_dataset(&store, 1, &source, &out, &DatasetExportOptions::default()).unwrap();

    let mut zip = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    let name = (0..zip.len())
        .map(|i| zip.by_index(i).unwrap().name().to_string())
        .find(|n| n.ends_with(".kml"))
        .unwrap();
    let mut kml = String::new();
    std::io::Read::read_to_string(&mut zip.by_name(&name).unwrap(), &mut kml).unwrap();
    (dir, report, kml)
}

#[test]
fn hrefs_that_needed_normalising_are_rewritten_to_the_real_entry() {
    let (_dir, report, kml) = exported();

    // ./, backslashes and percent escapes all point at real entries now.
    assert!(kml.contains("<href>files/dot.png</href>"), "{kml}");
    assert!(kml.contains("<href>files/back.png</href>"), "{kml}");
    assert!(kml.contains("<href>files/my space.png</href>"), "{kml}");
    assert!(!kml.contains("%20"), "percent escapes must be resolved");
    assert!(
        !kml.contains("files\\back.png"),
        "backslashes left in markup"
    );

    // A path that was already correct is left exactly as written.
    assert!(kml.contains("<href>files/plain.png</href>"), "{kml}");

    let entries = entries(&_dir.path().join("out.kmz"));
    for wanted in [
        "files/dot.png",
        "files/back.png",
        "files/my space.png",
        "files/plain.png",
    ] {
        assert!(entries.iter().any(|e| e == wanted), "missing {wanted}");
    }

    // The report must say which ones were rewritten, not silently change them.
    let rewritten: Vec<&str> = report
        .resources
        .iter()
        .filter(|r| r.rewritten)
        .map(|r| r.output_entry.as_str())
        .collect();
    assert_eq!(rewritten.len(), 3, "{rewritten:?}");
    assert!(!rewritten.contains(&"files/plain.png"));
}

#[test]
fn resources_that_cannot_be_carried_are_reported_and_left_alone() {
    let (_dir, report, kml) = exported();

    assert!(
        report.warnings.iter().any(|w| w.contains("../outside.png")),
        "{:?}",
        report.warnings
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.contains("files/missing.png")),
        "{:?}",
        report.warnings
    );
    // Unresolvable hrefs stay as they were rather than pointing somewhere wrong.
    assert!(kml.contains("<href>../outside.png</href>"), "{kml}");
    assert!(kml.contains("<href>files/missing.png</href>"), "{kml}");
}

#[test]
fn rewritten_resources_still_validate() {
    let (dir, _report, _kml) = exported();
    let mut store = Store::open(&dir.path().join("lib.db")).unwrap();
    ingest(
        &fixture(dir.path()),
        &mut store,
        &dir.path().join("scratch2"),
        "icons2",
        &ArchiveLimits::default(),
    )
    .unwrap();
    let report = validate_dataset_export(
        &store,
        2,
        &dir.path().join("out.kmz"),
        &dir.path().join("verify"),
        None,
    )
    .unwrap();
    assert!(report.ok, "{:?}", report.mismatches);
}
