//! Deleting a dataset must remove every derived row, not just the name.
//!
//! SQLite foreign keys are off for this connection, and the R*Tree and FTS5
//! tables have no foreign keys at all, so a naive `DELETE FROM dataset` would
//! leave geometry, search entries and bounding boxes behind. This pins each
//! table down, including that a re-import after deletion does not resurrect a
//! stale full-text row.

use std::path::Path;

use geopoint_core::ingest::ingest;
use geopoint_core::kmz::ArchiveLimits;
use geopoint_core::store::Store;

const FIRST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
  <Document>
    <Style id="s"><IconStyle><Icon><href>files/icon.png</href></Icon></IconStyle></Style>
    <Folder><name>Yard</name>
      <Placemark id="a"><name>Shed</name>
        <Point><coordinates>0,0,0</coordinates></Point></Placemark>
      <Placemark id="b"><name>Barn</name>
        <Point><coordinates>0.1,0.1,0</coordinates></Point></Placemark>
    </Folder>
  </Document>
</kml>
"#;

const SECOND: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
  <Document>
    <Placemark id="c"><name>Windmill</name>
      <Point><coordinates>1,1,0</coordinates></Point></Placemark>
  </Document>
</kml>
"#;

fn ingest_one(store: &mut Store, dir: &Path, file: &str, kml: &str, name: &str) -> i64 {
    let path = dir.join(file);
    std::fs::write(&path, kml).unwrap();
    let scratch = dir.join("scratch");
    ingest(&path, store, &scratch, name, &ArchiveLimits::default())
        .unwrap()
        .dataset_id
}

#[test]
fn deleting_a_dataset_removes_its_derived_rows() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("lib.db")).unwrap();
    let first = ingest_one(&mut store, dir.path(), "a.kml", FIRST, "Yard file");
    let second = ingest_one(&mut store, dir.path(), "b.kml", SECOND, "Windmill file");

    assert_eq!(store.features_all(first, 100).unwrap().len(), 2);
    assert_eq!(store.folder_items(first).unwrap().len(), 1, "folder name");

    store.delete_dataset(first).unwrap();

    assert_eq!(store.features_all(first, 100).unwrap().len(), 0);
    assert!(store.feature_ids(first).unwrap().is_empty());
    assert!(
        store
            .features_in_bbox(first, -180.0, -90.0, 180.0, 90.0, 100)
            .unwrap()
            .is_empty(),
        "bbox rows survived the delete"
    );
    assert!(store.folder_rows(first).unwrap().is_empty());
    assert!(store.folder_items(first).unwrap().is_empty());
    assert!(store.document_items(first).unwrap().is_empty());
    assert!(store.unsupported(first).unwrap().is_empty());
    assert_eq!(store.style_count(first).unwrap(), 0);
    assert_eq!(store.folder_count(first).unwrap(), 0);
    assert!(store.search_features(first, "shed", 10).unwrap().is_empty());

    // The other dataset is untouched.
    let rows = store.list_datasets().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, second);
    let remaining = store.features_all(second, 100).unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].name.as_deref(), Some("Windmill"));
    assert_eq!(
        store.search_features(second, "windmill", 10).unwrap().len(),
        1
    );
}

#[test]
fn a_reimport_after_deletion_does_not_duplicate_search_hits() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("lib.db")).unwrap();
    let first = ingest_one(&mut store, dir.path(), "a.kml", FIRST, "Yard file");
    store.delete_dataset(first).unwrap();

    // SQLite reuses the freed rowid here, so stale FTS entries would match the
    // new feature and return it twice.
    let again = ingest_one(&mut store, dir.path(), "a.kml", FIRST, "Yard file");
    let hits = store.search_features(again, "shed", 10).unwrap();
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].name.as_deref(), Some("Shed"));
}

#[test]
fn deleting_a_missing_dataset_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("lib.db")).unwrap();
    let err = store.delete_dataset(999).unwrap_err();
    assert!(format!("{err}").contains("does not exist"), "{err}");
}
