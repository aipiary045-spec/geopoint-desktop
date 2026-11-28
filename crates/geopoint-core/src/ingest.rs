//! Streaming ingest into SQLite.
//!
//! This path never keeps a node per element: it maps the decoded KML file,
//! walks it once, and writes each placemark (with its original markup) plus
//! the folder skeleton straight into the database. Peak memory is therefore
//! the mapped file plus SQLite's buffers, not a function of element count.
//!
//! Everything export needs is captured here: per-feature markup, folder start
//! tags and folder-level metadata, styles/schemas, and the document's namespace
//! declarations.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use memmap2::Mmap;
use quick_xml::events::Event;
use quick_xml::Reader;

use crate::kmz::{self, ArchiveLimits, KmzError};
use crate::store::{DatasetId, Store, StoreError};
use crate::tree::{bounds_of, Feature};

#[derive(Debug, thiserror::Error)]
pub enum IngestError {
    #[error(transparent)]
    Kmz(#[from] KmzError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("xml error: {0}")]
    Xml(#[from] quick_xml::Error),
    #[error("archive error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("document is not valid UTF-8")]
    NotUtf8,
    #[error("decoded KML exceeded {limit} bytes")]
    KmlTooLarge { limit: u64 },
    #[error("cancelled")]
    Cancelled,
}

/// Progress from the streaming parse, and a way to stop it.
///
/// The parser reports the feature count and byte offset it has reached; a
/// cancelling observer makes it stop and the caller rolls the partial dataset
/// back, so a cancelled import leaves nothing behind.
pub trait IngestObserver {
    fn progress(&mut self, _features: usize, _bytes: u64, _total_bytes: u64) {}
    fn cancelled(&mut self) -> bool {
        false
    }
}

/// An observer that ignores progress and never cancels.
pub struct Silent;
impl IngestObserver for Silent {}

#[derive(Debug, Default)]
pub struct IngestReport {
    pub dataset_id: DatasetId,
    pub features: usize,
    pub folders: usize,
    pub styles: usize,
    pub kml_bytes: u64,
    /// Elements that were preserved verbatim but are not modelled, with counts.
    pub unsupported: Vec<(String, i64)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Kml,
    Document,
    Folder,
    Placemark,
    Overlay,
    Other,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Pending {
    Name,
    Description,
    Address,
    StyleUrl,
    Coordinates,
    Coord,
    Longitude,
    Latitude,
    North,
    South,
    East,
    West,
    Rotation,
    Value,
    SimpleData,
    When,
    Begin,
    End,
}

impl Pending {
    fn from_local(local: &str) -> Option<Self> {
        Some(match local {
            "name" => Pending::Name,
            "description" => Pending::Description,
            "address" => Pending::Address,
            "styleUrl" => Pending::StyleUrl,
            "coordinates" => Pending::Coordinates,
            "coord" => Pending::Coord,
            "longitude" => Pending::Longitude,
            "latitude" => Pending::Latitude,
            "north" => Pending::North,
            "south" => Pending::South,
            "east" => Pending::East,
            "west" => Pending::West,
            "rotation" => Pending::Rotation,
            "value" => Pending::Value,
            "SimpleData" => Pending::SimpleData,
            "when" => Pending::When,
            "begin" => Pending::Begin,
            "end" => Pending::End,
            _ => return None,
        })
    }
}

/// An open container: the `<Document>` or a `<Folder>`.
///
/// The row is inserted as soon as the folder opens, so children can point at
/// it before its own name and metadata have been read. `next_pos` numbers the
/// direct children in document order, which is what lets export put folders,
/// placemarks and metadata back in their original sequence.
struct ContainerFrame {
    folder_row: Option<i64>,
    next_pos: i64,
    name: String,
    description: String,
}

struct Capture {
    start: usize,
    id: Option<String>,
    schema_url: Option<String>,
    name: Option<String>,
    description: Option<String>,
    address: Option<String>,
    style_url: Option<String>,
    geom: Option<(String, String)>,
    /// The depth of the open `MultiGeometry`'s parent, so only its direct
    /// children count as parts and a `<LinearRing>` inside a `<Polygon>` does
    /// not.
    multi_depth: Option<usize>,
    /// The geometry elements directly inside that `MultiGeometry`, which name
    /// the feature.
    parts: Vec<&'static str>,
    coords: Vec<(String, String)>,
    /// Finished locatable paths: one entry per `gx:Track`, plus a single
    /// position for each `Model` location.
    paths: Vec<String>,
    /// Positions of the track currently open, if any.
    track_open: Vec<String>,
    /// True between `<Model>` and `</Model>`, so `<longitude>` inside its
    /// `Location` is not mistaken for a `LookAt`/`Camera` direction.
    model_open: bool,
    model_lon: Option<String>,
    model_lat: Option<String>,
    /// True inside a `<LatLonBox>`, so a `Region`'s `LatLonAltBox` elsewhere in
    /// the placemark cannot be mistaken for an overlay footprint.
    box_open: bool,
    north: Option<f64>,
    south: Option<f64>,
    east: Option<f64>,
    west: Option<f64>,
    rotation: Option<f64>,
    attrs: Vec<(String, String)>,
    time_begin: Option<String>,
    time_end: Option<String>,
}

impl Capture {
    fn new(start: usize, id: Option<String>) -> Self {
        Self {
            start,
            id,
            schema_url: None,
            name: None,
            description: None,
            address: None,
            style_url: None,
            geom: None,
            multi_depth: None,
            parts: Vec::new(),
            coords: Vec::new(),
            paths: Vec::new(),
            track_open: Vec::new(),
            model_open: false,
            model_lon: None,
            model_lat: None,
            box_open: false,
            north: None,
            south: None,
            east: None,
            west: None,
            rotation: None,
            attrs: Vec::new(),
            time_begin: None,
            time_end: None,
        }
    }
}

/// Resolve the five predefined XML entities without touching whitespace.
fn unescape_five(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn decode_entity(raw: &str) -> Option<char> {
    match raw {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        other => other
            .strip_prefix('#')
            .and_then(|n| match n.strip_prefix('x') {
                Some(hex) => u32::from_str_radix(hex, 16).ok(),
                None => n.parse::<u32>().ok(),
            })
            .and_then(char::from_u32),
    }
}

fn split_qname(qname: &str) -> (String, String) {
    match qname.split_once(':') {
        Some((p, l)) => (p.to_string(), l.to_string()),
        None => (String::new(), qname.to_string()),
    }
}

fn path_of(frames: &[ContainerFrame], own: Option<&str>) -> Vec<String> {
    let mut v: Vec<String> = frames
        .iter()
        .filter(|f| f.folder_row.is_some())
        .map(|f| f.name.clone())
        .filter(|n| !n.is_empty())
        .collect();
    if let Some(n) = own {
        if !n.is_empty() {
            v.push(n.to_string());
        }
    }
    v
}

/// Ingest a KMZ or KML file into `store`.
pub fn ingest(
    source: &Path,
    store: &mut Store,
    scratch: &Path,
    name: &str,
    limits: &ArchiveLimits,
) -> Result<IngestReport, IngestError> {
    ingest_with(source, store, scratch, name, limits, &mut Silent)
}

/// Ingest while reporting progress and honouring cancellation.
pub fn ingest_with<O: IngestObserver>(
    source: &Path,
    store: &mut Store,
    scratch: &Path,
    name: &str,
    limits: &ArchiveLimits,
    observer: &mut O,
) -> Result<IngestReport, IngestError> {
    if observer.cancelled() {
        return Err(IngestError::Cancelled);
    }
    let extracted = extract_kml(source, scratch, limits)?;
    let file = File::open(&extracted.path)?;
    let len = file.metadata()?.len();
    // Safety: read-only mapping, validated as UTF-8 immediately below before
    // any slice of it is used.
    let mmap = unsafe { Mmap::map(&file)? };
    let text = std::str::from_utf8(&mmap).map_err(|_| IngestError::NotUtf8)?;

    store.begin_bulk()?;
    match ingest_text(text, store, name, observer) {
        Ok(mut report) => {
            store.commit_bulk()?;
            report.kml_bytes = len;
            Ok(report)
        }
        Err(e) => {
            let _ = store.rollback_bulk();
            Err(e)
        }
    }
}

fn ingest_text<O: IngestObserver>(
    text: &str,
    store: &mut Store,
    name: &str,
    observer: &mut O,
) -> Result<IngestReport, IngestError> {
    let total_bytes = text.len() as u64;
    let mut events: u64 = 0;
    let dataset_id = store.create_dataset(name, None)?;
    let mut report = IngestReport {
        dataset_id,
        ..Default::default()
    };

    let mut reader = Reader::from_str(text);
    let mut stack: Vec<Kind> = Vec::new();
    // Start offset of each open element, so an End event can recover the whole
    // element span (buffer_position at End points at the closing tag).
    let mut elem_starts: Vec<usize> = Vec::new();
    let mut containers: Vec<ContainerFrame> = Vec::new();
    let mut elem_pos: Vec<Option<i64>> = Vec::new();
    let mut cap: Option<Capture> = None;
    let mut pending: Option<(Pending, usize)> = None;
    let mut pending_attr: Option<String> = None;
    let mut data_key: Option<String> = None;
    let mut ring_role = String::from("path");
    let mut buf_text = String::new();
    let mut style_open: Option<(String, String, usize)> = None;
    let mut styles: Vec<(String, String, String)> = Vec::new();
    let mut namespaces: Vec<(String, String)> = Vec::new();
    let mut unsupported: HashMap<String, i64> = HashMap::new();
    // Depth at which an unmodelled element opened; its descendants are part of
    // that element, not separate findings.
    let mut unsupported_depth: Option<usize> = None;
    let mut buf = Vec::new();

    loop {
        events += 1;
        // Checking an atomic every event would be wasteful on a 500 MB file;
        // this is still responsive enough to feel immediate.
        if events.is_multiple_of(1024) && observer.cancelled() {
            return Err(IngestError::Cancelled);
        }
        let before = reader.buffer_position() as usize;
        let event = reader.read_event_into(&mut buf);
        let after = reader.buffer_position() as usize;

        match event {
            Ok(Event::Start(e)) => {
                let qname = String::from_utf8_lossy(e.name().as_ref()).to_string();
                let (_, local) = split_qname(&qname);
                let raw_start = &text[before..after];

                // Collect namespace declarations wherever they appear, so the
                // export can re-declare anything its slices rely on.
                if raw_start.contains("xmlns") {
                    for a in e.attributes().flatten() {
                        let key = String::from_utf8_lossy(a.key.as_ref()).to_string();
                        if let Some(p) = key.strip_prefix("xmlns:") {
                            let uri = a
                                .unescape_value()
                                .map(|v| v.into_owned())
                                .unwrap_or_default();
                            if !namespaces.iter().any(|(existing, _)| existing == p) {
                                namespaces.push((p.to_string(), uri));
                            }
                        }
                    }
                }

                // Number direct children of a container so sibling order
                // survives into the index.
                let child_pos = next_child_pos(&stack, &mut containers);

                if unsupported_depth.is_none() && !is_modelled(&qname) {
                    *unsupported.entry(qname.clone()).or_insert(0) += 1;
                    unsupported_depth = Some(stack.len());
                }

                let kind = match local.as_str() {
                    "kml" => Kind::Kml,
                    "Document" => Kind::Document,
                    "Folder" => Kind::Folder,
                    "Placemark" => Kind::Placemark,
                    "GroundOverlay" => Kind::Overlay,
                    _ => Kind::Other,
                };

                if kind == Kind::Folder {
                    let parent = containers.last().and_then(|f| f.folder_row);
                    let row_id = store.insert_folder(
                        dataset_id,
                        parent,
                        Some(raw_start),
                        child_pos.unwrap_or(0),
                    )?;
                    containers.push(ContainerFrame {
                        folder_row: Some(row_id),
                        next_pos: 0,
                        name: String::new(),
                        description: String::new(),
                    });
                    report.folders += 1;
                } else if kind == Kind::Document {
                    // Positions for document-level children need an owner too.
                    containers.push(ContainerFrame {
                        folder_row: None,
                        next_pos: 0,
                        name: String::new(),
                        description: String::new(),
                    });
                }

                if matches!(kind, Kind::Placemark | Kind::Overlay) {
                    let id = e
                        .attributes()
                        .flatten()
                        .find(|a| a.key.as_ref() == b"id")
                        .and_then(|a| a.unescape_value().ok())
                        .map(|v| v.into_owned());
                    cap = Some(Capture::new(before, id));
                }

                if cap.is_none()
                    && style_open.is_none()
                    && matches!(local.as_str(), "Style" | "StyleMap" | "Schema")
                {
                    if let Some(id) = e
                        .attributes()
                        .flatten()
                        .find(|a| a.key.as_ref() == b"id")
                        .and_then(|a| a.unescape_value().ok())
                    {
                        style_open = Some((id.into_owned(), local.clone(), before));
                    }
                }

                if let Some(c) = cap.as_mut() {
                    if c.geom.is_none()
                        && matches!(
                            local.as_str(),
                            "Point"
                                | "LineString"
                                | "LinearRing"
                                | "Polygon"
                                | "MultiGeometry"
                                | "Track"
                                | "MultiTrack"
                                | "Model"
                                | "GroundOverlay"
                        )
                    {
                        c.geom = Some((qname.clone(), local.clone()));
                        if local == "MultiGeometry" {
                            // Parts are the geometry elements one level in.
                            c.multi_depth = Some(stack.len());
                        }
                    }
                    if let (Some(depth), Some(part)) = (c.multi_depth, multi_part(&local)) {
                        if stack.len() == depth + 1 {
                            c.parts.push(part);
                        }
                    }
                    if local == "Track" {
                        // A new track starts a new path; MultiTrack must not be
                        // fused into one line with phantom segments.
                        c.track_open.clear();
                    }
                    if local == "Model" {
                        c.model_open = true;
                    }
                    if local == "GroundOverlay" {
                        c.box_open = false;
                        c.north = None;
                        c.south = None;
                        c.east = None;
                        c.west = None;
                        c.rotation = None;
                    }
                    if local == "LatLonBox" {
                        c.box_open = true;
                    }
                    if local == "Data" {
                        data_key = e
                            .attributes()
                            .flatten()
                            .find(|a| a.key.as_ref() == b"name")
                            .and_then(|a| a.unescape_value().ok())
                            .map(|v| v.into_owned());
                    }
                    if local == "SchemaData" {
                        c.schema_url = e
                            .attributes()
                            .flatten()
                            .find(|a| a.key.as_ref() == b"schemaUrl")
                            .and_then(|a| a.unescape_value().ok())
                            .map(|v| v.trim_start_matches('#').to_string());
                    }
                }

                match local.as_str() {
                    "outerBoundaryIs" => ring_role = "outer".to_string(),
                    "innerBoundaryIs" => ring_role = "inner".to_string(),
                    _ => {}
                }

                if let Some(p) = Pending::from_local(&local) {
                    pending = Some((p, stack.len() + 1));
                    pending_attr = e
                        .attributes()
                        .flatten()
                        .find(|a| a.key.as_ref() == b"name")
                        .and_then(|a| a.unescape_value().ok())
                        .map(|v| v.into_owned());
                    buf_text.clear();
                }

                stack.push(kind);
                elem_starts.push(before);
                elem_pos.push(child_pos);
            }
            Ok(Event::Empty(e)) => {
                // Self-closing elements never produce an End event, so they are
                // captured here: otherwise `<Style id="x"/>` or `<Placemark/>`
                // would vanish from the export.
                let qname = String::from_utf8_lossy(e.name().as_ref()).to_string();
                let (_, local) = split_qname(&qname);
                let raw = &text[before..after];

                if let Some((p, depth)) = pending {
                    if depth == stack.len() + 1 {
                        pending = None;
                        flush(
                            p,
                            String::new(),
                            stack.last().copied(),
                            &mut containers,
                            &mut cap,
                            &ring_role,
                            (&data_key, &pending_attr),
                        );
                    }
                }

                if unsupported_depth.is_none() && !is_modelled(&qname) {
                    *unsupported.entry(qname.clone()).or_insert(0) += 1;
                }

                let pos = next_child_pos(&stack, &mut containers);
                match local.as_str() {
                    "Style" | "StyleMap" | "Schema" if cap.is_none() && style_open.is_none() => {
                        if let Some(id) = e
                            .attributes()
                            .flatten()
                            .find(|a| a.key.as_ref() == b"id")
                            .and_then(|a| a.unescape_value().ok())
                        {
                            styles.push((id.into_owned(), local.clone(), raw.to_string()));
                        }
                    }
                    "Placemark" => {
                        let id = e
                            .attributes()
                            .flatten()
                            .find(|a| a.key.as_ref() == b"id")
                            .and_then(|a| a.unescape_value().ok())
                            .map(|v| v.into_owned());
                        let path = path_of(&containers, None);
                        let feature = finalise(Capture::new(before, id), path);
                        let folder_id = containers.last().and_then(|f| f.folder_row);
                        store.insert_feature_row(
                            dataset_id,
                            folder_id,
                            &feature,
                            pos.unwrap_or(0),
                            raw,
                        )?;
                        report.features += 1;
                        if report.features.is_multiple_of(250) {
                            observer.progress(report.features, after as u64, total_bytes);
                        }
                    }
                    "Folder" => {
                        let parent = containers.last().and_then(|f| f.folder_row);
                        let path = path_of(&containers, None).join(" / ");
                        let row_id =
                            store.insert_folder(dataset_id, parent, Some(raw), pos.unwrap_or(0))?;
                        store.update_folder_meta(row_id, "", "", &path)?;
                        report.folders += 1;
                    }
                    "Document" | "kml" => {}
                    _ => {
                        if let (Some(p), Some(frame)) = (pos, containers.last()) {
                            match frame.folder_row {
                                Some(folder_id) => store.insert_folder_item(folder_id, p, raw)?,
                                None => {
                                    let skip = matches!(local.as_str(), "name" | "description");
                                    if !skip {
                                        store.insert_document_item(dataset_id, p, raw)?;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Ok(Event::Text(e)) => {
                if pending.is_some() {
                    // No trimming: quick-xml may split text around entity
                    // references, and trimming each fragment fuses words.
                    buf_text.push_str(&unescape_five(&String::from_utf8_lossy(&e)));
                }
            }
            Ok(Event::CData(e)) => {
                if pending.is_some() {
                    buf_text.push_str(&String::from_utf8_lossy(&e));
                }
            }
            Ok(Event::GeneralRef(r)) => {
                if pending.is_some() {
                    let raw = String::from_utf8_lossy(r.as_ref()).to_string();
                    if let Some(ch) = decode_entity(&raw) {
                        buf_text.push(ch);
                    }
                }
            }
            Ok(Event::End(e)) => {
                let closed_qname = String::from_utf8_lossy(e.name().as_ref()).to_string();
                let (_, closed_local) = split_qname(&closed_qname);
                let closed_kind = stack.pop();
                let open_at = elem_starts.pop().unwrap_or(before);
                let closed_pos = elem_pos.pop().flatten();
                let parent = stack.last().copied();
                let is_container = matches!(
                    closed_kind,
                    Some(Kind::Document)
                        | Some(Kind::Folder)
                        | Some(Kind::Placemark)
                        | Some(Kind::Overlay)
                );
                if unsupported_depth == Some(stack.len()) {
                    unsupported_depth = None;
                }

                if let Some((p, depth)) = pending {
                    if depth == stack.len() + 1 {
                        pending = None;
                        flush(
                            p,
                            buf_text.trim().to_string(),
                            parent,
                            &mut containers,
                            &mut cap,
                            &ring_role,
                            (&data_key, &pending_attr),
                        );
                        buf_text.clear();
                    }
                }

                if let Some((id, kind, start)) = style_open.clone() {
                    if kind == closed_local {
                        style_open = None;
                        styles.push((id, kind, text[start..after].to_string()));
                    }
                }

                if matches!(closed_local.as_str(), "outerBoundaryIs" | "innerBoundaryIs") {
                    ring_role = "path".to_string();
                }
                if closed_local == "Data" {
                    data_key = None;
                }
                if closed_local == "Track" {
                    if let Some(c) = cap.as_mut() {
                        if !c.track_open.is_empty() {
                            c.paths.push(std::mem::take(&mut c.track_open).join(" "));
                        }
                    }
                }
                if closed_local == "LatLonBox" {
                    if let Some(c) = cap.as_mut() {
                        c.box_open = false;
                    }
                }
                if closed_local == "Model" {
                    if let Some(c) = cap.as_mut() {
                        c.model_open = false;
                        if let (Some(lon), Some(lat)) = (c.model_lon.take(), c.model_lat.take()) {
                            if let Some(point) = crate::tree::lon_lat_pair(&lon, &lat) {
                                c.paths.push(point);
                            }
                        }
                    }
                }

                // Non-container children are kept verbatim, at their original
                // offset, so export can interleave them with folders and
                // placemarks. The document's own name, description and styles
                // are emitted separately, so they are not duplicated here.
                if !is_container {
                    if let (Some(pos), Some(frame)) = (closed_pos, containers.last()) {
                        match frame.folder_row {
                            Some(folder_id) => {
                                store.insert_folder_item(folder_id, pos, &text[open_at..after])?;
                            }
                            None => {
                                let skip = matches!(
                                    closed_local.as_str(),
                                    "name" | "description" | "Style" | "StyleMap" | "Schema"
                                );
                                if !skip {
                                    store.insert_document_item(
                                        dataset_id,
                                        pos,
                                        &text[open_at..after],
                                    )?;
                                }
                            }
                        }
                    }
                }

                if matches!(closed_local.as_str(), "Placemark" | "GroundOverlay") {
                    if let Some(c) = cap.take() {
                        let path = path_of(&containers, None);
                        let feature = finalise(c, path);
                        let raw = &text[feature.node..after];
                        let folder_id = containers.last().and_then(|f| f.folder_row);
                        store.insert_feature_row(
                            dataset_id,
                            folder_id,
                            &feature,
                            closed_pos.unwrap_or(0),
                            raw,
                        )?;
                        report.features += 1;
                        if report.features.is_multiple_of(250) {
                            observer.progress(report.features, after as u64, total_bytes);
                        }
                    }
                }

                if closed_local == "Folder" {
                    if let Some(frame) = containers.pop() {
                        if let Some(row_id) = frame.folder_row {
                            let path = path_of(&containers, Some(&frame.name)).join(" / ");
                            store.update_folder_meta(
                                row_id,
                                &frame.name,
                                &frame.description,
                                &path,
                            )?;
                        }
                    }
                }
                if closed_kind == Some(Kind::Document) {
                    containers.pop();
                }
            }
            Ok(Event::DocType(_)) => return Err(KmzError::DoctypeRejected.into()),
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => return Err(KmzError::Xml(e).into()),
        }
        buf.clear();
    }

    for (id, kind, raw) in &styles {
        store.insert_style(dataset_id, id, kind, raw)?;
    }
    let ns: Vec<String> = namespaces.iter().map(|(p, u)| format!("{p}={u}")).collect();
    store.set_namespaces(dataset_id, &ns.join("\n"))?;
    store.set_feature_count(dataset_id, report.features as i64)?;
    // Names become searchable once the dataset is complete, in one pass.
    store.index_dataset_text(dataset_id)?;
    let mut unsupported: Vec<(String, i64)> = unsupported.into_iter().collect();
    unsupported.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    if !unsupported.is_empty() {
        store.record_unsupported(dataset_id, &unsupported)?;
    }
    report.unsupported = unsupported;
    report.styles = styles.len();
    observer.progress(report.features, total_bytes, total_bytes);
    Ok(report)
}

/// `GroundOverlay` footprint: a `LatLonQuad` if present, otherwise its box.
fn overlay_rings(c: &Capture) -> Vec<String> {
    if let (Some(north), Some(south), Some(east), Some(west)) = (c.north, c.south, c.east, c.west) {
        let rings =
            crate::tree::lat_lon_box_rings(north, south, east, west, c.rotation.unwrap_or(0.0));
        if !rings.is_empty() {
            return rings;
        }
    }
    c.coords
        .iter()
        .find_map(|(_, text)| crate::tree::lat_lon_quad_ring(text))
        .into_iter()
        .collect()
}

/// Take the next sibling position from the enclosing container, if the element
/// being opened is a direct child of one.
/// Elements GeoPoint models, or deliberately carries as part of a model it
/// understands (style internals, geometry hints). Anything else is preserved
/// but reported as unsupported, so the user is never left guessing.
fn is_modelled(qname: &str) -> bool {
    const KNOWN: &[&str] = &[
        "kml",
        "Document",
        "Folder",
        "Placemark",
        "name",
        "description",
        "address",
        "Snippet",
        "visibility",
        "open",
        "styleUrl",
        "ExtendedData",
        "Data",
        "value",
        "SchemaData",
        "SimpleData",
        "Schema",
        "SimpleField",
        "DisplayName",
        "Style",
        "StyleMap",
        "Pair",
        "key",
        "IconStyle",
        "LineStyle",
        "PolyStyle",
        "LabelStyle",
        "BalloonStyle",
        "ListStyle",
        "Icon",
        "href",
        "color",
        "colorMode",
        "width",
        "scale",
        "heading",
        "hotSpot",
        "x",
        "y",
        "units",
        "Point",
        "LineString",
        "LinearRing",
        "Polygon",
        "MultiGeometry",
        "outerBoundaryIs",
        "innerBoundaryIs",
        "coordinates",
        "altitudeMode",
        "extrude",
        "tessellate",
        "TimeStamp",
        "TimeSpan",
        "when",
        "begin",
        "end",
        "gx:Track",
        "gx:MultiTrack",
        "gx:coord",
        "gx:angles",
        "GroundOverlay",
        "LatLonBox",
        "LatLonQuad",
        "north",
        "south",
        "east",
        "west",
        "rotation",
        "drawOrder",
        "altitude",
    ];
    KNOWN.contains(&qname)
}

fn next_child_pos(stack: &[Kind], containers: &mut [ContainerFrame]) -> Option<i64> {
    match stack.last() {
        Some(Kind::Document) | Some(Kind::Folder) => {
            let frame = containers.last_mut()?;
            let p = frame.next_pos;
            frame.next_pos += 1;
            Some(p)
        }
        _ => None,
    }
}

fn flush(
    p: Pending,
    value: String,
    parent: Option<Kind>,
    folders: &mut [ContainerFrame],
    cap: &mut Option<Capture>,
    ring_role: &str,
    keys: (&Option<String>, &Option<String>),
) {
    match p {
        Pending::Name => match parent {
            Some(Kind::Folder) => {
                if let Some(f) = folders.last_mut() {
                    f.name = value;
                }
            }
            Some(Kind::Placemark) | Some(Kind::Overlay) => {
                if let Some(c) = cap.as_mut() {
                    if c.name.is_none() {
                        c.name = Some(value);
                    }
                }
            }
            _ => {}
        },
        Pending::Description => match parent {
            Some(Kind::Folder) => {
                if let Some(f) = folders.last_mut() {
                    f.description = value;
                }
            }
            Some(Kind::Placemark) | Some(Kind::Overlay) => {
                if let Some(c) = cap.as_mut() {
                    if c.description.is_none() {
                        c.description = Some(value);
                    }
                }
            }
            _ => {}
        },
        Pending::Address => {
            if let Some(c) = cap.as_mut() {
                c.address = Some(value);
            }
        }
        Pending::StyleUrl => {
            if let Some(c) = cap.as_mut() {
                c.style_url = Some(value);
            }
        }
        Pending::Coordinates => {
            if let Some(c) = cap.as_mut() {
                c.coords.push((ring_role.to_string(), value));
            }
        }
        Pending::Coord => {
            if let Some(c) = cap.as_mut() {
                if let Some(point) = crate::tree::track_coord(&value) {
                    c.track_open.push(point);
                }
            }
        }
        Pending::Longitude => {
            if let Some(c) = cap.as_mut() {
                if c.model_open {
                    c.model_lon = Some(value);
                }
            }
        }
        Pending::Latitude => {
            if let Some(c) = cap.as_mut() {
                if c.model_open {
                    c.model_lat = Some(value);
                }
            }
        }
        Pending::North => {
            if let Some(c) = cap.as_mut() {
                if c.box_open {
                    c.north = value.trim().parse().ok();
                }
            }
        }
        Pending::South => {
            if let Some(c) = cap.as_mut() {
                if c.box_open {
                    c.south = value.trim().parse().ok();
                }
            }
        }
        Pending::East => {
            if let Some(c) = cap.as_mut() {
                if c.box_open {
                    c.east = value.trim().parse().ok();
                }
            }
        }
        Pending::West => {
            if let Some(c) = cap.as_mut() {
                if c.box_open {
                    c.west = value.trim().parse().ok();
                }
            }
        }
        Pending::Rotation => {
            if let Some(c) = cap.as_mut() {
                if c.box_open {
                    c.rotation = value.trim().parse().ok();
                }
            }
        }
        Pending::Value => {
            if let (Some(c), Some(key)) = (cap.as_mut(), keys.0) {
                c.attrs.push((key.clone(), value));
            }
        }
        Pending::SimpleData => {
            if let (Some(c), Some(key)) = (cap.as_mut(), keys.1) {
                c.attrs.push((key.clone(), value));
            }
        }
        Pending::When => {
            if let Some(c) = cap.as_mut() {
                c.time_begin = Some(value.clone());
                c.time_end = Some(value);
            }
        }
        Pending::Begin => {
            if let Some(c) = cap.as_mut() {
                c.time_begin = Some(value);
            }
        }
        Pending::End => {
            if let Some(c) = cap.as_mut() {
                c.time_end = Some(value);
            }
        }
    }
}

/// The shape behind a `MultiGeometry` part, or `None` for a part that is not a
/// shape: a track or a model is read from its own coordinates and does not name
/// the set.
fn multi_part(local: &str) -> Option<&'static str> {
    match local {
        "Polygon" => Some("Polygon"),
        "LineString" | "LinearRing" => Some("LineString"),
        "Point" => Some("Point"),
        _ => None,
    }
}

fn finalise(c: Capture, folder_path: Vec<String>) -> Feature {
    let geom_local = c.geom.as_ref().map(|(_, l)| l.as_str());
    let overlay = geom_local == Some("GroundOverlay");
    let coords_text = if overlay {
        None
    } else {
        match geom_local {
            Some("Point") | Some("LineString") | Some("LinearRing") => {
                c.coords.first().map(|(_, t)| t.clone())
            }
            _ => None,
        }
    };
    // Each ring keeps the role it had in the source, so two polygons in one
    // `MultiGeometry` stay two outlines instead of the second outline becoming
    // a hole in the first.
    let rings: Vec<(String, String)> = if overlay {
        overlay_rings(&c)
            .into_iter()
            .map(|text| ("outer".to_string(), text))
            .collect()
    } else {
        c.coords
            .iter()
            .filter(|(role, _)| role != "path")
            .map(|(role, text)| (role.clone(), text.clone()))
            .collect()
    };
    let mut paths = c.paths;
    if !c.track_open.is_empty() {
        paths.push(c.track_open.join(" "));
    }
    // A `MultiGeometry` keeps its line parts in `<coordinates>` under the
    // default "path" role. Only its polygon rings belong in `rings`, so without
    // this the feature would keep a bounding box but no geometry at all: it
    // would never be selected by an area, drawn, measured or exported.
    if geom_local == Some("MultiGeometry") {
        paths.extend(
            c.coords
                .iter()
                .filter(|(role, _)| role == "path")
                .map(|(_, text)| text.clone()),
        );
    }
    let mut all: Vec<String> = c.coords.iter().map(|(_, t)| t.clone()).collect();
    all.extend(paths.iter().cloned());
    // An overlay's box footprint is not written in `<coordinates>`; a quad's is.
    all.extend(rings.iter().map(|(_, text)| text.clone()));
    let bbox = bounds_of(&all);

    Feature {
        node: c.start,
        id: c.id,
        name: c.name,
        description: c.description,
        address: c.address,
        style_url: c.style_url,
        geom_type: match c.geom.as_ref() {
            Some((qname, local)) if local == "MultiGeometry" => {
                crate::tree::multi_geometry_name(&c.parts)
                    .map(str::to_string)
                    .unwrap_or_else(|| qname.clone())
            }
            Some((qname, _)) => Some(qname.clone()),
            None => None,
        },
        coords_text,
        rings,
        paths,
        attributes: c.attrs,
        schema_url: c.schema_url,
        folder_path,
        time_begin: c.time_begin,
        time_end: c.time_end,
        bbox,
    }
}

/// A decoded KML on disk.
///
/// A temporary copy is removed when this is dropped, after the reader has
/// released it (important on Windows, where an open file cannot be deleted).
/// A bare `.kml` source is the user's own file and is never temporary.
struct ExtractedKml {
    path: PathBuf,
    temporary: bool,
}

impl Drop for ExtractedKml {
    fn drop(&mut self) {
        if self.temporary {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Decompress the KML document into `scratch`, enforcing the size ceiling while
/// writing so a lying header cannot bypass it.
fn extract_kml(
    source: &Path,
    scratch: &Path,
    limits: &ArchiveLimits,
) -> Result<ExtractedKml, IngestError> {
    let mut magic = [0u8; 4];
    let mut probe = File::open(source)?;
    let is_zip = matches!(probe.read_exact(&mut magic), Ok(()) if &magic == b"PK\x03\x04");

    if !is_zip {
        // A `.kmz` that is not a ZIP is not something we should try to parse as
        // XML: say so instead of surfacing a confusing parse error deeper in.
        let claims_kmz = source
            .extension()
            .map(|e| e.eq_ignore_ascii_case("kmz"))
            .unwrap_or(false);
        if claims_kmz {
            return Err(KmzError::NotArchive.into());
        }
        return Ok(ExtractedKml {
            path: source.to_path_buf(),
            temporary: false,
        });
    }

    let mut archive = zip::ZipArchive::new(File::open(source)?)?;
    kmz::check_archive(&mut archive, limits)?;
    let name = kmz::kml_entry_name(source)?;
    let mut entry = archive.by_name(&name)?;

    std::fs::create_dir_all(scratch)?;
    let out = scratch.join("doc.kml");
    let mut writer = File::create(&out)?;

    if let Err(e) = write_decoded_kml(&mut entry, &mut writer) {
        // A failed decode must not leave a partial document behind.
        let _ = std::fs::remove_file(&out);
        return Err(e);
    }
    writer.sync_all()?;
    Ok(ExtractedKml {
        path: out,
        temporary: true,
    })
}

/// Copy the decoded KML entry to disk, enforcing the size ceiling while
/// writing so a lying header cannot bypass it.
fn write_decoded_kml(entry: &mut impl Read, writer: &mut File) -> Result<(), IngestError> {
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = entry.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > kmz::MAX_KML_BYTES {
            return Err(IngestError::KmlTooLarge {
                limit: kmz::MAX_KML_BYTES,
            });
        }
        writer.write_all(&buf[..n])?;
    }
    Ok(())
}
