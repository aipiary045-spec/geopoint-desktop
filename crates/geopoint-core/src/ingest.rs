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
}

#[derive(Debug, Default)]
pub struct IngestReport {
    pub dataset_id: DatasetId,
    pub features: usize,
    pub folders: usize,
    pub styles: usize,
    pub kml_bytes: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Kml,
    Document,
    Folder,
    Placemark,
    Other,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Pending {
    Name,
    Description,
    Address,
    StyleUrl,
    Coordinates,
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
            "value" => Pending::Value,
            "SimpleData" => Pending::SimpleData,
            "when" => Pending::When,
            "begin" => Pending::Begin,
            "end" => Pending::End,
            _ => return None,
        })
    }
}

/// An open `<Folder>`, with the row already inserted so children can point at
/// it before its own metadata has been read.
struct FolderFrame {
    row_id: i64,
    name: String,
    description: String,
    /// Raw markup of every non-container child (name, description, Region,
    /// visibility, ...), in document order.
    meta: Vec<String>,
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
    coords: Vec<(String, String)>,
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
            coords: Vec::new(),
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

fn path_of(frames: &[FolderFrame], own: Option<&str>) -> Vec<String> {
    let mut v: Vec<String> = frames
        .iter()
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
    let kml_path = extract_kml(source, scratch, limits)?;
    let file = File::open(&kml_path)?;
    let len = file.metadata()?.len();
    // Safety: read-only mapping, validated as UTF-8 immediately below before
    // any slice of it is used.
    let mmap = unsafe { Mmap::map(&file)? };
    let text = std::str::from_utf8(&mmap).map_err(|_| IngestError::NotUtf8)?;

    store.begin_bulk()?;
    match ingest_text(text, store, name) {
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

fn ingest_text(text: &str, store: &mut Store, name: &str) -> Result<IngestReport, IngestError> {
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
    let mut folders: Vec<FolderFrame> = Vec::new();
    let mut cap: Option<Capture> = None;
    let mut pending: Option<(Pending, usize)> = None;
    let mut pending_attr: Option<String> = None;
    let mut data_key: Option<String> = None;
    let mut ring_role = String::from("path");
    let mut buf_text = String::new();
    let mut style_open: Option<(String, String, usize)> = None;
    let mut styles: Vec<(String, String, String)> = Vec::new();
    let mut namespaces: Vec<(String, String)> = Vec::new();
    let mut buf = Vec::new();

    loop {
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

                let kind = match local.as_str() {
                    "kml" => Kind::Kml,
                    "Document" => Kind::Document,
                    "Folder" => Kind::Folder,
                    "Placemark" => Kind::Placemark,
                    _ => Kind::Other,
                };

                if kind == Kind::Folder {
                    let parent = folders.last().map(|f| f.row_id);
                    let row_id =
                        store.insert_folder(dataset_id, parent, "", "", None, Some(raw_start))?;
                    folders.push(FolderFrame {
                        row_id,
                        name: String::new(),
                        description: String::new(),
                        meta: Vec::new(),
                    });
                    report.folders += 1;
                }

                if kind == Kind::Placemark {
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
                        )
                    {
                        c.geom = Some((qname.clone(), local.clone()));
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
            }
            Ok(Event::Empty(_)) => {}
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
                let parent = stack.last().copied();

                if let Some((p, depth)) = pending {
                    if depth == stack.len() + 1 {
                        pending = None;
                        flush(
                            p,
                            buf_text.trim().to_string(),
                            parent,
                            &mut folders,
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

                // Folder-level metadata (name, description, Region, ...) is
                // kept verbatim for the export to re-emit. Containers are
                // excluded: their contents are stored, not their wrapper.
                if parent == Some(Kind::Folder)
                    && !matches!(
                        closed_kind,
                        Some(Kind::Placemark) | Some(Kind::Folder) | Some(Kind::Document)
                    )
                {
                    if let Some(frame) = folders.last_mut() {
                        frame.meta.push(text[open_at..after].to_string());
                    }
                }

                if closed_local == "Placemark" {
                    if let Some(c) = cap.take() {
                        let path = path_of(&folders, None);
                        let feature = finalise(c, path);
                        let raw = &text[feature.node..after];
                        let folder_id = folders.last().map(|f| f.row_id);
                        store.insert_feature_row(dataset_id, folder_id, &feature, raw)?;
                        report.features += 1;
                    }
                }

                if closed_local == "Folder" {
                    if let Some(frame) = folders.pop() {
                        let path = path_of(&folders, Some(&frame.name)).join(" / ");
                        store.update_folder_meta(
                            frame.row_id,
                            &frame.name,
                            &frame.description,
                            &path,
                            &frame.meta.join(""),
                        )?;
                    }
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
    report.styles = styles.len();
    Ok(report)
}

fn flush(
    p: Pending,
    value: String,
    parent: Option<Kind>,
    folders: &mut [FolderFrame],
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
            Some(Kind::Placemark) => {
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
            Some(Kind::Placemark) => {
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

fn finalise(c: Capture, folder_path: Vec<String>) -> Feature {
    let geom_local = c.geom.as_ref().map(|(_, l)| l.as_str());
    let coords_text = match geom_local {
        Some("Point") | Some("LineString") | Some("LinearRing") => {
            c.coords.first().map(|(_, t)| t.clone())
        }
        _ => None,
    };
    let rings: Vec<String> = c
        .coords
        .iter()
        .filter(|(role, _)| role != "path")
        .map(|(_, t)| t.clone())
        .collect();
    let all: Vec<String> = c.coords.iter().map(|(_, t)| t.clone()).collect();
    let bbox = bounds_of(&all);

    Feature {
        node: c.start,
        id: c.id,
        name: c.name,
        description: c.description,
        address: c.address,
        style_url: c.style_url,
        geom_type: c.geom.map(|(q, _)| q),
        coords_text,
        rings,
        attributes: c.attrs,
        schema_url: c.schema_url,
        folder_path,
        time_begin: c.time_begin,
        time_end: c.time_end,
        bbox,
    }
}

/// Decompress the KML document into `scratch`, enforcing the size ceiling while
/// writing so a lying header cannot bypass it.
fn extract_kml(
    source: &Path,
    scratch: &Path,
    limits: &ArchiveLimits,
) -> Result<PathBuf, IngestError> {
    let mut magic = [0u8; 4];
    let mut probe = File::open(source)?;
    let is_zip = matches!(probe.read_exact(&mut magic), Ok(()) if &magic == b"PK\x03\x04");

    if !is_zip {
        return Ok(source.to_path_buf());
    }

    let mut archive = zip::ZipArchive::new(File::open(source)?)?;
    kmz::check_archive(&mut archive, limits)?;
    let name = kmz::kml_entry_name(source)?;
    let mut entry = archive.by_name(&name)?;

    std::fs::create_dir_all(scratch)?;
    let out = scratch.join("doc.kml");
    let mut writer = File::create(&out)?;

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
    writer.sync_all()?;
    Ok(out)
}
