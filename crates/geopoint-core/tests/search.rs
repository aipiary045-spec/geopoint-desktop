//! Area selection must be exact, not a bounding-box approximation.

use geopoint_core::ingest::ingest;
use geopoint_core::kmz::ArchiveLimits;
use geopoint_core::search::{select_circle, select_polygon, Circle, Point};
use geopoint_core::store::Store;

const KML: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
  <Document>
    <Placemark id="in"><name>P in</name><Point><coordinates>0,0,0</coordinates></Point></Placemark>
    <Placemark id="out"><name>P out</name><Point><coordinates>5,5,0</coordinates></Point></Placemark>
    <Placemark id="line"><name>Crossing line</name>
      <LineString><coordinates>-0.05,0,0 0.05,0,0</coordinates></LineString></Placemark>
    <Placemark id="ring"><name>Ring with hole</name>
      <Polygon>
        <outerBoundaryIs><LinearRing><coordinates>
          -0.02,-0.02,0 0.02,-0.02,0 0.02,0.02,0 -0.02,0.02,0 -0.02,-0.02,0
        </coordinates></LinearRing></outerBoundaryIs>
        <innerBoundaryIs><LinearRing><coordinates>
          -0.005,-0.005,0 0.005,-0.005,0 0.005,0.005,0 -0.005,0.005,0 -0.005,-0.005,0
        </coordinates></LinearRing></innerBoundaryIs>
      </Polygon></Placemark>
    <Placemark id="hole"><name>P in hole</name><Point><coordinates>0,0.001,0</coordinates></Point></Placemark>
    <Placemark id="corner"><name>Bbox only</name>
      <Polygon>
        <outerBoundaryIs><LinearRing><coordinates>
          0.008,0.008,0 0.02,0.008,0 0.02,0.02,0 0.008,0.02,0 0.008,0.008,0
        </coordinates></LinearRing></outerBoundaryIs>
      </Polygon></Placemark>
    <Placemark id="empty"/><Placemark id="far">
      <name>Far away</name><Point><coordinates>0.5,0.5,0</coordinates></Point></Placemark>
  </Document>
</kml>
"##;

fn setup() -> (Store, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source.kml");
    std::fs::write(&path, KML).unwrap();
    let mut store = Store::open(&dir.path().join("lib.db")).unwrap();
    ingest(
        &path,
        &mut store,
        &dir.path().join("scratch"),
        "search",
        &ArchiveLimits::default(),
    )
    .unwrap();
    (store, dir)
}

fn names(store: &Store, ids: &[i64]) -> Vec<String> {
    let mut out: Vec<String> = ids
        .iter()
        .map(|id| {
            store
                .export_features(1, Some(&[*id]))
                .unwrap()
                .first()
                .and_then(|f| f.name.clone())
                .unwrap_or_default()
        })
        .collect();
    out.sort();
    out
}

#[test]
fn circle_selection_is_exact() {
    let (store, _dir) = setup();
    let ids = select_circle(
        &store,
        1,
        &Circle {
            lon: 0.0,
            lat: 0.0,
            radius_m: 1000.0,
        },
        1000,
    )
    .unwrap();
    let got = names(&store, &ids);
    // "P in hole" is inside the circle; the hole belongs to the ring's own
    // area, not to the search region.
    assert_eq!(
        got,
        vec!["Crossing line", "P in", "P in hole", "Ring with hole"]
    );
    assert!(
        !got.iter().any(|n| n == "Bbox only"),
        "bbox prefilter leaked"
    );
    assert!(!got.iter().any(|n| n == "Far away"));
}

#[test]
fn crossing_line_with_endpoints_outside_is_selected() {
    let (store, _dir) = setup();
    let ids = select_circle(
        &store,
        1,
        &Circle {
            lon: 0.04,
            lat: 0.0,
            radius_m: 800.0,
        },
        1000,
    )
    .unwrap();
    let got = names(&store, &ids);
    assert!(got.contains(&"Crossing line".to_string()), "{got:?}");
    assert!(!got.contains(&"P in".to_string()), "point far from centre");
}

#[test]
fn polygon_selection_includes_partial_overlaps() {
    let (store, _dir) = setup();
    let square = [
        Point {
            lon: -0.01,
            lat: -0.01,
        },
        Point {
            lon: 0.01,
            lat: -0.01,
        },
        Point {
            lon: 0.01,
            lat: 0.01,
        },
        Point {
            lon: -0.01,
            lat: 0.01,
        },
    ];
    let ids = select_polygon(&store, 1, &square, 1000).unwrap();
    let got = names(&store, &ids);
    assert!(got.contains(&"P in".to_string()), "{got:?}");
    assert!(got.contains(&"Crossing line".to_string()), "{got:?}");
    assert!(got.contains(&"Ring with hole".to_string()), "{got:?}");
    assert!(got.contains(&"P in hole".to_string()), "{got:?}");
    assert!(
        got.contains(&"Bbox only".to_string()),
        "partial overlap missed"
    );
    assert!(!got.contains(&"Far away".to_string()));
}

#[test]
fn region_inside_a_polygon_hole_does_not_select_it() {
    let (store, _dir) = setup();
    // 100 m around the origin sits entirely inside the ring's hole, so the
    // ring's area is not touched even though the circle is inside its bbox.
    let ids = select_circle(
        &store,
        1,
        &Circle {
            lon: 0.0,
            lat: 0.0,
            radius_m: 100.0,
        },
        1000,
    )
    .unwrap();
    let got = names(&store, &ids);
    assert!(got.contains(&"P in".to_string()), "{got:?}");
    assert!(got.contains(&"Crossing line".to_string()), "{got:?}");
    assert!(
        !got.contains(&"Ring with hole".to_string()),
        "hole should not count as area: {got:?}"
    );
}

#[test]
fn polygon_fully_inside_an_area_is_selected() {
    let (store, _dir) = setup();
    // Big square enclosing the whole fixture: every real feature is inside it,
    // so this exercises the "region anchor is inside the feature" path too.
    let big = [
        Point {
            lon: -0.01,
            lat: -0.01,
        },
        Point {
            lon: 0.01,
            lat: -0.01,
        },
        Point {
            lon: 0.01,
            lat: 0.01,
        },
    ];
    let ids = select_polygon(&store, 1, &big, 1000).unwrap();
    assert!(names(&store, &ids).contains(&"P in".to_string()));
}

#[test]
fn degenerate_polygon_selects_nothing() {
    let (store, _dir) = setup();
    let two = [Point { lon: 0.0, lat: 0.0 }, Point { lon: 1.0, lat: 1.0 }];
    assert!(select_polygon(&store, 1, &two, 100).unwrap().is_empty());
}

#[test]
fn coordinates_parse_tolerates_altitude_and_noise() {
    let pts = geopoint_core::search::parse_coords(" 1.5,2.5,10\n-3,4 5,6,0 ");
    assert_eq!(pts.len(), 3);
    assert_eq!(pts[0], Point { lon: 1.5, lat: 2.5 });
    assert_eq!(
        pts[1],
        Point {
            lon: -3.0,
            lat: 4.0
        }
    );
}
