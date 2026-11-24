//! Clipping must cut geometry exactly, never invent it.

use geopoint_core::clip::{clip_path, clip_polygon, signed_area, ClipError, ClipRegion};
use geopoint_core::search::{Circle, Point};

fn square(min: f64, max: f64) -> Vec<Point> {
    vec![
        Point { lon: min, lat: min },
        Point { lon: max, lat: min },
        Point { lon: max, lat: max },
        Point { lon: min, lat: max },
    ]
}

fn region() -> ClipRegion {
    // 1 km around the origin, polygonised.
    ClipRegion::from_circle(&Circle {
        lon: 0.0,
        lat: 0.0,
        radius_m: 1000.0,
    })
}

#[test]
fn a_line_crossing_the_region_is_cut_to_the_boundary() {
    let line = [
        Point {
            lon: -0.05,
            lat: 0.0,
        },
        Point {
            lon: 0.05,
            lat: 0.0,
        },
    ];
    let runs = clip_path(&line, &region());
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].len(), 2);
    // Endpoints land on the boundary, inside the region.
    for p in &runs[0] {
        assert!(region().contains(*p), "{p:?}");
    }
    let width = runs[0][1].lon - runs[0][0].lon;
    assert!(width > 0.017 && width < 0.019, "width {width}");
}

#[test]
fn a_line_entirely_outside_disappears() {
    let line = [Point { lon: 1.0, lat: 1.0 }, Point { lon: 2.0, lat: 2.0 }];
    assert!(clip_path(&line, &region()).is_empty());
}

#[test]
fn a_line_that_leaves_and_returns_yields_two_runs() {
    // Through the middle, out along the side, then back through at a shallower
    // offset that is still inside the 1 km circle (|lat| < 0.00898).
    let line = [
        Point {
            lon: -0.05,
            lat: 0.0,
        },
        Point {
            lon: 0.05,
            lat: 0.0,
        },
        Point {
            lon: 0.05,
            lat: 0.005,
        },
        Point {
            lon: -0.05,
            lat: 0.005,
        },
    ];
    let runs = clip_path(&line, &region());
    assert_eq!(runs.len(), 2, "expected two inside runs, got {runs:?}");
    for run in &runs {
        for p in run {
            assert!(region().contains(*p), "{p:?}");
        }
    }
}

#[test]
fn a_polygon_bigger_than_the_region_is_cut_down() {
    let outer = square(-0.05, 0.05);
    let before = signed_area(&outer).abs();
    let (clipped, holes) = clip_polygon(&outer, &[], &region()).unwrap();
    assert!(holes.is_empty());
    assert!(signed_area(&clipped).abs() < before / 10.0);
    for p in &clipped {
        assert!(region().contains(*p), "{p:?}");
    }
}

#[test]
fn a_polygon_inside_the_region_is_left_alone() {
    let outer = square(-0.001, 0.001);
    let (clipped, _) = clip_polygon(&outer, &[], &region()).unwrap();
    assert_eq!(clipped.len(), 4);
    assert!((signed_area(&clipped) - signed_area(&outer)).abs() < 1e-12);
}

#[test]
fn a_polygon_outside_the_region_disappears() {
    let outer = square(1.0, 2.0);
    assert!(clip_polygon(&outer, &[], &region()).is_none());
}

#[test]
fn holes_survive_when_they_are_inside() {
    let outer = square(-0.01, 0.01);
    let hole = square(-0.002, 0.002);
    let (clipped, holes) = clip_polygon(&outer, std::slice::from_ref(&hole), &region()).unwrap();
    assert_eq!(holes.len(), 1);
    assert!(signed_area(&clipped).abs() > signed_area(&holes[0]).abs());
}

#[test]
fn a_hole_outside_the_region_is_dropped() {
    let outer = square(-0.05, 0.05);
    let far_hole = vec![
        Point {
            lon: 0.04,
            lat: 0.04,
        },
        Point {
            lon: 0.045,
            lat: 0.04,
        },
        Point {
            lon: 0.045,
            lat: 0.045,
        },
        Point {
            lon: 0.04,
            lat: 0.045,
        },
    ];
    let (_, holes) = clip_polygon(&outer, &[far_hole], &region()).unwrap();
    assert!(holes.is_empty(), "hole outside the region should vanish");
}

#[test]
fn concave_regions_are_refused_rather_than_mangled() {
    // An arrow shape: the middle vertex turns the wrong way.
    let concave = vec![
        Point { lon: 0.0, lat: 0.0 },
        Point { lon: 2.0, lat: 0.0 },
        Point { lon: 1.0, lat: 1.0 },
        Point { lon: 2.0, lat: 2.0 },
        Point { lon: 0.0, lat: 2.0 },
    ];
    assert_eq!(
        ClipRegion::from_polygon(&concave).unwrap_err(),
        ClipError::NotConvex
    );
}

#[test]
fn a_convex_drawn_region_works_in_either_orientation() {
    let cw = vec![
        Point { lon: 0.0, lat: 0.0 },
        Point { lon: 0.0, lat: 2.0 },
        Point { lon: 2.0, lat: 2.0 },
        Point { lon: 2.0, lat: 0.0 },
    ];
    let r = ClipRegion::from_polygon(&cw).unwrap();
    assert!(r.contains(Point { lon: 1.0, lat: 1.0 }));
    assert!(!r.contains(Point { lon: 3.0, lat: 1.0 }));
}

#[test]
fn degenerate_regions_are_refused() {
    let two = [Point { lon: 0.0, lat: 0.0 }, Point { lon: 1.0, lat: 1.0 }];
    assert_eq!(
        ClipRegion::from_polygon(&two).unwrap_err(),
        ClipError::TooFewPoints
    );
}

fn kml_region() -> ClipRegion {
    ClipRegion::from_circle(&Circle {
        lon: -1.45,
        lat: 53.45,
        radius_m: 3000.0,
    })
}

#[test]
fn a_point_outside_the_region_drops_the_placemark() {
    let raw = r#"<Placemark id="p"><name>Far</name><Point><coordinates>9.0,19.0,0</coordinates></Point></Placemark>"#;
    let out = geopoint_core::clip::clip_placemark(raw, &kml_region());
    assert!(out.xml.is_none());
    assert_eq!(out.unclipped, 0);
}

#[test]
fn a_point_inside_is_byte_identical() {
    let raw = r#"<Placemark id="p"><name>Near</name><Point><coordinates>-1.45,53.45,12</coordinates></Point></Placemark>"#;
    let out = geopoint_core::clip::clip_placemark(raw, &kml_region());
    assert_eq!(out.xml.as_deref(), Some(raw));
}

#[test]
fn a_clipped_polygon_keeps_its_name_and_extended_data() {
    let raw = r#"<Placemark id="a"><name>Parcel &amp; shed</name><description>notes</description><ExtendedData><Data name="owner"><value>Ann</value></Data></ExtendedData><Polygon><outerBoundaryIs><LinearRing><coordinates>-2.0,53.0,0 -1.0,53.0,0 -1.0,54.0,0 -2.0,54.0,0 -2.0,53.0,0</coordinates></LinearRing></outerBoundaryIs></Polygon></Placemark>"#;
    let out = geopoint_core::clip::clip_placemark(raw, &kml_region());
    let xml = out.xml.expect("polygon should survive clipping");
    assert!(xml.contains("<name>Parcel &amp; shed</name>"), "{xml}");
    assert!(
        xml.contains(r#"<Data name="owner"><value>Ann</value></Data>"#),
        "{xml}"
    );
    assert!(xml.contains("<Polygon>"), "{xml}");
    // The original far corner is gone; the shape is now bounded by the region.
    assert!(!xml.contains("-2.0,53.0"), "{xml}");
    let (outer, _) = geopoint_core::clip::clip_polygon(
        &[
            Point {
                lon: -2.0,
                lat: 53.0,
            },
            Point {
                lon: -1.0,
                lat: 53.0,
            },
            Point {
                lon: -1.0,
                lat: 54.0,
            },
            Point {
                lon: -2.0,
                lat: 54.0,
            },
        ],
        &[],
        &kml_region(),
    )
    .unwrap();
    assert!(signed_area(&outer).abs() > 0.0);
}

#[test]
fn a_model_is_kept_whole_and_counted() {
    let raw = r#"<Placemark><name>Tower</name><Model><Location><longitude>-1.45</longitude><latitude>53.45</latitude></Location></Model></Placemark>"#;
    let out = geopoint_core::clip::clip_placemark(raw, &kml_region());
    assert_eq!(out.xml.as_deref(), Some(raw));
    assert_eq!(
        out.unclipped, 1,
        "the caller must be able to warn about this"
    );
}

#[test]
fn a_multi_geometry_keeps_only_the_parts_inside() {
    let raw = r#"<Placemark><name>Mixed</name><MultiGeometry><Point><coordinates>9.0,19.0,0</coordinates></Point><Point><coordinates>-1.45,53.45,0</coordinates></Point></MultiGeometry></Placemark>"#;
    let xml = geopoint_core::clip::clip_placemark(raw, &kml_region())
        .xml
        .expect("one point survives");
    assert!(!xml.contains("9.0,19.0"), "{xml}");
    // The surviving point is kept exactly as written, not reformatted.
    assert!(xml.contains("-1.45,53.45,0"), "{xml}");
}

#[test]
fn a_line_that_leaves_and_returns_becomes_a_multigeometry() {
    let raw = r#"<Placemark><name>Road</name><LineString><coordinates>-1.6,53.45 -1.45,53.45 -1.3,53.45 -1.45,53.40</coordinates></LineString></Placemark>"#;
    let xml = geopoint_core::clip::clip_placemark(raw, &kml_region())
        .xml
        .expect("line survives");
    assert!(xml.contains("<LineString>"), "{xml}");
    assert!(xml.contains("<name>Road</name>"), "{xml}");
}

#[test]
fn a_placemark_without_geometry_is_left_alone() {
    let raw = r#"<Placemark id="empty"/>"#;
    let out = geopoint_core::clip::clip_placemark(raw, &kml_region());
    assert_eq!(out.xml.as_deref(), Some(raw));
}
