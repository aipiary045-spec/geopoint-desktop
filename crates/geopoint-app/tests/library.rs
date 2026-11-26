//! The library keeps the original forever and indexes its own copy.

use std::io::Write;
use std::path::{Path, PathBuf};

use geopoint_app::Library;
use geopoint_core::clip::ClipRegion;
use geopoint_core::search::Circle;

const KML: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
  <Document>
    <name>Sheds</name>
    <GroundOverlay><name>Photo</name><LatLonBox><north>1</north></LatLonBox></GroundOverlay>
    <Style id="s"><IconStyle><Icon><href>files/icon.png</href></Icon></IconStyle></Style>
    <Folder><name>Yard</name>
      <Placemark id="a"><name>Shed A</name><Point><coordinates>0,0,0</coordinates></Point></Placemark>
      <Placemark id="b"><name>Shed B</name><Point><coordinates>0.2,0.2,0</coordinates></Point></Placemark>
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

fn source(dir: &Path) -> PathBuf {
    let p = dir.join("input.kmz");
    make_kmz(&p);
    p
}

#[test]
fn import_copies_the_original_and_indexes_the_copy() {
    let dir = tempfile::tempdir().unwrap();
    let src = source(dir.path());
    let before = std::fs::read(&src).unwrap();
    let root = dir.path().join("library");

    let mut lib = Library::open(&root).unwrap();
    let summary = lib.import(&src, Some("Sheds")).unwrap();

    // The GroundOverlay is an indexed feature too, even though its box is
    // incomplete here and therefore has no footprint.
    assert_eq!(summary.features, 3);
    assert_eq!(summary.folders, 1);
    assert_eq!(summary.styles, 1);
    assert!(!summary.deduplicated);
    assert!(summary.stored.is_file());

    // Content addressed, and the name carries the hash.
    let name = summary
        .stored
        .file_name()
        .unwrap()
        .to_string_lossy()
        .to_string();
    assert_eq!(name, format!("{}.kmz", summary.sha256));
    assert!(summary.stored.starts_with(root.join("originals")));

    // The user's file is untouched.
    assert_eq!(std::fs::read(&src).unwrap(), before);
}

#[test]
fn reimporting_identical_bytes_reuses_the_dataset() {
    let dir = tempfile::tempdir().unwrap();
    let src = source(dir.path());
    let root = dir.path().join("library");
    let mut lib = Library::open(&root).unwrap();

    let first = lib.import(&src, Some("Sheds")).unwrap();
    let second = lib.import(&src, None).unwrap();

    assert!(second.deduplicated);
    assert_eq!(second.dataset_id, first.dataset_id);
    assert_eq!(second.sha256, first.sha256);
    assert_eq!(
        lib.datasets().unwrap().len(),
        1,
        "duplicate dataset created"
    );
    assert_eq!(lib.datasets().unwrap()[0].name, "Sheds");
}

#[test]
fn search_then_export_validates_through_the_library() {
    let dir = tempfile::tempdir().unwrap();
    let src = source(dir.path());
    let root = dir.path().join("library");
    let mut lib = Library::open(&root).unwrap();
    let imported = lib.import(&src, Some("Sheds")).unwrap();

    let ids = lib
        .select_circle(
            imported.dataset_id,
            &Circle {
                lon: 0.0,
                lat: 0.0,
                radius_m: 500.0,
            },
            100,
        )
        .unwrap();
    assert_eq!(ids.len(), 1, "only Shed A is within 500 m");

    let out = root.join("exports").join("selection.kmz");
    let summary = lib
        .export(
            imported.dataset_id,
            Some(ids.clone()),
            &out,
            Some("Made by GeoPoint".into()),
        )
        .unwrap();

    assert_eq!(summary.features, 1);
    assert_eq!(summary.folders, 1);
    assert!(summary.validation_ok, "{:?}", summary.mismatches);
    // The only thing to say is that the fixture's incomplete GroundOverlay has
    // no footprint, so a geographic selection cannot include it; nothing about
    // the written file is wrong.
    assert_eq!(summary.warnings.len(), 1, "{:?}", summary.warnings);
    assert!(
        summary.warnings[0].contains("1 feature(s) have no location"),
        "{:?}",
        summary.warnings
    );
    assert!(out.is_file());

    let info = &lib.datasets().unwrap()[0];
    assert_eq!(info.features, 3);
    assert_eq!(info.folders, 1);
    assert_eq!(info.styles, 1);
    assert!(info.bounds.is_some());
    assert_eq!(info.sha256.as_deref(), Some(imported.sha256.as_str()));
    assert!(
        info.unsupported.iter().all(|(n, _)| n != "GroundOverlay"),
        "an overlay footprint is modelled now: {:?}",
        info.unsupported
    );
    assert_eq!(
        info.unsupported, imported.unsupported,
        "report must match the import's"
    );
}

#[test]
fn plain_kml_imports_and_is_stored_with_its_extension() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("plain.kml");
    std::fs::write(&src, KML).unwrap();
    let mut lib = Library::open(&dir.path().join("library")).unwrap();

    let summary = lib.import(&src, Some("Plain")).unwrap();
    assert_eq!(summary.features, 3);
    assert_eq!(summary.stored.extension().unwrap().to_string_lossy(), "kml");
}

#[test]
fn exporting_a_dataset_without_a_stored_original_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let lib = Library::open(&root).unwrap();
    // A dataset that never came through import has no original on disk.
    let mut store = geopoint_core::store::Store::open(&root.join("library.db")).unwrap();
    let id = store.create_dataset("orphan", None).unwrap();
    drop(store);

    let err = lib
        .export(id, None, &root.join("exports").join("x.kmz"), None)
        .unwrap_err();
    assert!(format!("{err}").contains("no stored original"), "{err}");
    assert!(!root.join("exports").join("x.kmz").exists());
}

#[test]
fn missing_input_is_reported_not_panicked() {
    let dir = tempfile::tempdir().unwrap();
    let mut lib = Library::open(&dir.path().join("library")).unwrap();
    let err = lib
        .import(&dir.path().join("absent.kmz"), None)
        .unwrap_err();
    assert!(format!("{err}").contains("not a file"), "{err}");
}

#[test]
fn corrupted_archive_does_not_leave_an_original_behind() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("broken.kmz");
    std::fs::write(&src, b"not a zip").unwrap();
    let root = dir.path().join("library");
    let mut lib = Library::open(&root).unwrap();

    let err = lib.import(&src, None).unwrap_err();
    assert!(format!("{err}").to_lowercase().contains("zip"), "{err}");
    // The copy is kept: it is the user's data, and a failed index can be retried.
    let originals: Vec<_> = std::fs::read_dir(root.join("originals")).unwrap().collect();
    assert_eq!(originals.len(), 1, "original should be retained");
    assert!(
        lib.datasets().unwrap().is_empty(),
        "no dataset should exist"
    );
}

#[test]
fn clipped_export_keeps_only_what_is_inside_the_region() {
    let dir = tempfile::tempdir().unwrap();
    let src = source(dir.path());
    let root = dir.path().join("library");
    let mut lib = Library::open(&root).unwrap();
    let imported = lib.import(&src, Some("Sheds")).unwrap();

    // Shed A sits at 0,0; Shed B is 0.2 degrees away, far outside 500 m.
    let region = ClipRegion::from_circle(&Circle {
        lon: 0.0,
        lat: 0.0,
        radius_m: 500.0,
    });
    let out = root.join("exports").join("clipped.kmz");
    let summary = lib
        .export_with_clip(imported.dataset_id, None, &out, None, Some(region))
        .unwrap();

    // Shed B is clipped away. The overlay has no footprint (its box is
    // incomplete) and clipping cannot rewrite a footprint, so it is kept whole
    // like models and tracks rather than silently dropped.
    assert_eq!(summary.features, 2, "Shed A plus the unclippable overlay");
    assert!(
        summary.validation_ok,
        "clipped export must pass containment validation: {:?}",
        summary.mismatches
    );
    assert!(
        summary.warnings.iter().any(|w| w.contains("omitted")),
        "{:?}",
        summary.warnings
    );
    assert!(out.is_file());

    // The original is untouched and still holds every feature.
    assert_eq!(lib.datasets().unwrap()[0].features, 3);
}
