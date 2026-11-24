//! `gx:Track` placemarks are geometry, not decoration.
//!
//! A track keeps its positions in `gx:coord`, not `<coordinates>`, so without
//! explicit handling the placemark is indexed with no location: it cannot be
//! selected, measured, drawn, and an area export silently never contains it.
//! These tests pin the behaviour that fixes that, and that a MultiTrack's legs
//! stay separate instead of being joined by phantom segments.

use geopoint_core::ingest::ingest;
use geopoint_core::kmz::ArchiveLimits;
use geopoint_core::search::{select_circle, Circle};
use geopoint_core::store::{MapGeometry, Store};

const KML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2" xmlns:gx="http://www.google.com/kml/ext/2.2">
  <Document>
    <Placemark id="track"><name>Morning ride</name>
      <gx:Track>
        <when>2024-01-01T09:00:00Z</when><gx:coord>-1.5000 53.4000 90</gx:coord>
        <when>2024-01-01T09:05:00Z</when><gx:coord>-1.4900 53.4000 92</gx:coord>
        <when>2024-01-01T09:10:00Z</when><gx:coord>-1.4800 53.4000 94</gx:coord>
      </gx:Track>
    </Placemark>
    <Placemark id="multi"><name>Two legs</name>
      <gx:MultiTrack>
        <gx:Track>
          <gx:coord>0.0000 0.0000 0</gx:coord><gx:coord>0.0010 0.0000 0</gx:coord>
        </gx:Track>
        <gx:Track>
          <gx:coord>1.0000 1.0000 0</gx:coord><gx:coord>1.0010 1.0000 0</gx:coord>
        </gx:Track>
      </gx:MultiTrack>
    </Placemark>
    <Placemark id="car"><name>Car park</name><Point><coordinates>-1.5001,53.4100,0</coordinates></Point></Placemark>
  </Document>
</kml>
"#;

fn setup() -> (Store, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source.kml");
    std::fs::write(&path, KML).unwrap();
    let mut store = Store::open(&dir.path().join("lib.db")).unwrap();
    ingest(
        &path,
        &mut store,
        &dir.path().join("scratch"),
        "tracks",
        &ArchiveLimits::default(),
    )
    .unwrap();
    (store, dir)
}

fn id_of(store: &Store, name: &str) -> i64 {
    store
        .features_all(1, 100)
        .unwrap()
        .into_iter()
        .find(|f| f.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no feature named {name}"))
        .id
}

#[test]
fn a_track_is_indexed_with_a_location_and_a_length() {
    let (store, _dir) = setup();
    let id = id_of(&store, "Morning ride");
    let row = store
        .features_all(1, 100)
        .unwrap()
        .into_iter()
        .find(|f| f.id == id)
        .unwrap();
    assert!(
        row.bbox.is_some(),
        "a track placemark must have a bounding box or it can never be selected"
    );
    assert_eq!(row.geom_type.as_deref(), Some("gx:Track"));

    let totals = store.totals_for(&[id]).unwrap();
    // 0.02 degrees of longitude at 53.4 N is about 1.33 km.
    assert!(
        (1_250.0..1_400.0).contains(&totals.length_m),
        "track length {} m is not the length of its path",
        totals.length_m
    );
    assert_eq!(totals.lines, 1);
    assert_eq!(totals.polygons, 0);
}

#[test]
fn a_track_is_selected_when_the_area_crosses_between_its_points() {
    let (store, _dir) = setup();
    let track = id_of(&store, "Morning ride");
    // 50 m around the middle of the line: no track vertex is that close, so
    // only the segment-through-area test can select it.
    let ids = select_circle(
        &store,
        1,
        &Circle {
            lon: -1.4950,
            lat: 53.4000,
            radius_m: 50.0,
        },
        1000,
    )
    .unwrap();
    assert!(
        ids.contains(&track),
        "track missed by a crossing area: {ids:?}"
    );
    assert!(!ids.contains(&id_of(&store, "Car park")));
}

#[test]
fn a_track_outside_the_area_is_not_selected() {
    let (store, _dir) = setup();
    let ids = select_circle(
        &store,
        1,
        &Circle {
            lon: -1.4500,
            lat: 53.4000,
            radius_m: 100.0,
        },
        1000,
    )
    .unwrap();
    assert!(!ids.contains(&id_of(&store, "Morning ride")));
}

#[test]
fn a_track_is_drawn_as_a_line() {
    let (store, _dir) = setup();
    let shapes = store
        .map_shapes(1, (-1.51, 53.39, -1.47, 53.41), 100, 500)
        .unwrap();
    let shape = shapes
        .shapes
        .iter()
        .find(|s| s.name.as_deref() == Some("Morning ride"))
        .expect("track missing from the map");
    let line = shape
        .parts
        .iter()
        .find_map(|p| match p {
            MapGeometry::Line(points) => Some(points),
            _ => None,
        })
        .expect("track should be a line, not a point or a polygon");
    assert_eq!(line.len(), 3, "every track position should be drawn");
}

#[test]
fn a_multitrack_keeps_its_legs_apart() {
    let (store, _dir) = setup();
    let id = id_of(&store, "Two legs");
    let totals = store.totals_for(&[id]).unwrap();
    // Two 111 m legs. Fusing them into one path would add a ~157 km bridge
    // between (0,0) and (1,1).
    assert!(
        (200.0..250.0).contains(&totals.length_m),
        "legs were fused: {} m",
        totals.length_m
    );
}

#[test]
fn track_markup_is_kept_verbatim_for_export() {
    let (store, _dir) = setup();
    let raw = store
        .feature_raw_xml(id_of(&store, "Morning ride"))
        .unwrap()
        .unwrap();
    assert!(raw.contains("<gx:Track>"), "track element lost: {raw}");
    assert!(
        raw.contains("<gx:coord>-1.5000 53.4000 90</gx:coord>"),
        "track coordinates rewritten: {raw}"
    );
}
