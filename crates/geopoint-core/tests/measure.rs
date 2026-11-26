//! Area and length totals must be close enough to reality to quote to a user.

use geopoint_core::measure::{measure_feature, path_length, ring_area, Totals};
use geopoint_core::search::Point;

fn square(min_lon: f64, min_lat: f64, size: f64) -> Vec<Point> {
    vec![
        Point {
            lon: min_lon,
            lat: min_lat,
        },
        Point {
            lon: min_lon + size,
            lat: min_lat,
        },
        Point {
            lon: min_lon + size,
            lat: min_lat + size,
        },
        Point {
            lon: min_lon,
            lat: min_lat + size,
        },
    ]
}

fn coords(points: &[Point]) -> String {
    points
        .iter()
        .map(|p| format!("{},{}", p.lon, p.lat))
        .collect::<Vec<_>>()
        .join(" ")
}

fn within(actual: f64, expected: f64, tolerance: f64) {
    let error = (actual - expected).abs() / expected;
    assert!(
        error <= tolerance,
        "expected {expected:.1}, got {actual:.1} ({:.3}% off)",
        error * 100.0
    );
}

#[test]
fn a_one_kilometre_square_at_the_equator_matches_the_geodesic_reference() {
    // Reference: GeographicLib 2.1 (Karney), WGS84 `PolygonArea`, for the ring
    // (0,0) (0.01,0) (0.01,0.01) (0,0.01): 1,230,907.2 m². The old spherical
    // projection gave 1,236,431 m² — 0.45% high — which this test used to accept
    // at a 0.5% tolerance; the exit criterion asks for 0.1%.
    let area = ring_area(&square(0.0, 0.0, 0.01));
    within(area, 1_230_907.2, 0.001);
}

#[test]
fn the_same_square_at_sixty_degrees_matches_the_geodesic_reference() {
    // Reference: GeographicLib 2.1, WGS84 `PolygonArea`, for
    // (0,60) (0.01,60) (0.01,60.01) (0,60.01): 621,587.2 m². The projection is
    // centred on the ring's mean latitude, so this is where a sphere radius
    // and an ellipsoid differ most.
    let area = ring_area(&square(0.0, 60.0, 0.01));
    within(area, 621_587.2, 0.001);
}

#[test]
fn area_shrinks_towards_the_poles_as_longitude_lines_converge() {
    let equator = ring_area(&square(0.0, 0.0, 0.01));
    let lat60 = ring_area(&square(0.0, 60.0, 0.01));
    within(lat60 / equator, 0.5, 0.01);
}

#[test]
fn a_line_of_one_hundredth_of_a_degree_is_about_1_113_metres() {
    let line = [
        Point { lon: 0.0, lat: 0.0 },
        Point {
            lon: 0.01,
            lat: 0.0,
        },
    ];
    within(path_length(&line), 1113.2, 0.005);
}

#[test]
fn a_polygon_with_a_hole_subtracts_the_hole() {
    let outer = square(0.0, 0.0, 0.01);
    let hole = square(0.002, 0.002, 0.002);
    let outer_area = ring_area(&outer);
    let hole_area = ring_area(&hole);

    let totals = measure_feature(&[
        (0, "outer".to_string(), coords(&outer)),
        (1, "inner".to_string(), coords(&hole)),
    ]);
    assert_eq!(totals.polygons, 1);
    within(totals.area_m2, outer_area - hole_area, 0.001);
}

#[test]
fn points_count_but_add_no_length() {
    let totals = measure_feature(&[(0, "path".to_string(), "1.0,2.0,0".to_string())]);
    assert_eq!(totals.points, 1);
    assert_eq!(totals.lines, 0);
    assert_eq!(totals.length_m, 0.0);
    assert_eq!(totals.area_m2, 0.0);
}

#[test]
fn lines_count_their_length() {
    let totals = measure_feature(&[(0, "path".to_string(), "0,0 0.01,0 0.02,0".to_string())]);
    assert_eq!(totals.lines, 1);
    within(totals.length_m, 2.0 * 1113.2, 0.005);
}

#[test]
fn multipart_geometry_sums_its_parts() {
    let a = square(0.0, 0.0, 0.01);
    let b = square(1.0, 0.0, 0.01);
    let totals = measure_feature(&[
        (0, "outer".to_string(), coords(&a)),
        (1, "outer".to_string(), coords(&b)),
    ]);
    assert_eq!(totals.polygons, 1, "one feature, two polygons");
    within(totals.area_m2, 2.0 * 1_230_907.2, 0.001);
}

#[test]
fn totals_add_up_across_features() {
    let mut sum = Totals::default();
    sum.add(measure_feature(&[(
        0,
        "path".to_string(),
        "0,0 0.01,0".to_string(),
    )]));
    sum.add(measure_feature(&[(
        0,
        "outer".to_string(),
        coords(&square(0.0, 0.0, 0.01)),
    )]));
    assert_eq!(sum.lines, 1);
    assert_eq!(sum.polygons, 1);
    assert!(sum.length_m > 1000.0);
    assert!(sum.area_m2 > 1_000_000.0);
}

#[test]
fn a_feature_with_no_geometry_measures_as_empty() {
    let totals = measure_feature(&[]);
    assert!(totals.is_empty());
    assert_eq!(totals, Totals::default());
}

#[test]
fn a_degenerate_ring_has_no_area() {
    let line = [Point { lon: 0.0, lat: 0.0 }, Point { lon: 1.0, lat: 1.0 }];
    assert_eq!(ring_area(&line), 0.0);
}
