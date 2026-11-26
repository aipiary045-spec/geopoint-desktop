//! Cached measurements must equal what the geometry says, including after the
//! schema migration that adds them.

use std::io::Write;
use std::path::Path;

use geopoint_core::ingest::ingest;
use geopoint_core::kmz::ArchiveLimits;
use geopoint_core::measure::{measure_feature, Totals};
use geopoint_core::store::{Store, SCHEMA_VERSION};

const KML: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
  <Document>
    <name>Measured</name>
    <Folder><name>Parcels</name>
      <Placemark><name>Square</name>
        <Polygon><outerBoundaryIs><LinearRing><coordinates>
          0,0 0.01,0 0.01,0.01 0,0.01 0,0
        </coordinates></LinearRing></outerBoundaryIs></Polygon>
      </Placemark>
      <Placemark><name>Road</name>
        <LineString><coordinates>0,0 0.01,0</coordinates></LineString>
      </Placemark>
      <Placemark><name>Gate</name><Point><coordinates>0.005,0.005,0</coordinates></Point></Placemark>
    </Folder>
  </Document>
</kml>
"##;

fn fixture(dir: &Path) -> std::path::PathBuf {
    let path = dir.join("measured.kmz");
    let mut zw = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let opts = zip::write::SimpleFileOptions::default();
    zw.start_file("doc.kml", opts).unwrap();
    zw.write_all(KML.as_bytes()).unwrap();
    zw.finish().unwrap();
    path
}

fn measured(store: &Store, dataset_id: i64) -> Totals {
    let ids = store.feature_ids(dataset_id).unwrap();
    let mut geometry = store.geometries_for(&ids).unwrap();
    let mut totals = Totals::default();
    for id in &ids {
        totals.add(measure_feature(&geometry.remove(id).unwrap_or_default()));
    }
    totals
}

#[test]
fn cached_totals_match_the_geometry() {
    let dir = tempfile::tempdir().unwrap();
    let source = fixture(dir.path());
    let mut store = Store::open(&dir.path().join("lib.db")).unwrap();
    let report = ingest(
        &source,
        &mut store,
        &dir.path().join("scratch"),
        "measured",
        &ArchiveLimits::default(),
    )
    .unwrap();

    let expected = measured(&store, report.dataset_id);
    let ids = store.feature_ids(report.dataset_id).unwrap();
    let cached = store.totals_for(&ids).unwrap();

    assert_eq!(cached.polygons, expected.polygons);
    assert_eq!(cached.lines, expected.lines);
    assert_eq!(cached.points, expected.points);
    assert!((cached.area_m2 - expected.area_m2).abs() < 1e-6);
    assert!((cached.length_m - expected.length_m).abs() < 1e-6);
    assert!(cached.area_m2 > 1_000_000.0);
    assert!(cached.length_m > 1000.0);
}

#[test]
fn a_pre_v4_index_is_migrated_and_measured_on_open() {
    let dir = tempfile::tempdir().unwrap();
    let source = fixture(dir.path());
    let db = dir.path().join("lib.db");

    let dataset_id = {
        let mut store = Store::open(&db).unwrap();
        let report = ingest(
            &source,
            &mut store,
            &dir.path().join("scratch"),
            "measured",
            &ArchiveLimits::default(),
        )
        .unwrap();
        report.dataset_id
    };

    // Make the index look like v3: no measurement columns, older version.
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        for col in [
            "area_m2",
            "length_m",
            "has_polygon",
            "has_line",
            "has_point",
        ] {
            conn.execute_batch(&format!("ALTER TABLE feature DROP COLUMN {col};"))
                .unwrap();
        }
        conn.pragma_update(None, "user_version", 3).unwrap();
    }

    let store = Store::open(&db).unwrap();
    assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
    let ids = store.feature_ids(dataset_id).unwrap();
    let cached = store.totals_for(&ids).unwrap();
    assert!(cached.area_m2 > 1_000_000.0, "migration must fill totals");
    assert!(cached.length_m > 1000.0);
    assert_eq!(cached.polygons, 1);
}

#[test]
fn a_v5_index_recomputes_areas_cached_with_a_sphere_radius() {
    let dir = tempfile::tempdir().unwrap();
    let source = fixture(dir.path());
    let db = dir.path().join("lib.db");

    let dataset_id = {
        let mut store = Store::open(&db).unwrap();
        let report = ingest(
            &source,
            &mut store,
            &dir.path().join("scratch"),
            "measured",
            &ArchiveLimits::default(),
        )
        .unwrap();
        report.dataset_id
    };

    // What v5 stored for this ring: the spherical projection's 1,236,431 m²,
    // 0.45% above the geodesic 1,230,907.2 m². Write it back and mark the index
    // as v5, as if it had been imported before the change.
    let stale = 1_236_431.0;
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute(
            "UPDATE feature SET area_m2 = ?1 WHERE dataset_id = ?2",
            rusqlite::params![stale, dataset_id],
        )
        .unwrap();
        conn.pragma_update(None, "user_version", 5).unwrap();
    }

    let store = Store::open(&db).unwrap();
    assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
    let ids = store.feature_ids(dataset_id).unwrap();
    let cached = store.totals_for(&ids).unwrap();
    let error = (cached.area_m2 - 1_230_907.2).abs() / 1_230_907.2;
    assert!(
        error < 0.001,
        "area {:.1} m² is {:.3}% off the GeographicLib value",
        cached.area_m2,
        error * 100.0
    );
    assert!(
        (cached.area_m2 - stale).abs() > 1_000.0,
        "the v5 value survived the migration: {:.1}",
        cached.area_m2
    );
}
