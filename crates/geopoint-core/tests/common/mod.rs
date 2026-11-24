//! Fixture helpers shared by integration tests that ingest a KML string.

use geopoint_core::ingest::ingest;
use geopoint_core::kmz::ArchiveLimits;
use geopoint_core::store::Store;

/// Ingest `kml` as a new library and return the store plus its temp dir.
pub fn ingest_kml(kml: &str, name: &str) -> (Store, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source.kml");
    std::fs::write(&path, kml).unwrap();
    let mut store = Store::open(&dir.path().join("lib.db")).unwrap();
    ingest(
        &path,
        &mut store,
        &dir.path().join("scratch"),
        name,
        &ArchiveLimits::default(),
    )
    .unwrap();
    (store, dir)
}

pub fn id_of(store: &Store, name: &str) -> i64 {
    store
        .features_all(1, 100)
        .unwrap()
        .into_iter()
        .find(|f| f.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no feature named {name}"))
        .id
}
