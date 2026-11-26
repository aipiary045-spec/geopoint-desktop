//! Area and length totals for a set of features.
//!
//! These are display figures, not survey figures. Length uses the haversine
//! formula on the WGS84 sphere. Area projects each ring onto a local
//! equirectangular plane centred on its mean latitude, but uses the WGS84
//! meridional and prime-vertical radii of curvature at that latitude rather than
//! one sphere radius: for parcel- and region-sized rings that is within a
//! hundredth of a percent of a geodesic area (checked against GeographicLib in
//! `tests/measure.rs`), and it degrades only for very large or polar rings.
//!
//! Both are documented so nobody mistakes them for a geodetic computation.

use crate::search::{parse_coords, Point};

const EARTH_RADIUS_M: f64 = 6_371_008.8;
/// WGS84 semi-major axis, metres.
const WGS84_A: f64 = 6_378_137.0;
/// WGS84 first eccentricity squared, from f = 1/298.257223563.
const WGS84_E2: f64 = 6.694_379_990_141_316e-3;
const RADIANS_PER_DEGREE: f64 = std::f64::consts::PI / 180.0;

/// Totals over the features an area selects.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Totals {
    /// Polygon area with holes subtracted, in square metres.
    pub area_m2: f64,
    /// Line length in metres. Polygon outlines are **not** added to this.
    pub length_m: f64,
    /// Features containing at least one polygon.
    pub polygons: usize,
    /// Features containing at least one line.
    pub lines: usize,
    /// Features containing at least one point.
    pub points: usize,
}

impl Totals {
    pub fn add(&mut self, other: Totals) {
        self.area_m2 += other.area_m2;
        self.length_m += other.length_m;
        self.polygons += other.polygons;
        self.lines += other.lines;
        self.points += other.points;
    }

    /// True when the selection has no measurable geometry at all.
    pub fn is_empty(&self) -> bool {
        self.polygons == 0 && self.lines == 0 && self.points == 0
    }
}

/// Measure one feature from its stored geometry parts.
///
/// Parts are `(part index, role, coordinates text)` as the index stores them:
/// `outer` and `inner` are polygon rings, anything else is a path — one vertex
/// means a point, more means a line.
pub fn measure_feature(parts: &[(i64, String, String)]) -> Totals {
    let borrowed: Vec<(&str, &str)> = parts
        .iter()
        .map(|(_, role, coords)| (role.as_str(), coords.as_str()))
        .collect();
    measure_roles(&borrowed)
}

/// Same as [`measure_feature`], borrowing the role and coordinates, so the
/// import path can measure without cloning every coordinate string.
pub fn measure_roles(parts: &[(&str, &str)]) -> Totals {
    let mut totals = Totals::default();
    let mut has_polygon = false;
    let mut has_line = false;
    let mut has_point = false;

    for (role, coords) in parts {
        let points = parse_coords(coords);
        match *role {
            "outer" => {
                totals.area_m2 += ring_area(&points);
                has_polygon = true;
            }
            "inner" => {
                totals.area_m2 -= ring_area(&points);
                has_polygon = true;
            }
            _ => match points.len() {
                0 => {}
                1 => has_point = true,
                _ => {
                    totals.length_m += path_length(&points);
                    has_line = true;
                }
            },
        }
    }

    totals.polygons = usize::from(has_polygon);
    totals.lines = usize::from(has_line);
    totals.points = usize::from(has_point);
    totals
}

/// Ring area in square metres, absolute value, holes handled by the caller.
pub fn ring_area(ring: &[Point]) -> f64 {
    if ring.len() < 3 {
        return 0.0;
    }
    let lat0 = ring.iter().map(|p| p.lat).sum::<f64>() / ring.len() as f64;
    let lon0 = ring.iter().map(|p| p.lon).sum::<f64>() / ring.len() as f64;
    // WGS84 radii of curvature at the ring's mean latitude: `meridional` along
    // the meridian, `prime_vertical` across it. A single sphere radius put a
    // one-kilometre parcel 0.45% high; these bring it to within a hundredth of
    // a percent of GeographicLib's geodesic area, for two square roots.
    let phi = lat0.to_radians();
    let sin = phi.sin();
    let w = 1.0 - WGS84_E2 * sin * sin;
    let meridional = WGS84_A * (1.0 - WGS84_E2) / (w * w.sqrt());
    let prime_vertical = WGS84_A / w.sqrt();
    let mx = prime_vertical * phi.cos() * RADIANS_PER_DEGREE;
    let my = meridional * RADIANS_PER_DEGREE;

    let mut sum = 0.0;
    for i in 0..ring.len() {
        let a = ring[i];
        let b = ring[(i + 1) % ring.len()];
        let ax = (a.lon - lon0) * mx;
        let ay = (a.lat - lat0) * my;
        let bx = (b.lon - lon0) * mx;
        let by = (b.lat - lat0) * my;
        sum += ax * by - bx * ay;
    }
    (sum / 2.0).abs()
}

/// Path length in metres.
pub fn path_length(path: &[Point]) -> f64 {
    path.windows(2).map(|w| haversine(w[0], w[1])).sum()
}

fn haversine(a: Point, b: Point) -> f64 {
    let (lat1, lat2) = (a.lat.to_radians(), b.lat.to_radians());
    let dlat = lat2 - lat1;
    let dlon = (b.lon - a.lon).to_radians();
    let h = (dlat / 2.0).sin().powi(2) + lat1.cos() * lat2.cos() * (dlon / 2.0).sin().powi(2);
    2.0 * EARTH_RADIUS_M * h.sqrt().clamp(-1.0, 1.0).asin()
}
