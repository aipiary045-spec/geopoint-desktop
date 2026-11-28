//! Lossless KML node tree.
//!
//! Every element in the document becomes a node that remembers its exact byte
//! span in the decoded XML. Export re-emits those spans, so attribute order,
//! namespace prefixes, CDATA, number formatting and unknown vendor elements
//! survive a round trip unchanged.
//!
//! The spike holds the decoded document in memory; the production ingest path
//! keeps the same offsets but streams them from disk.

use std::collections::HashMap;

use quick_xml::events::Event;
use quick_xml::Reader;

use crate::kmz::KmzError;

pub type NodeId = usize;

#[derive(Debug, Clone)]
pub struct Node {
    /// Qualified name exactly as written, e.g. `gx:Track`.
    pub qname: String,
    /// Namespace prefix (`""` for none / default).
    pub prefix: String,
    /// Local name without prefix.
    pub local: String,
    pub attrs: Vec<(String, String)>,
    /// `xmlns` / `xmlns:p` declarations on this element.
    pub ns_decls: Vec<(String, String)>,
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    /// Byte offset of the opening `<`.
    pub start: usize,
    /// Byte offset just past the start tag's `>`.
    pub start_tag_end: usize,
    /// Byte offset of the closing `</` (equals `start_tag_end` when self-closing).
    pub content_end: usize,
    /// Byte offset just past the element's end (or past `/>`).
    pub end: usize,
    pub self_closing: bool,
}

impl Node {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

#[derive(Debug)]
pub struct Document {
    pub xml: String,
    pub nodes: Vec<Node>,
    pub root: NodeId,
}

const CONTAINERS: &[&str] = &[
    "Document",
    "Folder",
    "Placemark",
    "NetworkLink",
    "GroundOverlay",
    "ScreenOverlay",
    "PhotoOverlay",
];

pub fn is_container(local: &str) -> bool {
    CONTAINERS.contains(&local)
}

impl Document {
    pub fn parse(xml: &str) -> Result<Self, KmzError> {
        let mut reader = Reader::from_str(xml);
        let mut nodes: Vec<Node> = Vec::new();
        let mut stack: Vec<NodeId> = Vec::new();
        let mut root: Option<NodeId> = None;
        let mut buf = Vec::new();

        loop {
            let before = reader.buffer_position() as usize;
            let event = reader.read_event_into(&mut buf);
            let after = reader.buffer_position() as usize;

            match event {
                Ok(Event::Start(e)) => {
                    let node = build_node(xml, &e, before, after, after, false);
                    let id = push(&mut nodes, node, stack.last().copied());
                    if root.is_none() {
                        root = Some(id);
                    }
                    stack.push(id);
                }
                Ok(Event::Empty(e)) => {
                    let node = build_node(xml, &e, before, after, after, true);
                    let id = push(&mut nodes, node, stack.last().copied());
                    if root.is_none() {
                        root = Some(id);
                    }
                }
                Ok(Event::End(_)) => {
                    if let Some(id) = stack.pop() {
                        nodes[id].content_end = before;
                        nodes[id].end = after;
                    }
                }
                Ok(Event::DocType(_)) => return Err(KmzError::DoctypeRejected),
                Ok(Event::Eof) => break,
                Ok(_) => {}
                Err(e) => return Err(KmzError::Xml(e)),
            }
            buf.clear();
        }

        let root = root.ok_or(KmzError::NoKmlEntry)?;
        Ok(Document {
            xml: xml.to_string(),
            nodes,
            root,
        })
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id]
    }

    /// Raw bytes of the element's inner content.
    pub fn raw_content(&self, id: NodeId) -> &str {
        let n = &self.nodes[id];
        &self.xml[n.start_tag_end..n.content_end]
    }

    /// Raw bytes of the whole element, exactly as it appeared.
    pub fn raw_slice(&self, id: NodeId) -> &str {
        let n = &self.nodes[id];
        &self.xml[n.start..n.end]
    }

    /// Decoded text of a leaf element (CDATA unwrapped, entities resolved).
    pub fn text(&self, id: NodeId) -> String {
        decode_text(self.raw_content(id))
    }

    pub fn child(&self, id: NodeId, local: &str) -> Option<NodeId> {
        self.nodes[id]
            .children
            .iter()
            .copied()
            .find(|c| self.nodes[*c].local == local)
    }

    pub fn child_text(&self, id: NodeId, local: &str) -> Option<String> {
        self.child(id, local).map(|c| self.text(c))
    }

    /// In-scope namespace bindings for an element, innermost first.
    pub fn in_scope_namespaces(&self, id: NodeId) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut cur = Some(id);
        while let Some(n) = cur {
            for (p, u) in &self.nodes[n].ns_decls {
                if !out.iter().any(|(existing, _)| existing == p) {
                    out.push((p.clone(), u.clone()));
                }
            }
            cur = self.nodes[n].parent;
        }
        out
    }

    /// Every `#id` referenced by `styleUrl` / `schemaUrl` anywhere in a subtree.
    pub fn collect_id_refs(&self, id: NodeId, out: &mut Vec<String>) {
        let n = &self.nodes[id];
        // `styleUrl` is an element; `schemaUrl` is an attribute on SchemaData.
        if n.local == "styleUrl" {
            let t = self.text(id);
            if let Some(rest) = t.trim().strip_prefix('#') {
                out.push(rest.to_string());
            }
        }
        if let Some(v) = n.attr("schemaUrl") {
            if let Some(rest) = v.trim().strip_prefix('#') {
                out.push(rest.to_string());
            }
        }
        for c in &n.children {
            self.collect_id_refs(*c, out);
        }
    }

    /// All `coordinates` texts in a subtree (used for bounds and counting).
    pub fn collect_coordinate_texts(&self, id: NodeId, out: &mut Vec<String>) {
        let n = &self.nodes[id];
        if n.local == "coordinates" {
            out.push(self.text(id));
        }
        for c in &n.children {
            self.collect_coordinate_texts(*c, out);
        }
    }

    /// Geometry that is not written in `<coordinates>`: `gx:Track` positions
    /// and a `Model`'s `<Location>`. Without these the placemark is indexed
    /// with no location, so no area query can ever select it.
    fn locatable_paths(&self, id: NodeId) -> Vec<String> {
        let mut paths = Vec::new();
        self.collect_locatable_paths(id, &mut paths);
        paths
    }

    fn collect_locatable_paths(&self, id: NodeId, out: &mut Vec<String>) {
        let n = &self.nodes[id];
        match n.local.as_str() {
            "Track" => {
                let mut positions: Vec<String> = Vec::new();
                for c in &n.children {
                    if self.nodes[*c].local == "coord" {
                        if let Some(p) = track_coord(&self.text(*c)) {
                            positions.push(p);
                        }
                    }
                }
                if !positions.is_empty() {
                    out.push(positions.join(" "));
                }
                return;
            }
            "Model" => {
                if let Some(location) = self.child(id, "Location") {
                    let lon = self.child_text(location, "longitude");
                    let lat = self.child_text(location, "latitude");
                    if let (Some(lon), Some(lat)) = (lon, lat) {
                        if let Some(point) = lon_lat_pair(&lon, &lat) {
                            out.push(point);
                        }
                    }
                }
            }
            _ => {}
        }
        for c in &n.children {
            self.collect_locatable_paths(*c, out);
        }
    }

    /// Outline rings of a `Polygon`, each with the role its boundary gives it.
    fn collect_polygon_rings(&self, polygon: NodeId, rings: &mut Vec<(String, String)>) {
        for c in &self.nodes[polygon].children {
            let boundary = &self.nodes[*c];
            let role = match boundary.local.as_str() {
                "outerBoundaryIs" => "outer",
                "innerBoundaryIs" => "inner",
                _ => continue,
            };
            if let Some(ring) = self.child(*c, "LinearRing") {
                if let Some(coords) = self.child_text(ring, "coordinates") {
                    rings.push((role.to_string(), coords));
                }
            }
        }
    }

    /// Everything a `MultiGeometry` holds, in document order: polygon outlines
    /// keep their role, and line or point parts come back as paths. Tracks and
    /// models are left to [`Self::locatable_paths`], which reads their own
    /// coordinate forms. `parts` records what each part was, so the feature can
    /// be named by its contents rather than by the container.
    fn collect_parts(
        &self,
        id: NodeId,
        rings: &mut Vec<(String, String)>,
        paths: &mut Vec<String>,
        parts: &mut Vec<&'static str>,
    ) {
        let n = &self.nodes[id];
        match n.local.as_str() {
            "Polygon" => {
                parts.push("Polygon");
                self.collect_polygon_rings(id, rings);
                return;
            }
            "LineString" | "LinearRing" => {
                parts.push("LineString");
                if let Some(coords) = self.child_text(id, "coordinates") {
                    paths.push(coords);
                }
                return;
            }
            "Point" => {
                parts.push("Point");
                if let Some(coords) = self.child_text(id, "coordinates") {
                    paths.push(coords);
                }
                return;
            }
            "Track" | "MultiTrack" | "Model" => return,
            _ => {}
        }
        for c in &n.children {
            self.collect_parts(*c, rings, paths, parts);
        }
    }

    /// Footprint rings of a `GroundOverlay`, from its `LatLonQuad` or `LatLonBox`.
    fn ground_overlay_rings(&self, id: NodeId) -> Vec<String> {
        if let Some(quad) = self.child(id, "LatLonQuad") {
            if let Some(coords) = self.child_text(quad, "coordinates") {
                if let Some(ring) = lat_lon_quad_ring(&coords) {
                    return vec![ring];
                }
            }
        }
        let Some(b) = self.child(id, "LatLonBox") else {
            return Vec::new();
        };
        let number = |name: &str| {
            self.child_text(b, name)
                .and_then(|v| v.trim().parse::<f64>().ok())
        };
        let (Some(north), Some(south), Some(east), Some(west)) = (
            number("north"),
            number("south"),
            number("east"),
            number("west"),
        ) else {
            return Vec::new();
        };
        lat_lon_box_rings(north, south, east, west, number("rotation").unwrap_or(0.0))
    }

    pub fn index(&self) -> Index {
        let mut idx = Index::default();
        let mut path: Vec<String> = Vec::new();
        for c in &self.nodes[self.root].children {
            self.walk(*c, &mut path, &mut idx);
        }
        idx
    }

    fn walk(&self, id: NodeId, path: &mut Vec<String>, out: &mut Index) {
        let n = &self.nodes[id];
        match n.local.as_str() {
            "Folder" => {
                let name = self.child_text(id, "name").unwrap_or_default();
                path.push(name.clone());
                out.folders.push(Folder {
                    node: id,
                    name: name.trim().to_string(),
                    path: path.clone(),
                });
                for c in &n.children {
                    self.walk(*c, path, out);
                }
                path.pop();
            }
            "Document" => {
                for c in &n.children {
                    self.walk(*c, path, out);
                }
            }
            "Placemark" | "GroundOverlay" => out.features.push(self.feature(id, path)),
            _ => {}
        }
    }

    fn feature(&self, id: NodeId, path: &[String]) -> Feature {
        let n = &self.nodes[id];

        let mut attributes = Vec::new();
        let mut schema_url = None;
        if let Some(ed) = self.child(id, "ExtendedData") {
            for c in &self.nodes[ed].children {
                let cn = &self.nodes[*c];
                match cn.local.as_str() {
                    "Data" => {
                        let key = cn.attr("name").unwrap_or_default().to_string();
                        let value = self
                            .child(*c, "value")
                            .map(|v| self.text(v))
                            .or_else(|| self.child_text(*c, "displayName"))
                            .unwrap_or_default();
                        attributes.push((key, value.trim().to_string()));
                    }
                    "SchemaData" => {
                        if let Some(s) = cn.attr("schemaUrl").and_then(|s| s.strip_prefix('#')) {
                            schema_url = Some(s.to_string());
                        }
                        for sc in &self.nodes[*c].children {
                            if self.nodes[*sc].local == "SimpleData" {
                                let key =
                                    self.nodes[*sc].attr("name").unwrap_or_default().to_string();
                                let value = self.text(*sc).trim().to_string();
                                attributes.push((key, value));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        let geom = n
            .children
            .iter()
            .copied()
            .find(|c| is_geometry(&self.nodes[*c].local));

        // A `GroundOverlay` is not a geometry element: its footprint lives in
        // `LatLonBox`/`LatLonQuad`, but it is still something an area contains.
        let overlay = n.local == "GroundOverlay";
        let mut rings: Vec<(String, String)> = Vec::new();
        let mut multi_paths: Vec<String> = Vec::new();
        // What a `MultiGeometry` holds, in document order, so the feature can be
        // named by its parts instead of by the container.
        let mut parts: Vec<&'static str> = Vec::new();
        if overlay {
            rings = self
                .ground_overlay_rings(id)
                .into_iter()
                .map(|text| ("outer".to_string(), text))
                .collect();
        } else if let Some(g) = geom {
            match self.nodes[g].local.as_str() {
                // A `MultiGeometry` is a container, not a shape: its polygons
                // and lines are the parts, and a direct `Polygon` is only the
                // simplest case of the same walk.
                "MultiGeometry" => {
                    self.collect_parts(g, &mut rings, &mut multi_paths, &mut parts)
                }
                "Polygon" => self.collect_polygon_rings(g, &mut rings),
                _ => {}
            }
        }
        let geom_type = if overlay {
            Some(n.qname.clone())
        } else {
            geom.map(|g| {
                let node = &self.nodes[g];
                if node.local == "MultiGeometry" {
                    multi_geometry_name(&parts)
                        .map(str::to_string)
                        .unwrap_or_else(|| node.qname.clone())
                } else {
                    node.qname.clone()
                }
            })
        };

        let coords_text = geom.and_then(|g| {
            if matches!(
                self.nodes[g].local.as_str(),
                "Point" | "LineString" | "LinearRing"
            ) {
                self.child_text(g, "coordinates")
            } else {
                None
            }
        });

        let mut paths = self.locatable_paths(id);
        paths.extend(multi_paths);

        let mut coord_texts = Vec::new();
        if let Some(g) = geom {
            self.collect_coordinate_texts(g, &mut coord_texts);
        }
        if let Some(c) = &coords_text {
            coord_texts.push(c.clone());
        }
        // An overlay's footprint is not under a geometry child, so it has to
        // join the bounds inputs explicitly.
        coord_texts.extend(rings.iter().map(|(_, text)| text.clone()));
        // A track's positions live in `gx:coord`, not `<coordinates>`, so they
        // have to join the bounds inputs or the placemark has no location.
        coord_texts.extend(paths.iter().cloned());
        let bbox = bounds_of(&coord_texts);

        let time_begin = self
            .child(id, "TimeStamp")
            .and_then(|t| self.child_text(t, "when"))
            .or_else(|| {
                self.child(id, "TimeSpan")
                    .and_then(|t| self.child_text(t, "begin"))
            });
        let time_end = self
            .child(id, "TimeSpan")
            .and_then(|t| self.child_text(t, "end"));

        Feature {
            node: id,
            id: n.attr("id").map(|s| s.to_string()),
            name: self.child_text(id, "name").map(|s| s.trim().to_string()),
            description: self.child_text(id, "description"),
            address: self.child_text(id, "address").map(|s| s.trim().to_string()),
            style_url: self
                .child_text(id, "styleUrl")
                .map(|s| s.trim().to_string()),
            geom_type,
            coords_text,
            rings,
            paths,
            attributes,
            schema_url,
            folder_path: path.to_vec(),
            time_begin,
            time_end,
            bbox,
        }
    }
}

fn push(nodes: &mut Vec<Node>, mut node: Node, parent: Option<NodeId>) -> NodeId {
    let id = nodes.len();
    node.parent = parent;
    nodes.push(node);
    if let Some(p) = parent {
        nodes[p].children.push(id);
    }
    id
}

fn build_node(
    xml: &str,
    e: &quick_xml::events::BytesStart<'_>,
    start: usize,
    start_tag_end: usize,
    content_end: usize,
    self_closing: bool,
) -> Node {
    let qname = String::from_utf8_lossy(e.name().as_ref()).to_string();
    let (prefix, local) = match qname.split_once(':') {
        Some((p, l)) => (p.to_string(), l.to_string()),
        None => (String::new(), qname.clone()),
    };

    let mut attrs = Vec::new();
    let mut ns_decls = Vec::new();
    for a in e.attributes().flatten() {
        let key = String::from_utf8_lossy(a.key.as_ref()).to_string();
        let value = a
            .unescape_value()
            .map(|v| v.into_owned())
            .unwrap_or_else(|_| String::from_utf8_lossy(&a.value).into_owned());
        if key == "xmlns" {
            ns_decls.push((String::new(), value));
        } else if let Some(p) = key.strip_prefix("xmlns:") {
            ns_decls.push((p.to_string(), value));
        } else {
            attrs.push((key, value));
        }
    }

    // `end` is fixed up when the matching End event arrives.
    let end = if self_closing {
        start_tag_end
    } else {
        xml.len()
    };

    Node {
        qname,
        prefix,
        local,
        attrs,
        ns_decls,
        parent: None,
        children: Vec::new(),
        start,
        start_tag_end,
        content_end,
        end,
        self_closing,
    }
}

/// The name a `MultiGeometry` earns from its parts.
///
/// KML has one container name and no name for a set that mixes shapes, so a set
/// of a single kind is named the way the rest of the app names that set —
/// `MultiPolygon`, `MultiLineString`, `MultiPoint` — which the reader's Type
/// column turns into `Area`, `Line` or `Point`. A set of more than one kind
/// keeps the container's own name, because no one word would be true of all of
/// it, and `None` says so.
///
/// Both readers call this, so the tree and the index cannot disagree about what
/// a feature is.
pub fn multi_geometry_name(parts: &[&str]) -> Option<&'static str> {
    let mut polygon = false;
    let mut line = false;
    let mut point = false;
    for part in parts {
        match *part {
            "Polygon" => polygon = true,
            "LineString" | "LinearRing" => line = true,
            "Point" => point = true,
            _ => {}
        }
    }
    match (polygon, line, point) {
        (true, false, false) => Some("MultiPolygon"),
        (false, true, false) => Some("MultiLineString"),
        (false, false, true) => Some("MultiPoint"),
        _ => None,
    }
}

fn is_geometry(local: &str) -> bool {
    matches!(
        local,
        "Point"
            | "LineString"
            | "LinearRing"
            | "Polygon"
            | "MultiGeometry"
            | "Track"
            | "MultiTrack"
            | "Model"
    )
}

/// Unwrap CDATA and resolve the predefined XML entities.
pub fn decode_text(raw: &str) -> String {
    let t = raw.trim();
    let inner = if let Some(stripped) = t.strip_prefix("<![CDATA[") {
        stripped.strip_suffix("]]>").unwrap_or(stripped)
    } else {
        t
    };
    if inner.contains('&') {
        inner
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&")
    } else {
        inner.to_string()
    }
}

pub fn bounds_of(coordinate_texts: &[String]) -> Option<(f64, f64, f64, f64)> {
    let mut b: Option<(f64, f64, f64, f64)> = None;
    for text in coordinate_texts {
        for tuple in text.split_whitespace() {
            let mut parts = tuple.split(',');
            let lon = parts.next().and_then(|v| v.trim().parse::<f64>().ok());
            let lat = parts.next().and_then(|v| v.trim().parse::<f64>().ok());
            if let (Some(lon), Some(lat)) = (lon, lat) {
                b = Some(match b {
                    None => (lon, lat, lon, lat),
                    Some((minx, miny, maxx, maxy)) => {
                        (minx.min(lon), miny.min(lat), maxx.max(lon), maxy.max(lat))
                    }
                });
            }
        }
    }
    b
}

/// A `longitude`/`latitude` pair as KML coordinate text, when both are numbers.
pub(crate) fn lon_lat_pair(lon: &str, lat: &str) -> Option<String> {
    let (lon, lat) = (lon.trim(), lat.trim());
    lon.parse::<f64>().ok()?;
    lat.parse::<f64>().ok()?;
    Some(format!("{lon},{lat}"))
}

/// Footprint rings for a `LatLonBox`, as closed KML coordinate strings.
///
/// The index is planar, so a box that wraps the antimeridian (`east < west`)
/// becomes two rings instead of one that spans the world. `rotation` turns the
/// box clockwise about its centre, which is how it is drawn; it is applied in a
/// local metric frame so the footprint follows the image rather than skewing.
pub(crate) fn lat_lon_box_rings(
    north: f64,
    south: f64,
    east: f64,
    west: f64,
    rotation: f64,
) -> Vec<String> {
    if ![north, south, east, west].iter().all(|v| v.is_finite()) || north <= south || east == west {
        return Vec::new();
    }
    if east < west {
        return [(-180.0, east), (west, 180.0)]
            .into_iter()
            .filter(|(w, e)| e > w)
            .map(|(w, e)| quad_ring(w, south, e, north, 0.0))
            .collect();
    }
    vec![quad_ring(west, south, east, north, rotation)]
}

/// Four corners and back to the first, optionally rotated about the centre.
fn quad_ring(west: f64, south: f64, east: f64, north: f64, rotation: f64) -> String {
    let corners = [
        (west, south),
        (east, south),
        (east, north),
        (west, north),
        (west, south),
    ];
    if !rotation.is_finite() || rotation == 0.0 {
        return corners
            .iter()
            .map(|(lon, lat)| format!("{lon},{lat}"))
            .collect::<Vec<_>>()
            .join(" ");
    }
    let mid_lon = (east + west) / 2.0;
    let mid_lat = (north + south) / 2.0;
    // Longitude degrees shrink with latitude; without this the footprint would
    // drift away from the image it describes.
    let scale = mid_lat.to_radians().cos().abs().max(1e-6);
    let (sin, cos) = rotation.to_radians().sin_cos();
    corners
        .iter()
        .map(|(lon, lat)| {
            let x = (lon - mid_lon) * scale;
            let y = lat - mid_lat;
            let (xr, yr) = (x * cos + y * sin, -x * sin + y * cos);
            format!("{:.9},{:.9}", mid_lon + xr / scale, mid_lat + yr)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `LatLonQuad` coordinates closed into a ring, if they are usable.
pub(crate) fn lat_lon_quad_ring(coords: &str) -> Option<String> {
    let mut points = Vec::new();
    for tuple in coords.split_whitespace() {
        let mut parts = tuple.split(',');
        let lon = parts.next()?.trim().parse::<f64>().ok()?;
        let lat = parts.next()?.trim().parse::<f64>().ok()?;
        if !lon.is_finite() || !lat.is_finite() {
            return None;
        }
        points.push(format!("{lon},{lat}"));
    }
    if points.len() < 4 {
        return None;
    }
    if points.first() != points.last() {
        points.push(points.first()?.clone());
    }
    Some(points.join(" "))
}

/// One `gx:coord` value ("lon lat alt") as a KML coordinate pair.
pub(crate) fn track_coord(text: &str) -> Option<String> {
    let mut parts = text.split_whitespace();
    let lon = parts.next()?;
    let lat = parts.next()?;
    lon.parse::<f64>().ok()?;
    lat.parse::<f64>().ok()?;
    Some(format!("{lon},{lat}"))
}

#[derive(Debug, Clone, Default)]
pub struct Folder {
    pub node: NodeId,
    pub name: String,
    /// Ancestor folder names, outermost first, including this folder.
    pub path: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Feature {
    pub node: NodeId,
    pub id: Option<String>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub address: Option<String>,
    pub style_url: Option<String>,
    pub geom_type: Option<String>,
    pub coords_text: Option<String>,
    /// Polygon rings as `(role, coordinates)`: `outer` starts a polygon,
    /// `inner` is a hole in the polygon before it. Several polygons may follow
    /// one another, so the role must travel with the ring rather than being
    /// derived from its position.
    pub rings: Vec<(String, String)>,
    /// `<gx:Track>` positions, one entry per track, as KML coordinate text.
    pub paths: Vec<String>,
    pub attributes: Vec<(String, String)>,
    pub schema_url: Option<String>,
    pub folder_path: Vec<String>,
    pub time_begin: Option<String>,
    pub time_end: Option<String>,
    pub bbox: Option<(f64, f64, f64, f64)>,
}

#[derive(Debug, Default)]
pub struct Index {
    pub features: Vec<Feature>,
    pub folders: Vec<Folder>,
}

impl Index {
    /// id attribute → node id, for the elements that can be referenced.
    pub fn referenceable(&self, doc: &Document) -> HashMap<String, NodeId> {
        let mut map = HashMap::new();
        for (i, n) in doc.nodes.iter().enumerate() {
            if matches!(n.local.as_str(), "Style" | "StyleMap" | "Schema") {
                if let Some(id) = n.attr("id") {
                    map.entry(id.to_string()).or_insert(i);
                }
            }
        }
        map
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2" xmlns:gx="http://www.google.com/kml/ext/2.2">
  <Document>
    <name>D</name>
    <Folder><name>A</name><Folder><name>B</name>
      <Placemark id="p1"><name>One &amp; only</name>
        <description><![CDATA[<b>bold</b>]]></description>
        <Point><coordinates>-1.5,2.5,0</coordinates></Point>
      </Placemark>
    </Folder></Folder>
    <Placemark id="p2"><name>Two</name><Polygon>
      <outerBoundaryIs><LinearRing><coordinates>0,0 0,1 1,1 0,0</coordinates></LinearRing></outerBoundaryIs>
    </Polygon></Placemark>
  </Document>
</kml>"#;

    #[test]
    fn parses_tree_with_exact_slices() {
        let doc = Document::parse(DOC).unwrap();
        let idx = doc.index();
        assert_eq!(idx.features.len(), 2);
        assert_eq!(idx.folders.len(), 2);

        let p1 = idx
            .features
            .iter()
            .find(|f| f.id.as_deref() == Some("p1"))
            .unwrap();
        assert_eq!(p1.name.as_deref(), Some("One & only"));
        assert_eq!(p1.description.as_deref(), Some("<b>bold</b>"));
        assert_eq!(p1.folder_path, vec!["A".to_string(), "B".to_string()]);
        assert_eq!(p1.geom_type.as_deref(), Some("Point"));
        assert_eq!(p1.coords_text.as_deref(), Some("-1.5,2.5,0"));
        assert_eq!(p1.bbox, Some((-1.5, 2.5, -1.5, 2.5)));
    }

    #[test]
    fn raw_slice_round_trips_the_original_bytes() {
        let doc = Document::parse(DOC).unwrap();
        let idx = doc.index();
        let p1 = idx
            .features
            .iter()
            .find(|f| f.id.as_deref() == Some("p1"))
            .unwrap();
        let slice = doc.raw_slice(p1.node);
        assert!(slice.starts_with(r#"<Placemark id="p1">"#));
        assert!(slice.contains("<![CDATA[<b>bold</b>]]>"));
        assert!(slice.ends_with("</Placemark>"));
    }

    #[test]
    fn polygon_rings_are_captured() {
        let doc = Document::parse(DOC).unwrap();
        let idx = doc.index();
        let p2 = idx
            .features
            .iter()
            .find(|f| f.id.as_deref() == Some("p2"))
            .unwrap();
        assert_eq!(p2.geom_type.as_deref(), Some("Polygon"));
        assert_eq!(p2.rings.len(), 1);
    }
}
