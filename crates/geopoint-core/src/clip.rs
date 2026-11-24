//! Clip geometry to an area (ADR-021).
//!
//! Clipping is opt-in. The default export keeps whole geometries, because a
//! half-parcel is usually worse than a whole one. When the user asks for it,
//! geometry is cut to the selection region and the result must still be valid
//! KML: a line becomes one or more `LineString`s, a polygon keeps its outline
//! and holes intersected with the region.
//!
//! The region must be **convex**: a circle is polygonised to a 96-gon, which
//! is. A hand-drawn concave polygon is rejected rather than clipped wrongly —
//! an error the user can act on beats silently mangled geometry.

use crate::search::{Circle, Point};

const EPS: f64 = 1e-12;
const CIRCLE_SEGMENTS: usize = 96;

#[derive(Debug, Clone, PartialEq)]
pub struct ClipRegion {
    /// Convex ring, counter-clockwise, not repeated at the end.
    ring: Vec<Point>,
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum ClipError {
    #[error("a clip region needs at least three points")]
    TooFewPoints,
    #[error("the clip region is not convex, so it cannot be clipped against safely")]
    NotConvex,
}

impl ClipRegion {
    /// Polygonise a circle. The ring is an ellipse in degrees whose local
    /// metric is a circle, which is what the radius means to a user.
    pub fn from_circle(circle: &Circle) -> Self {
        let lat = circle.lat.to_radians();
        let kx = 111_320.0 * lat.cos().abs().max(1e-9);
        let dlat = circle.radius_m / 111_320.0;
        let dlon = circle.radius_m / kx;
        let mut ring = Vec::with_capacity(CIRCLE_SEGMENTS);
        for i in 0..CIRCLE_SEGMENTS {
            let a = std::f64::consts::TAU * (i as f64) / (CIRCLE_SEGMENTS as f64);
            ring.push(Point {
                lon: circle.lon + dlon * a.cos(),
                lat: circle.lat + dlat * a.sin(),
            });
        }
        Self { ring }
    }

    /// Build a region from a drawn ring, rejecting non-convex input.
    pub fn from_polygon(points: &[Point]) -> Result<Self, ClipError> {
        let mut ring: Vec<Point> = points.to_vec();
        if ring.len() >= 2 && ring.first() == ring.last() {
            ring.pop();
        }
        if ring.len() < 3 {
            return Err(ClipError::TooFewPoints);
        }
        // Orientation: make it counter-clockwise so "inside" is a positive
        // cross product for every edge.
        if signed_area(&ring) < 0.0 {
            ring.reverse();
        }
        for i in 0..ring.len() {
            let a = ring[i];
            let b = ring[(i + 1) % ring.len()];
            let c = ring[(i + 2) % ring.len()];
            if cross(a, b, c) < -EPS {
                return Err(ClipError::NotConvex);
            }
        }
        Ok(Self { ring })
    }

    pub fn ring(&self) -> &[Point] {
        &self.ring
    }

    /// Containment with a tolerance, for checking written coordinates after
    /// they have been rounded to nine decimals.
    pub fn contains_near(&self, p: Point, tolerance: f64) -> bool {
        self.ring
            .iter()
            .enumerate()
            .all(|(i, a)| cross(*a, self.ring[(i + 1) % self.ring.len()], p) >= -tolerance)
    }

    pub fn contains(&self, p: Point) -> bool {
        self.ring
            .iter()
            .enumerate()
            .all(|(i, a)| cross(*a, self.ring[(i + 1) % self.ring.len()], p) >= -EPS)
    }

    fn edges(&self) -> impl Iterator<Item = (Point, Point)> + '_ {
        let n = self.ring.len();
        (0..n).map(move |i| (self.ring[i], self.ring[(i + 1) % n]))
    }
}

/// Clip a path. Returns the inside runs, each with its boundary intersections
/// included; consecutive runs are merged.
pub fn clip_path(path: &[Point], region: &ClipRegion) -> Vec<Vec<Point>> {
    let mut runs: Vec<Vec<Point>> = Vec::new();
    for pair in path.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let Some((t0, t1)) = segment_interval(a, b, region) else {
            continue;
        };
        let start = lerp(a, b, t0);
        let end = lerp(a, b, t1);
        match runs.last_mut() {
            // Continue the run when this piece starts where the last one ended.
            Some(run) if same_point(*run.last().unwrap(), start) => {
                if !same_point(*run.last().unwrap(), end) {
                    run.push(end);
                }
            }
            _ => {
                if !same_point(start, end) {
                    runs.push(vec![start, end]);
                }
            }
        }
    }
    runs
}

/// Clip a polygon with holes. `None` means nothing of it remains inside.
pub fn clip_polygon(
    outer: &[Point],
    holes: &[Vec<Point>],
    region: &ClipRegion,
) -> Option<(Vec<Point>, Vec<Vec<Point>>)> {
    let clipped = sutherland_hodgman(outer, region);
    if clipped.len() < 3 || signed_area(&clipped).abs() < 1e-16 {
        return None;
    }
    let mut out_holes = Vec::new();
    for hole in holes {
        let h = sutherland_hodgman(hole, region);
        if h.len() >= 3 && signed_area(&h).abs() >= 1e-16 {
            out_holes.push(h);
        }
    }
    Some((clipped, out_holes))
}

/// Sutherland–Hodgman against a convex clip ring.
fn sutherland_hodgman(subject: &[Point], region: &ClipRegion) -> Vec<Point> {
    let mut input: Vec<Point> = subject.to_vec();
    if input.len() >= 2 && input.first() == input.last() {
        input.pop();
    }
    if input.is_empty() {
        return Vec::new();
    }
    for (a, b) in region.edges() {
        if input.is_empty() {
            break;
        }
        let mut output: Vec<Point> = Vec::with_capacity(input.len() + 4);
        for i in 0..input.len() {
            let cur = input[i];
            let prev = input[(i + input.len() - 1) % input.len()];
            let cur_in = cross(a, b, cur) >= -EPS;
            let prev_in = cross(a, b, prev) >= -EPS;
            if cur_in {
                if !prev_in {
                    output.push(line_intersection(prev, cur, a, b));
                }
                output.push(cur);
            } else if prev_in {
                output.push(line_intersection(prev, cur, a, b));
            }
        }
        input = output;
    }
    input
}

/// Parametric range of a segment inside a convex region, via half-planes.
fn segment_interval(a: Point, b: Point, region: &ClipRegion) -> Option<(f64, f64)> {
    let mut t0 = 0.0f64;
    let mut t1 = 1.0f64;
    for (p, q) in region.edges() {
        let f0 = cross(p, q, a);
        let f1 = cross(p, q, b);
        let d = f1 - f0;
        if d.abs() < EPS {
            if f0 < -EPS {
                return None;
            }
            continue;
        }
        let t = -f0 / d;
        if d > 0.0 {
            if t > t0 {
                t0 = t;
            }
        } else if t < t1 {
            t1 = t;
        }
        if t0 > t1 {
            return None;
        }
    }
    Some((t0.max(0.0), t1.min(1.0)))
}

fn line_intersection(a: Point, b: Point, c: Point, d: Point) -> Point {
    let r = (b.lon - a.lon, b.lat - a.lat);
    let s = (d.lon - c.lon, d.lat - c.lat);
    let denom = r.0 * s.1 - r.1 * s.0;
    if denom.abs() < EPS {
        return b;
    }
    let t = ((c.lon - a.lon) * s.1 - (c.lat - a.lat) * s.0) / denom;
    Point {
        lon: a.lon + t * r.0,
        lat: a.lat + t * r.1,
    }
}

fn lerp(a: Point, b: Point, t: f64) -> Point {
    Point {
        lon: a.lon + (b.lon - a.lon) * t,
        lat: a.lat + (b.lat - a.lat) * t,
    }
}

fn same_point(a: Point, b: Point) -> bool {
    (a.lon - b.lon).abs() < 1e-12 && (a.lat - b.lat).abs() < 1e-12
}

fn cross(o: Point, a: Point, b: Point) -> f64 {
    (a.lon - o.lon) * (b.lat - o.lat) - (a.lat - o.lat) * (b.lon - o.lon)
}

/// Shoelace area in square degrees; used for degeneracy checks and tests.
pub fn signed_area(ring: &[Point]) -> f64 {
    let n = ring.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..n {
        let a = ring[i];
        let b = ring[(i + 1) % n];
        sum += a.lon * b.lat - b.lon * a.lat;
    }
    sum / 2.0
}

// ---------------------------------------------------------------------------
// Rewriting a placemark's geometry in place.
// ---------------------------------------------------------------------------

use quick_xml::events::Event;
use quick_xml::name::QName;
use quick_xml::Reader;

/// Result of clipping one placemark's markup.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipOutcome {
    /// `None` means no geometry survived, so the feature is dropped.
    pub xml: Option<String>,
    /// Geometry that was kept whole because it cannot be clipped faithfully
    /// (models, gx tracks).
    pub unclipped: usize,
}

fn is_geometry(name: &str) -> bool {
    matches!(
        name,
        "Point" | "LineString" | "Polygon" | "MultiGeometry" | "Model" | "Track" | "MultiTrack"
    )
}

/// Direct children of the root element, as (start, end, local name).
fn scan_children(xml: &str, base_depth: usize) -> Vec<(usize, usize, String)> {
    let mut reader = Reader::from_str(xml);
    let mut depth = 0usize;
    let mut out = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let local = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                if depth == base_depth && is_geometry(&local) {
                    let tag_end = reader.buffer_position() as usize;
                    let start = xml[..tag_end].rfind('<').unwrap_or(0);
                    let name = e.name().as_ref().to_vec();
                    if reader.read_to_end(QName(&name)).is_ok() {
                        let end = reader.buffer_position() as usize;
                        out.push((start, end, local));
                        continue;
                    }
                    break;
                }
                depth += 1;
            }
            Ok(Event::End(_)) => depth = depth.saturating_sub(1),
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

/// Clip a placemark's markup, leaving names, descriptions, ExtendedData,
/// styles and anything else exactly as they were.
pub fn clip_placemark(raw: &str, region: &ClipRegion) -> ClipOutcome {
    let spans = scan_children(raw, 1);
    if spans.is_empty() {
        return ClipOutcome {
            xml: Some(raw.to_string()),
            unclipped: 0,
        };
    }
    let mut unclipped = 0usize;
    let mut replacements: Vec<(usize, usize, Option<String>)> = Vec::new();
    for (start, end, name) in spans {
        let element = &raw[start..end];
        let (text, extra) = clip_element(&name, element, region);
        unclipped += extra;
        replacements.push((start, end, text));
    }
    if replacements.iter().all(|(_, _, t)| t.is_none()) {
        return ClipOutcome {
            xml: None,
            unclipped,
        };
    }
    let mut out = String::with_capacity(raw.len());
    let mut cursor = 0usize;
    for (start, end, text) in replacements {
        out.push_str(&raw[cursor..start]);
        if let Some(t) = text {
            out.push_str(&t);
        }
        cursor = end;
    }
    out.push_str(&raw[cursor..]);
    ClipOutcome {
        xml: Some(out),
        unclipped,
    }
}

/// Clip one geometry element. Returns the replacement text and how many parts
/// had to be kept whole.
fn clip_element(name: &str, element: &str, region: &ClipRegion) -> (Option<String>, usize) {
    match name {
        "Point" => match coords_in(element).first().copied() {
            Some(p) if !region.contains(p) => (None, 0),
            Some(_) => (Some(element.to_string()), 0),
            // No coordinates to test: leave it alone rather than guess.
            None => (Some(element.to_string()), 0),
        },
        "LineString" => {
            let points = coords_in(element);
            let runs = clip_path(&points, region);
            if runs.is_empty() {
                (None, 0)
            } else if runs.len() == 1 {
                (Some(line_string(&runs[0])), 0)
            } else {
                let parts: String = runs.iter().map(|r| line_string(r)).collect();
                (Some(format!("<MultiGeometry>{parts}</MultiGeometry>")), 0)
            }
        }
        "Polygon" => {
            let (outer, holes) = rings_in(element);
            match clip_polygon(&outer, &holes, region) {
                Some((o, h)) => (Some(polygon(&o, &h)), 0),
                None => (None, 0),
            }
        }
        "MultiGeometry" => {
            let inner = inner_of(element);
            let spans = scan_children(inner, 0);
            let mut kept = String::new();
            let mut unclipped = 0usize;
            for (start, end, child) in spans {
                let (text, extra) = clip_element(&child, &inner[start..end], region);
                unclipped += extra;
                if let Some(t) = text {
                    kept.push_str(&t);
                }
            }
            if kept.is_empty() {
                (None, unclipped)
            } else {
                (
                    Some(format!("<MultiGeometry>{kept}</MultiGeometry>")),
                    unclipped,
                )
            }
        }
        // Models and gx tracks cannot be cut without inventing data.
        _ => (Some(element.to_string()), 1),
    }
}

fn inner_of(element: &str) -> &str {
    let Some(open_end) = element.find('>') else {
        return "";
    };
    let close = element.rfind("</").unwrap_or(element.len());
    if close <= open_end + 1 {
        ""
    } else {
        &element[open_end + 1..close]
    }
}

fn coords_in(element: &str) -> Vec<Point> {
    let Some(start) = element.find("<coordinates") else {
        return Vec::new();
    };
    let Some(gt) = element[start..].find('>') else {
        return Vec::new();
    };
    let text_start = start + gt + 1;
    let text_end = element[text_start..]
        .find("</coordinates>")
        .map(|i| text_start + i)
        .unwrap_or(element.len());
    crate::search::parse_coords(&element[text_start..text_end])
}

fn rings_in(element: &str) -> (Vec<Point>, Vec<Vec<Point>>) {
    let mut outer = Vec::new();
    let mut holes = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel) = element[cursor..].find("<LinearRing") {
        let start = cursor + rel;
        let Some(end_rel) = element[start..].find("</LinearRing>") else {
            break;
        };
        let end = start + end_rel + "</LinearRing>".len();
        let ring = coords_in(&element[start..end]);
        // The first ring in document order is the outer boundary.
        if outer.is_empty() && element[..start].contains("<outerBoundaryIs") {
            outer = ring;
        } else if !ring.is_empty() {
            holes.push(ring);
        }
        cursor = end;
    }
    if outer.is_empty() {
        // Fall back to the first ring if the markup had no explicit outer.
        if !holes.is_empty() {
            outer = holes.remove(0);
        }
    }
    (outer, holes)
}

fn fmt_coords(points: &[Point]) -> String {
    let mut s = String::new();
    for (i, p) in points.iter().enumerate() {
        if i > 0 {
            s.push(' ');
        }
        s.push_str(&format!("{:.9},{:.9}", p.lon, p.lat));
    }
    s
}

fn line_string(points: &[Point]) -> String {
    format!(
        "<LineString><coordinates>{}</coordinates></LineString>",
        fmt_coords(points)
    )
}

fn polygon(outer: &[Point], holes: &[Vec<Point>]) -> String {
    let mut s = String::from("<Polygon><outerBoundaryIs><LinearRing><coordinates>");
    s.push_str(&fmt_coords(outer));
    s.push_str("</coordinates></LinearRing></outerBoundaryIs>");
    for hole in holes {
        s.push_str("<innerBoundaryIs><LinearRing><coordinates>");
        s.push_str(&fmt_coords(hole));
        s.push_str("</coordinates></LinearRing></innerBoundaryIs>");
    }
    s.push_str("</Polygon>");
    s
}
