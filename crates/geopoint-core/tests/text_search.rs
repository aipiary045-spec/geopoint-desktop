//! Finding a place by name, so the area can be put around it.

use std::io::Write;

use geopoint_core::ingest::ingest;
use geopoint_core::kmz::ArchiveLimits;
use geopoint_core::store::Store;

fn kml() -> String {
    r##"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2"><Document><name>Places</name>
  <Folder><name>Villages</name>
    <Placemark><name>Marston Vale</name><description>Forest park</description>
      <Point><coordinates>-0.5,52.0,0</coordinates></Point></Placemark>
    <Placemark><name>Marston Moretaine</name><description>Village green</description>
      <Point><coordinates>-0.4,52.1,0</coordinates></Point></Placemark>
    <Placemark><name>St John's</name><description>Church</description>
      <Point><coordinates>-0.45,52.05,0</coordinates></Point></Placemark>
  </Folder>
  <Placemark><name>Bedford</name><description>Marston Road runs through it</description>
    <Point><coordinates>-0.46,52.13,0</coordinates></Point></Placemark>
</Document></kml>
"##
    .to_string()
}

fn import_into(store: &mut Store, dir: &std::path::Path, file: &str) -> i64 {
    let path = dir.join(file);
    let mut zw = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    zw.start_file("doc.kml", zip::write::SimpleFileOptions::default())
        .unwrap();
    zw.write_all(kml().as_bytes()).unwrap();
    zw.finish().unwrap();
    ingest(
        &path,
        store,
        &dir.join(format!("{file}-scratch")),
        file,
        &ArchiveLimits::default(),
    )
    .unwrap()
    .dataset_id
}

fn setup() -> (tempfile::TempDir, Store, i64) {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("lib.db")).unwrap();
    let id = import_into(&mut store, dir.path(), "places.kmz");
    (dir, store, id)
}

fn names(hits: &[geopoint_core::store::SearchHit]) -> Vec<String> {
    hits.iter()
        .filter_map(|h| h.name.clone())
        .collect::<Vec<_>>()
}

#[test]
fn a_prefix_finds_names_and_descriptions_while_typing() {
    let (_dir, store, dataset) = setup();
    let hits = store.search_features(dataset, "marst", 20).unwrap();
    let found = names(&hits);
    // Two names start with the prefix; Bedford matches through its description.
    assert_eq!(found.len(), 3, "{found:?}");
    assert!(found.contains(&"Marston Vale".to_string()));
    assert!(found.contains(&"Marston Moretaine".to_string()));

    let narrowed = store.search_features(dataset, "marston more", 20).unwrap();
    assert_eq!(names(&narrowed), vec!["Marston Moretaine".to_string()]);
}

#[test]
fn matching_ignores_case() {
    let (_dir, store, dataset) = setup();
    let hits = store.search_features(dataset, "MARSTON VALE", 20).unwrap();
    assert_eq!(names(&hits), vec!["Marston Vale".to_string()]);
}

#[test]
fn descriptions_are_searchable_too() {
    let (_dir, store, dataset) = setup();
    let hits = store.search_features(dataset, "road", 20).unwrap();
    assert_eq!(names(&hits), vec!["Bedford".to_string()]);
}

#[test]
fn punctuation_in_names_is_not_query_syntax() {
    let (_dir, store, dataset) = setup();
    let hits = store.search_features(dataset, "john", 20).unwrap();
    assert_eq!(names(&hits), vec!["St John's".to_string()]);
    // Operator-shaped input must not become a syntax error either.
    for query in ["\"", "*", "AND", "NEAR(", "a -b", "  "] {
        assert!(store.search_features(dataset, query, 20).is_ok(), "{query}");
    }
    assert!(store.search_features(dataset, "  ", 20).unwrap().is_empty());
}

#[test]
fn hits_carry_their_folder_and_location() {
    let (_dir, store, dataset) = setup();
    let hits = store.search_features(dataset, "moretaine", 20).unwrap();
    assert_eq!(hits.len(), 1);
    let hit = &hits[0];
    assert_eq!(hit.folder.as_deref(), Some("Villages"));
    assert!(hit.lon.unwrap() < -0.3 && hit.lat.unwrap() > 52.0);
}

#[test]
fn results_respect_the_limit_and_the_dataset() {
    let (dir, mut store, first) = setup();
    assert_eq!(store.search_features(first, "marston", 1).unwrap().len(), 1);
    assert!(store
        .search_features(first, "nothing-like-this", 20)
        .unwrap()
        .is_empty());

    let other = import_into(&mut store, dir.path(), "other.kmz");
    let hits = store.search_features(other, "bedford", 20).unwrap();
    assert_eq!(hits.len(), 1);
    assert!(hits
        .iter()
        .all(|h| h.name.as_deref() != Some("Marston Vale")));
}

#[test]
fn a_v4_library_gets_its_text_index_rebuilt_on_open() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("lib.db")).unwrap();
    let dataset = import_into(&mut store, dir.path(), "places.kmz");
    drop(store);

    // A v4 index has features but no text index at all.
    {
        let conn = rusqlite::Connection::open(dir.path().join("lib.db")).unwrap();
        conn.execute_batch("DROP TABLE feature_fts;").unwrap();
        conn.pragma_update(None, "user_version", 4).unwrap();
    }

    let store = Store::open(&dir.path().join("lib.db")).unwrap();
    let hits = store.search_features(dataset, "marston", 20).unwrap();
    assert_eq!(hits.len(), 3, "rebuild on open did not restore the index");
}
