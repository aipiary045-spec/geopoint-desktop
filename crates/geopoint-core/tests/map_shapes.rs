//! The map draws shapes, not just centres — bounded and still closed.

use std::io::Write;

use geopoint_core::ingest::ingest;
use geopoint_core::kmz::ArchiveLimits;
use geopoint_core::store::{MapGeometry, Store};

const DENSE: &str = "0,0 1,0 2,0 3,0 4,0 5,0 6,0 7,0 8,0 9,0 10,0 11,0";

fn kml() -> String {
    format!(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2"><Document><name>Shapes</name>
  <Placemark><name>Pin</name><Point><coordinates>0.5,0.5,0</coordinates></Point></Placemark>
  <Placemark><name>Road</name><LineString><coordinates>0,0 1,1 2,0</coordinates></LineString></Placemark>
  <Placemark><name>Field</name><Polygon>
    <outerBoundaryIs><LinearRing><coordinates>0,0 4,0 4,4 0,4 0,0</coordinates></LinearRing></outerBoundaryIs>
    <innerBoundaryIs><LinearRing><coordinates>1,1 2,1 2,2 1,2 1,1</coordinates></LinearRing></innerBoundaryIs>
  </Polygon></Placemark>
  <Placemark><name>Dense</name><LineString><coordinates>{DENSE}</coordinates></LineString></Placemark>
</Document></kml>
"##
    )
}

fn setup() -> (tempfile::TempDir, Store, i64) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shapes.kmz");
    let mut zw = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    zw.start_file("doc.kml", zip::write::SimpleFileOptions::default())
        .unwrap();
    zw.write_all(kml().as_bytes()).unwrap();
    zw.finish().unwrap();
    let mut store = Store::open(&dir.path().join("lib.db")).unwrap();
    let report = ingest(
        &path,
        &mut store,
        &dir.path().join("scratch"),
        "shapes",
        &ArchiveLimits::default(),
    )
    .unwrap();
    (dir, store, report.dataset_id)
}

fn shape<'a>(
    shapes: &'a [geopoint_core::store::MapShape],
    name: &str,
) -> &'a geopoint_core::store::MapShape {
    shapes
        .iter()
        .find(|s| s.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no shape named {name}: {shapes:?}"))
}

#[test]
fn each_kind_of_geometry_arrives_with_its_own_shape() {
    let (_dir, store, dataset) = setup();
    let shapes = store
        .map_shapes(dataset, (-1.0, -1.0, 13.0, 13.0), 100, 100)
        .unwrap()
        .shapes;
    assert_eq!(shapes.len(), 4);

    assert_eq!(
        shape(&shapes, "Pin").parts,
        vec![MapGeometry::Point(0.5, 0.5)]
    );
    assert_eq!(
        shape(&shapes, "Road").parts,
        vec![MapGeometry::Line(vec![(0.0, 0.0), (1.0, 1.0), (2.0, 0.0)])]
    );

    match &shape(&shapes, "Field").parts[0] {
        MapGeometry::Polygon(rings) => {
            assert_eq!(rings.len(), 2, "outer ring plus one hole");
            assert_eq!(rings[0].first(), rings[0].last());
            assert_eq!(rings[1].first(), rings[1].last());
        }
        other => panic!("expected a polygon, got {other:?}"),
    }
}

#[test]
fn long_paths_are_strided_but_keep_their_end() {
    let (_dir, store, dataset) = setup();
    let shapes = store
        .map_shapes(dataset, (-1.0, -1.0, 13.0, 13.0), 100, 4)
        .unwrap()
        .shapes;
    match &shape(&shapes, "Dense").parts[0] {
        MapGeometry::Line(points) => {
            assert!(points.len() <= 5, "{} points, cap was 4", points.len());
            assert_eq!(points.last(), Some(&(11.0, 0.0)), "end must survive");
        }
        other => panic!("expected a line, got {other:?}"),
    }
}

#[test]
fn a_cap_reports_how_many_features_it_left_out() {
    let (_dir, store, dataset) = setup();
    let full = store
        .map_shapes(dataset, (-1.0, -1.0, 13.0, 13.0), 100, 100)
        .unwrap();
    assert_eq!(full.matched, 4);
    assert!(!full.truncated(), "nothing was left out");

    let capped = store
        .map_shapes(dataset, (-1.0, -1.0, 13.0, 13.0), 2, 100)
        .unwrap();
    assert_eq!(capped.matched, 4, "the count ignores the cap");
    assert_eq!(capped.shapes.len(), 2);
    assert!(capped.truncated());
}

#[test]
fn the_viewport_and_the_feature_cap_still_apply() {
    let (_dir, store, dataset) = setup();
    // The viewport prefilters by bounding box, deliberately: a road or a field
    // whose bbox meets the screen must be drawn even if its line is elsewhere.
    let shapes = store
        .map_shapes(dataset, (0.4, 0.4, 0.6, 0.6), 100, 100)
        .unwrap()
        .shapes;
    let names: Vec<_> = shapes.iter().filter_map(|s| s.name.as_deref()).collect();
    assert!(names.contains(&"Pin"));
    assert_eq!(shapes.len(), 3, "{names:?}");
    assert!(
        !names.contains(&"Dense"),
        "the dense line is wholly south of the viewport"
    );

    let capped = store
        .map_shapes(dataset, (-1.0, -1.0, 13.0, 13.0), 2, 100)
        .unwrap()
        .shapes;
    assert_eq!(capped.len(), 2);
}
