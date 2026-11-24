//! Area selection: which features intersect a radius or a polygon.
//!
//! The R*Tree gives a bounding-box prefilter; everything after that is an exact
//! geometry test, because a bbox hit is not an intersection (a polygon corner
//! can sit in the box and still miss the circle). "Intersects" means any
//! overlap at all: a line crossing the area counts, and so does a polygon whose
//! edge clips it, which matches the default export rule of keeping whole
//! geometries.

use crate::store::{DatasetId, FeatureGeometry, FeatureId, FeatureRow, Store, StoreError};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Circle {
    pub lon: f64,
    pub lat: f64,
    pub radius_m: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub lon: f64,
    pub lat: f64,
}

const EARTH_M_PER_DEG: f64 = 111_320.0;

/// Select feature ids whose geometry intersects the circle.
pub fn select_circle(
    store: &Store,
    dataset_id: DatasetId,
    circle: &Circle,
    limit: usize,
) -> Result<Vec<FeatureId>, StoreError> {
    let (min_lon, min_lat, max_lon, max_lat) = circle_bbox(circle);
    select_with(
        store,
        dataset_id,
        (min_lon, min_lat, max_lon, max_lat),
        limit,
        |f, g| Ok(feature_intersects(f, g, &Region::Circle(*circle))),
    )
}

/// Select feature ids whose geometry intersects the polygon. The ring is
/// treated as closed; the first ring is the outline.
pub fn select_polygon(
    store: &Store,
    dataset_id: DatasetId,
    ring: &[Point],
    limit: usize,
) -> Result<Vec<FeatureId>, StoreError> {
    if ring.len() < 3 {
        return Ok(Vec::new());
    }
    let mut min_lon = f64::INFINITY;
    let mut min_lat = f64::INFINITY;
    let mut max_lon = f64::NEG_INFINITY;
    let mut max_lat = f64::NEG_INFINITY;
    for p in ring {
        min_lon = min_lon.min(p.lon);
        max_lon = max_lon.max(p.lon);
        min_lat = min_lat.min(p.lat);
        max_lat = max_lat.max(p.lat);
    }
    let region = Region::Polygon {
        rings: vec![ring.to_vec()],
    };
    select_with(
        store,
        dataset_id,
        (min_lon, min_lat, max_lon, max_lat),
        limit,
        |f, g| Ok(feature_intersects(f, g, &region)),
    )
}

fn select_with<F>(
    store: &Store,
    dataset_id: DatasetId,
    bbox: (f64, f64, f64, f64),
    limit: usize,
    mut exact: F,
) -> Result<Vec<FeatureId>, StoreError>
where
    F: FnMut(&FeatureRow, &FeatureGeometry) -> Result<bool, StoreError>,
{
    let candidates = store.features_in_bbox(dataset_id, bbox.0, bbox.1, bbox.2, bbox.3, limit)?;
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    // One batched read for all candidates instead of one statement per feature.
    let ids: Vec<FeatureId> = candidates.iter().map(|c| c.id).collect();
    let geometry = store.geometries_for(&ids)?;
    let mut out = Vec::new();
    for candidate in &candidates {
        if exact(candidate, &geometry)? {
            out.push(candidate.id);
        }
    }
    Ok(out)
}

enum Region {
    Circle(Circle),
    Polygon { rings: Vec<Vec<Point>> },
}

fn circle_bbox(c: &Circle) -> (f64, f64, f64, f64) {
    let dlat = c.radius_m / EARTH_M_PER_DEG;
    let cos = c.lat.to_radians().cos().abs().max(1e-6);
    let dlon = c.radius_m / (EARTH_M_PER_DEG * cos);
    (c.lon - dlon, c.lat - dlat, c.lon + dlon, c.lat + dlat)
}

/// A feature with no geometry rows (or one GeoPoint cannot interpret) is not
/// selected: a bbox alone is not evidence that it covers the area.
fn feature_intersects(feature: &FeatureRow, geometry: &FeatureGeometry, region: &Region) -> bool {
    let Some(rows) = geometry.get(&feature.id) else {
        return false;
    };
    if rows.is_empty() {
        return false;
    }
    let is_area = feature.geom_type.as_deref() == Some("Polygon");
    let mut rings: Vec<Vec<Point>> = Vec::new();
    for (_, _role, coords) in rows {
        let path = parse_coords(coords);
        if path.is_empty() {
            continue;
        }
        // A path vertex inside the region is already an intersection.
        if path.iter().any(|p| point_in_region(*p, region)) {
            return true;
        }
        rings.push(path);
    }

    for path in &rings {
        for pair in path.windows(2) {
            if segment_hits_region(pair[0], pair[1], region) {
                return true;
            }
        }
        // Rings are usually closed, but do not rely on it.
        if let (Some(first), Some(last)) = (path.first(), path.last()) {
            if first != last && segment_hits_region(*last, *first, region) {
                return true;
            }
        }
    }

    // The region can also sit entirely inside a polygon: no vertex of either
    // touches the other's boundary.
    if is_area {
        if let Some(anchor) = region_anchor(region) {
            let closed: Vec<Vec<Point>> = rings
                .iter()
                .map(|r| {
                    let mut v = r.clone();
                    if v.first() != v.last() {
                        if let Some(&f) = v.first() {
                            v.push(f);
                        }
                    }
                    v
                })
                .collect();
            if point_in_rings(anchor, &closed) {
                return true;
            }
        }
    }
    false
}

fn region_anchor(region: &Region) -> Option<Point> {
    match region {
        Region::Circle(c) => Some(Point {
            lon: c.lon,
            lat: c.lat,
        }),
        Region::Polygon { rings } => rings.first().and_then(|r| r.first().copied()),
    }
}

fn point_in_region(p: Point, region: &Region) -> bool {
    match region {
        Region::Circle(c) => {
            distance_m(
                p,
                Point {
                    lon: c.lon,
                    lat: c.lat,
                },
            ) <= c.radius_m
        }
        Region::Polygon { rings } => point_in_rings(p, rings),
    }
}

fn segment_hits_region(a: Point, b: Point, region: &Region) -> bool {
    if point_in_region(a, region) || point_in_region(b, region) {
        return true;
    }
    match region {
        Region::Circle(c) => {
            segment_distance_m(
                a,
                b,
                Point {
                    lon: c.lon,
                    lat: c.lat,
                },
            ) <= c.radius_m
        }
        Region::Polygon { rings } => {
            for ring in rings {
                for pair in ring.windows(2) {
                    if segments_intersect(a, b, pair[0], pair[1]) {
                        return true;
                    }
                }
                // The caller passes closed rings; cover the wrap anyway.
                if let (Some(first), Some(last)) = (ring.first(), ring.last()) {
                    if segments_intersect(a, b, *last, *first) {
                        return true;
                    }
                }
            }
            false
        }
    }
}

/// Ray casting over the outline minus its holes.
fn point_in_rings(p: Point, rings: &[Vec<Point>]) -> bool {
    let Some(outer) = rings.first() else {
        return false;
    };
    if !point_in_ring(p, outer) {
        return false;
    }
    !rings[1..].iter().any(|hole| point_in_ring(p, hole))
}

fn point_in_ring(p: Point, ring: &[Point]) -> bool {
    if ring.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = ring.len() - 1;
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[j]);
        let straddles = (a.lat > p.lat) != (b.lat > p.lat);
        if straddles {
            let t = (p.lat - a.lat) / (b.lat - a.lat);
            if p.lon < a.lon + t * (b.lon - a.lon) {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

fn segments_intersect(a: Point, b: Point, c: Point, d: Point) -> bool {
    let d1 = cross(c, d, a);
    let d2 = cross(c, d, b);
    let d3 = cross(a, b, c);
    let d4 = cross(a, b, d);
    if ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0))
        && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
    {
        return true;
    }
    (d1 == 0.0 && on_segment(c, d, a))
        || (d2 == 0.0 && on_segment(c, d, b))
        || (d3 == 0.0 && on_segment(a, b, c))
        || (d4 == 0.0 && on_segment(a, b, d))
}

fn cross(o: Point, a: Point, b: Point) -> f64 {
    (a.lon - o.lon) * (b.lat - o.lat) - (a.lat - o.lat) * (b.lon - o.lon)
}

fn on_segment(a: Point, b: Point, p: Point) -> bool {
    p.lon >= a.lon.min(b.lon)
        && p.lon <= a.lon.max(b.lon)
        && p.lat >= a.lat.min(b.lat)
        && p.lat <= a.lat.max(b.lat)
}

/// Metres between two points, on a sphere.
fn distance_m(a: Point, b: Point) -> f64 {
    let (lat1, lat2) = (a.lat.to_radians(), b.lat.to_radians());
    let dlat = lat2 - lat1;
    let dlon = (b.lon - a.lon).to_radians();
    let h = (dlat / 2.0).sin().powi(2) + lat1.cos() * lat2.cos() * (dlon / 2.0).sin().powi(2);
    2.0 * 6_371_000.0 * h.sqrt().clamp(-1.0, 1.0).asin()
}

/// Distance from a point to a segment in metres, using a local tangent plane
/// centred on the segment's midpoint. Accurate to well under a metre at the
/// scales a user draws a radius at.
fn segment_distance_m(a: Point, b: Point, p: Point) -> f64 {
    let lat0 = ((a.lat + b.lat) / 2.0 + p.lat) / 2.0;
    let kx = EARTH_M_PER_DEG * lat0.to_radians().cos().abs().max(1e-6);
    let ky = EARTH_M_PER_DEG;
    let ax = (a.lon - p.lon) * kx;
    let ay = (a.lat - p.lat) * ky;
    let bx = (b.lon - p.lon) * kx;
    let by = (b.lat - p.lat) * ky;
    let (dx, dy) = (bx - ax, by - ay);
    let len2 = dx * dx + dy * dy;
    if len2 <= f64::EPSILON {
        return (ax * ax + ay * ay).sqrt();
    }
    let t = (-(ax * dx + ay * dy) / len2).clamp(0.0, 1.0);
    let (cx, cy) = (ax + t * dx, ay + t * dy);
    (cx * cx + cy * cy).sqrt()
}

/// Parse KML `lon,lat[,alt]` tuples separated by whitespace.
pub fn parse_coords(text: &str) -> Vec<Point> {
    let mut out = Vec::new();
    for tuple in text.split_whitespace() {
        let mut parts = tuple.split(',');
        let (Some(lon), Some(lat)) = (parts.next(), parts.next()) else {
            continue;
        };
        if let (Ok(lon), Ok(lat)) = (lon.trim().parse::<f64>(), lat.trim().parse::<f64>()) {
            if lon.is_finite() && lat.is_finite() {
                out.push(Point { lon, lat });
            }
        }
    }
    out
}
