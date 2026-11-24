//! Removing a dataset, keeping or deleting its stored original, and leaving no
//! decoded KML behind.

mod common;

use common::make_kmz;
use geopoint_app::Library;
use std::path::Path;

const KML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
  <Document>
    <Placemark id="a"><name>Shed</name>
      <Point><coordinates>0,0,0</coordinates></Point></Placemark>
    <Placemark id="b"><name>Barn</name>
      <Point><coordinates>0.1,0.1,0</coordinates></Point></Placemark>
  </Document>
</kml>
"#;

fn imported(dir: &Path) -> (Library, i64, std::path::PathBuf) {
    let src = dir.join("input.kmz");
    make_kmz(&src, KML);
    let mut lib = Library::open(&dir.join("library")).unwrap();
    let summary = lib.import(&src, Some("Farms")).unwrap();
    assert!(!summary.deduplicated);
    (lib, summary.dataset_id, summary.stored)
}

#[test]
fn the_decoded_kml_does_not_stay_in_scratch() {
    let dir = tempfile::tempdir().unwrap();
    let (lib, _id, _stored) = imported(dir.path());
    let mut entries = std::fs::read_dir(lib.root().join("scratch")).unwrap();
    assert!(
        entries.next().is_none(),
        "decoded KML was left behind after import"
    );
}

#[test]
fn storage_reports_the_index_and_the_originals() {
    let dir = tempfile::tempdir().unwrap();
    let (lib, _id, stored) = imported(dir.path());
    let storage = lib.storage().unwrap();
    assert_eq!(storage.datasets, 1);
    assert!(storage.index_bytes > 0, "index size not reported");
    assert_eq!(
        storage.originals_bytes,
        std::fs::metadata(&stored).unwrap().len()
    );
    let dataset = &lib.datasets().unwrap()[0];
    assert_eq!(dataset.archive_bytes, storage.originals_bytes);
}

#[test]
fn deleting_the_index_keeps_the_original_and_allows_reimport() {
    let dir = tempfile::tempdir().unwrap();
    let (mut lib, id, stored) = imported(dir.path());

    lib.delete_dataset(id, false).unwrap();

    assert!(lib.datasets().unwrap().is_empty());
    assert!(stored.is_file(), "original deleted without being asked");
    assert!(lib.storage().unwrap().originals_bytes > 0);
    let scratch = lib.root().join("scratch");
    assert_eq!(std::fs::read_dir(&scratch).unwrap().count(), 0);

    // The kept original still allows the dataset to come back, and the stored
    // copy is reused rather than duplicated.
    let again = lib.import(&stored, Some("Farms")).unwrap();
    assert_eq!(again.features, 2);
    assert_eq!(lib.datasets().unwrap().len(), 1);
    assert_eq!(
        std::fs::read_dir(lib.root().join("originals"))
            .unwrap()
            .count(),
        1
    );
    assert_eq!(
        lib.datasets().unwrap()[0].archive_bytes,
        std::fs::metadata(&stored).unwrap().len()
    );
}

#[test]
fn deleting_the_original_frees_the_archive() {
    let dir = tempfile::tempdir().unwrap();
    let (mut lib, id, stored) = imported(dir.path());
    assert!(stored.is_file());

    lib.delete_dataset(id, true).unwrap();

    assert!(
        !stored.exists(),
        "stored original survived an explicit delete"
    );
    assert!(lib.datasets().unwrap().is_empty());
    let storage = lib.storage().unwrap();
    assert_eq!(storage.datasets, 0);
    assert_eq!(storage.originals_bytes, 0);
}

#[test]
fn deleting_an_unknown_dataset_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let (mut lib, _id, _stored) = imported(dir.path());
    let err = lib.delete_dataset(999, false).unwrap_err();
    assert!(format!("{err}").contains("does not exist"), "{err}");
}

#[test]
fn a_bare_kml_source_is_never_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("plain.kml");
    std::fs::write(&src, KML).unwrap();
    let before = std::fs::read(&src).unwrap();
    let mut lib = Library::open(&dir.path().join("library")).unwrap();

    let summary = lib.import(&src, Some("Plain")).unwrap();

    assert_eq!(std::fs::read(&src).unwrap(), before, "source was modified");
    assert!(summary.stored.is_file());
    assert_eq!(std::fs::read(&summary.stored).unwrap(), before);
}
