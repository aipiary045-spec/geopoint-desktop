//! Subset KMZ export: a pruned projection of the source document.
//!
//! Retained elements are re-emitted from their original byte slices; only the
//! few bytes that must change (relocated resource hrefs) are spliced. Folder
//! ancestors, styles, schemas and resources are closed over so the result is
//! standalone.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use sha2::{Digest, Sha256};

use crate::kmz::{self, KmzError};
use crate::tree::{is_container, Document, NodeId};

#[derive(Debug, Default, Clone)]
pub struct SubsetOptions {
    /// Feature indices to include; `None` means every feature in the dataset.
    pub include_ids: Option<Vec<usize>>,
    /// Document name written into the output `<Document>`.
    pub document_name: Option<String>,
    /// Provenance line; `None` disables it.
    pub provenance: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ResourceEntry {
    pub source_entry: String,
    pub output_entry: String,
    pub bytes: u64,
    pub sha256: String,
    pub rewritten: bool,
}

#[derive(Debug, Default)]
pub struct ExportReport {
    pub features: usize,
    pub folders: usize,
    pub styles: usize,
    pub resources: Vec<ResourceEntry>,
    pub warnings: Vec<String>,
    pub output_bytes: u64,
    /// Features dropped because clipping removed all of their geometry.
    pub clipped_away: usize,
    pub source_sha256: String,
    pub source_unchanged: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    #[error(transparent)]
    Kmz(#[from] KmzError),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("archive error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("no features selected")]
    EmptySelection,
    #[error(
        "clipping removed all selected geometry; the selection may lie outside the clip region"
    )]
    ClipRemovedEverything,
    #[error("the original archive changed during export")]
    SourceModified,
    #[error("cancelled")]
    Cancelled,
    #[error(transparent)]
    Store(#[from] crate::store::StoreError),
    #[error(transparent)]
    Ingest(#[from] crate::ingest::IngestError),
}

const OVERLAYS: &[&str] = &["GroundOverlay", "ScreenOverlay", "PhotoOverlay"];

/// Write a new KMZ containing only the selected features.
pub fn export_subset(
    input: &Path,
    output: &Path,
    opts: &SubsetOptions,
) -> Result<ExportReport, ExportError> {
    let source_hash_before = hash_file(input)?;
    let kml = kmz::read_kml(input)?;
    let doc = Document::parse(&kml)?;
    let index = doc.index();

    let selected: Vec<usize> = match &opts.include_ids {
        Some(ids) => {
            if ids.iter().any(|i| *i >= index.features.len()) {
                return Err(ExportError::EmptySelection);
            }
            ids.clone()
        }
        None => (0..index.features.len()).collect(),
    };
    if selected.is_empty() {
        return Err(ExportError::EmptySelection);
    }

    let mut report = ExportReport::default();

    // ---- retention set -------------------------------------------------
    let mut retained: HashSet<NodeId> = HashSet::new();
    for &fi in &selected {
        let mut cur = Some(index.features[fi].node);
        while let Some(n) = cur {
            retained.insert(n);
            cur = doc.node(n).parent;
        }
    }

    // Metadata children of retained containers are never stripped.
    let containers: Vec<NodeId> = retained
        .iter()
        .copied()
        .filter(|n| matches!(doc.node(*n).local.as_str(), "Document" | "Folder"))
        .collect();
    for c in containers {
        for child in doc.node(c).children.clone() {
            if !is_container(&doc.node(child).local) {
                retained.insert(child);
            }
        }
    }

    // Constructs that cannot be part of a standalone file are reported.
    for (id, node) in doc.nodes.iter().enumerate() {
        if node.local == "NetworkLink" {
            let name = doc.child_text(id, "name").unwrap_or_default();
            let href = doc
                .child(id, "Link")
                .and_then(|l| doc.child_text(l, "href"))
                .unwrap_or_default();
            report.warnings.push(format!(
                "omitted NetworkLink '{}' -> '{}' (it points outside the export)",
                name.trim(),
                href.trim()
            ));
            retained.remove(&id);
        } else if OVERLAYS.contains(&node.local.as_str()) && !retained.contains(&id) {
            report.warnings.push(format!(
                "omitted {} '{}' (it is outside the selected features)",
                node.local,
                node.attr("id").unwrap_or("")
            ));
        }
    }

    // ---- style / schema closure ---------------------------------------
    let refmap = index.referenceable(&doc);
    let mut top_level: HashSet<NodeId> = HashSet::new();
    let mut queue: Vec<NodeId> = retained.iter().copied().collect();
    while let Some(n) = queue.pop() {
        let mut refs = Vec::new();
        doc.collect_id_refs(n, &mut refs);
        for r in refs {
            match refmap.get(&r).copied() {
                Some(target) => {
                    if top_level.insert(target) {
                        queue.push(target);
                    }
                }
                None => report
                    .warnings
                    .push(format!("unresolved reference '#{r}' left unchanged")),
            }
        }
    }
    report.styles = top_level
        .iter()
        .filter(|n| {
            matches!(
                doc.node(**n).local.as_str(),
                "Style" | "StyleMap" | "Schema"
            )
        })
        .count();

    // ---- resources -----------------------------------------------------
    let mut archive = if is_archive(input)? {
        Some(zip::ZipArchive::new(File::open(input)?)?)
    } else {
        None
    };
    let mut rewrites: HashMap<NodeId, String> = HashMap::new();
    let mut resources: Vec<(String, String)> = Vec::new();

    if let Some(archive) = archive.as_mut() {
        let entries: HashSet<String> = archive.file_names().map(|s| s.to_string()).collect();
        let mut href_nodes = Vec::new();
        for &n in retained.iter().chain(top_level.iter()) {
            collect_hrefs(&doc, n, &mut href_nodes);
        }
        href_nodes.sort_unstable();
        href_nodes.dedup();

        for n in href_nodes {
            let value = doc.text(n).trim().to_string();
            if value.is_empty() {
                continue;
            }
            let lower = value.to_ascii_lowercase();
            if lower.starts_with("http://")
                || lower.starts_with("https://")
                || lower.starts_with("data:")
            {
                report.warnings.push(format!(
                    "external reference kept, needs the internet: {value}"
                ));
                continue;
            }
            if lower.starts_with("file:") {
                report.warnings.push(format!(
                    "non-portable local reference left unchanged: {value}"
                ));
                continue;
            }
            let unsafe_path = value.starts_with('/')
                || value.contains("..")
                || value.contains('\\')
                || has_drive_prefix(&value);
            let normalised = normalise_relative(&value);
            if !unsafe_path && entries.contains(&normalised) {
                resources.push((normalised.clone(), normalised));
                continue;
            }
            let base = normalised
                .rsplit('/')
                .next()
                .unwrap_or(&normalised)
                .to_string();
            let found = entries
                .iter()
                .find(|e| e.rsplit('/').next() == Some(base.as_str()))
                .cloned();
            match found {
                Some(src) => {
                    let out_entry = format!(
                        "files/relocated/{}_{}",
                        &hash_bytes(src.as_bytes())[..8],
                        sanitize_file_name(&base)
                    );
                    rewrites.insert(n, out_entry.clone());
                    resources.push((src, out_entry));
                }
                None => report.warnings.push(format!(
                    "resource not found in archive, reference left unchanged: {value}"
                )),
            }
        }
    } else if doc.nodes.iter().any(|n| n.local == "href") {
        report
            .warnings
            .push("input is a bare .kml; referenced resources are not included".to_string());
    }

    // ---- assemble and write -------------------------------------------
    let mut kml_buf: Vec<u8> = Vec::new();
    write_document(&doc, &retained, &top_level, &rewrites, opts, &mut kml_buf)?;

    let tmp = temp_path(output);
    if let Some(parent) = output.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    let written = write_archive(&tmp, &kml_buf, &resources, archive.as_mut());
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }

    let mut resource_entries = Vec::new();
    {
        let mut out_zip = zip::ZipArchive::new(File::open(&tmp)?)?;
        let names: Vec<String> = out_zip.file_names().map(|s| s.to_string()).collect();
        for name in names {
            if name == "doc.kml" {
                continue;
            }
            let mut entry = out_zip.by_name(&name)?;
            let mut data = Vec::new();
            entry.read_to_end(&mut data)?;
            let size = data.len() as u64;
            let hash = hash_bytes(&data);
            let source_entry = resources
                .iter()
                .find(|(_, out)| *out == name)
                .map(|(src, _)| src.clone())
                .unwrap_or_default();
            resource_entries.push(ResourceEntry {
                rewritten: source_entry != name,
                source_entry,
                output_entry: name,
                bytes: size,
                sha256: hash,
            });
        }
    }
    resource_entries.sort_by(|a, b| a.output_entry.cmp(&b.output_entry));
    report.resources = resource_entries;

    report.output_bytes = std::fs::metadata(&tmp)?.len();
    std::fs::rename(&tmp, output)?;

    report.features = selected.len();
    report.folders = retained
        .iter()
        .filter(|n| doc.node(**n).local == "Folder")
        .count();

    let after = hash_file(input)?;
    report.source_unchanged = after == source_hash_before;
    report.source_sha256 = after;
    if !report.source_unchanged {
        return Err(ExportError::SourceModified);
    }

    Ok(report)
}

fn write_archive(
    path: &Path,
    kml: &[u8],
    resources: &[(String, String)],
    archive: Option<&mut zip::ZipArchive<File>>,
) -> Result<(), ExportError> {
    let file = File::create(path)?;
    let mut zw = zip::ZipWriter::new(file);

    // `doc.kml` first: Google Earth uses the first `.kml` entry it finds.
    let doc_opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    zw.start_file("doc.kml", doc_opts)?;
    zw.write_all(kml)?;

    let Some(archive) = archive else {
        zw.finish()?.sync_all()?;
        return Ok(());
    };

    let mut written: HashSet<String> = HashSet::new();
    for (src, out_entry) in resources {
        if !written.insert(out_entry.clone()) {
            continue;
        }
        let mut data = Vec::new();
        archive.by_name(src)?.read_to_end(&mut data)?;
        let method = if is_precompressed(out_entry) {
            zip::CompressionMethod::Stored
        } else {
            zip::CompressionMethod::Deflated
        };
        zw.start_file(
            out_entry.clone(),
            zip::write::SimpleFileOptions::default().compression_method(method),
        )?;
        zw.write_all(&data)?;
    }

    zw.finish()?.sync_all()?;
    Ok(())
}

fn write_document(
    doc: &Document,
    retained: &HashSet<NodeId>,
    top_level: &HashSet<NodeId>,
    rewrites: &HashMap<NodeId, String>,
    opts: &SubsetOptions,
    out: &mut Vec<u8>,
) -> Result<(), ExportError> {
    out.extend_from_slice(b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");

    // Namespace closure: every prefix used by an emitted slice must be bound.
    let mut needed: Vec<(String, String)> = Vec::new();
    for &n in retained.iter().chain(top_level.iter()) {
        for (p, u) in doc.in_scope_namespaces(n) {
            if p.is_empty() {
                continue;
            }
            if !needed.iter().any(|(existing, _)| *existing == p) {
                needed.push((p, u));
            }
        }
    }

    const BUILT_IN: &[(&str, &str)] = &[
        ("gx", "http://www.google.com/kml/ext/2.2"),
        ("atom", "http://www.w3.org/2005/Atom"),
    ];

    out.extend_from_slice(b"<kml xmlns=\"http://www.opengis.net/kml/2.2\"");
    for (p, u) in &needed {
        if BUILT_IN.iter().any(|(bp, _)| bp == p) {
            continue;
        }
        out.extend_from_slice(format!(" xmlns:{p}=\"{}\"", escape_attr(u)).as_bytes());
    }
    for (p, u) in BUILT_IN {
        out.extend_from_slice(format!(" xmlns:{p}=\"{}\"", escape_attr(u)).as_bytes());
    }
    out.extend_from_slice(b">\n");

    let document_node = doc
        .node(doc.root)
        .children
        .iter()
        .copied()
        .find(|c| doc.node(*c).local == "Document");

    let source_name = document_node.and_then(|d| doc.child_text(d, "name"));
    let name = opts
        .document_name
        .clone()
        .or_else(|| source_name.map(|s| s.trim().to_string()))
        .unwrap_or_else(|| "GeoPoint export".to_string());

    match document_node {
        Some(dn) => {
            let n = doc.node(dn);
            out.extend_from_slice(&doc.xml.as_bytes()[n.start..n.start_tag_end]);
            out.push(b'\n');
            out.extend_from_slice(format!("<name>{}</name>\n", escape_text(&name)).as_bytes());
            if let Some(p) = &opts.provenance {
                out.extend_from_slice(
                    format!("<description>{}</description>\n", escape_text(p)).as_bytes(),
                );
            }
            emit_top_level(doc, top_level, retained, rewrites, out)?;
            for c in doc.node(dn).children.clone() {
                let local = doc.node(c).local.clone();
                if matches!(local.as_str(), "name" | "description") {
                    continue; // replaced by our header
                }
                if matches!(local.as_str(), "Style" | "StyleMap" | "Schema") {
                    continue; // emitted at document level
                }
                if !retained.contains(&c) {
                    continue;
                }
                emit_node(doc, c, retained, top_level, rewrites, out)?;
            }
            let n = doc.node(dn);
            out.extend_from_slice(&doc.xml.as_bytes()[n.content_end..n.end]);
        }
        None => {
            out.extend_from_slice(b"<Document>\n");
            out.extend_from_slice(format!("<name>{}</name>\n", escape_text(&name)).as_bytes());
            emit_top_level(doc, top_level, retained, rewrites, out)?;
            for c in doc.node(doc.root).children.clone() {
                if retained.contains(&c) {
                    emit_node(doc, c, retained, top_level, rewrites, out)?;
                }
            }
            out.extend_from_slice(b"</Document>\n");
        }
    }

    out.extend_from_slice(b"</kml>\n");
    Ok(())
}

fn emit_top_level(
    doc: &Document,
    top_level: &HashSet<NodeId>,
    retained: &HashSet<NodeId>,
    rewrites: &HashMap<NodeId, String>,
    out: &mut Vec<u8>,
) -> Result<(), ExportError> {
    let mut top: Vec<NodeId> = top_level.iter().copied().collect();
    top.sort_unstable();
    for n in top {
        // Styles are emitted whole, children included.
        out.extend_from_slice(doc.raw_slice(n).as_bytes());
        out.push(b'\n');
        let _ = (retained, rewrites);
    }
    Ok(())
}

fn emit_node(
    doc: &Document,
    id: NodeId,
    retained: &HashSet<NodeId>,
    top_level: &HashSet<NodeId>,
    rewrites: &HashMap<NodeId, String>,
    out: &mut Vec<u8>,
) -> Result<(), ExportError> {
    let n = doc.node(id);
    if n.self_closing {
        out.extend_from_slice(doc.raw_slice(id).as_bytes());
        return Ok(());
    }

    let has_children = n.children.iter().any(|c| retained.contains(c));

    if !has_children {
        if let Some(new_text) = rewrites.get(&id) {
            out.extend_from_slice(&doc.xml.as_bytes()[n.start..n.start_tag_end]);
            out.extend_from_slice(escape_text(new_text).as_bytes());
            out.extend_from_slice(&doc.xml.as_bytes()[n.content_end..n.end]);
        } else {
            out.extend_from_slice(doc.raw_slice(id).as_bytes());
        }
        return Ok(());
    }

    out.extend_from_slice(&doc.xml.as_bytes()[n.start..n.start_tag_end]);
    for c in &n.children {
        if top_level.contains(c) || !retained.contains(c) {
            continue;
        }
        emit_node(doc, *c, retained, top_level, rewrites, out)?;
    }
    out.extend_from_slice(&doc.xml.as_bytes()[n.content_end..n.end]);
    Ok(())
}

fn collect_hrefs(doc: &Document, id: NodeId, out: &mut Vec<NodeId>) {
    let n = doc.node(id);
    if n.local == "href" {
        out.push(id);
    }
    for c in &n.children {
        collect_hrefs(doc, *c, out);
    }
}

fn normalise_relative(p: &str) -> String {
    headless(p).join("/")
}

/// Resolve an href into archive-entry segments: backslashes become separators,
/// percent escapes are decoded, `.` is dropped and `..` pops a segment. A path
/// that escapes the archive root keeps a leading `..`, which the caller treats
/// as unsafe.
fn headless(path: &str) -> Vec<String> {
    let decoded = percent_decode(&path.replace('\\', "/"));
    let mut parts: Vec<String> = Vec::new();
    for seg in decoded.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return vec!["..".to_string()];
                }
            }
            other => parts.push(other.to_string()),
        }
    }
    parts
}

/// Archive entries are stored as names, not URLs. `%20` in an href means a
/// space in the entry, and looking the href up literally would miss it.
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn has_drive_prefix(p: &str) -> bool {
    let b = p.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

fn sanitize_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "resource".to_string()
    } else {
        cleaned
    }
}

fn is_precompressed(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".jpg", ".jpeg", ".png", ".zip", ".kmz", ".gz"]
        .iter()
        .any(|e| lower.ends_with(e))
}

fn escape_text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn escape_attr(s: &str) -> String {
    escape_text(s).replace('"', "&quot;")
}

fn is_archive(path: &Path) -> Result<bool, ExportError> {
    let mut f = File::open(path)?;
    let mut magic = [0u8; 4];
    Ok(matches!(f.read_exact(&mut magic), Ok(()) if &magic == b"PK\x03\x04"))
}

fn temp_path(output: &Path) -> PathBuf {
    let mut s = output.as_os_str().to_os_string();
    s.push(".part");
    PathBuf::from(s)
}

fn hash_file(path: &Path) -> Result<String, ExportError> {
    let mut f = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(hasher.finalize().as_slice()))
}

fn hash_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex(hasher.finalize().as_slice())
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

mod db_export {
    use super::*;
    use crate::store::{DatasetId, ExportFeature, FeatureId, FolderRow, Store};
    use std::collections::{BTreeMap, HashMap, HashSet};
    use std::fs::File;
    use std::path::Path;

    /// Options for exporting from the SQLite index.
    #[derive(Debug, Clone, Default)]
    pub struct DatasetExportOptions {
        /// Features to include. `None` exports the whole dataset.
        pub feature_ids: Option<Vec<FeatureId>>,
        pub document_name: Option<String>,
        /// Free text placed in `<description>` on the output Document.
        pub provenance: Option<String>,
        /// Cut geometry to this region instead of exporting it whole (ADR-021).
        pub clip: Option<crate::clip::ClipRegion>,
    }

    /// One direct child of a container, in source order.
    enum Slot<'a> {
        Folder(i64),
        Feature(&'a ExportFeature),
        Raw(&'a str),
    }

    /// Write a standalone KMZ from the database, without loading a node tree.
    ///
    /// Each feature is re-emitted from the markup captured at import, so
    /// geometry, names, descriptions, ExtendedData, styles and any element
    /// GeoPoint does not understand all survive. Folders, placemarks and
    /// folder-level metadata are replaced in their original sibling order, and
    /// document-level elements such as overlays and NetworkLinks are carried
    /// across too.
    pub fn export_dataset(
        store: &Store,
        dataset_id: DatasetId,
        archive: &Path,
        output: &Path,
        opts: &DatasetExportOptions,
    ) -> Result<ExportReport, ExportError> {
        let never = AtomicBool::new(false);
        export_dataset_with(
            store,
            dataset_id,
            archive,
            output,
            opts,
            &never,
            &mut |_, _| {},
        )
    }

    /// Write a standalone KMZ, reporting how many features have been loaded and
    /// stopping when `cancel` is set.
    ///
    /// Loading the stored markup is the long stage at 100k features, so it is
    /// done in chunks of 400 with a check between each; the archive write itself
    /// is one pass and is not interrupted. A cancelled export writes nothing.
    pub fn export_dataset_with(
        store: &Store,
        dataset_id: DatasetId,
        archive: &Path,
        output: &Path,
        opts: &DatasetExportOptions,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<ExportReport, ExportError> {
        let source_before = hash_file(archive)?;
        let mut warnings: Vec<String> = Vec::new();

        let wanted: Vec<FeatureId> = match &opts.feature_ids {
            Some(ids) => ids.clone(),
            None => store.feature_ids(dataset_id)?,
        };
        let total = wanted.len();
        let mut features: Vec<ExportFeature> = Vec::with_capacity(total);
        for chunk in wanted.chunks(400) {
            if cancel.load(Ordering::Relaxed) {
                return Err(ExportError::Cancelled);
            }
            features.extend(store.export_features(dataset_id, Some(chunk))?);
            progress(features.len(), total);
        }
        features.sort_by_key(|f| f.id);
        if features.is_empty() {
            return Err(ExportError::EmptySelection);
        }

        // A subset is chosen by geography, so anything without a location
        // cannot be chosen. Say how many were left behind instead of letting
        // the operator believe the chunk holds every placemark in the source.
        if opts.feature_ids.is_some() {
            let unplaced = store.unplaced_feature_count(dataset_id)?;
            if unplaced > 0 {
                warnings.push(format!(
                    "{unplaced} feature(s) have no location (notes, links or unreadable geometry) and cannot be included in an area export; export the whole dataset to keep them"
                ));
            }
        }

        // Clipping rewrites each placemark's geometry in place and drops the
        // features that end up with none, so the output never carries an empty
        // Placemark that Google Earth would show as a phantom entry.
        let mut clipped_away = 0usize;
        let mut kept_whole = 0usize;
        if let Some(region) = &opts.clip {
            let mut kept = Vec::with_capacity(features.len());
            for mut f in features {
                match &f.raw_xml {
                    Some(raw) => {
                        let outcome = crate::clip::clip_placemark(raw, region);
                        if outcome.unclipped > 0 {
                            kept_whole += 1;
                        }
                        match outcome.xml {
                            Some(xml) => {
                                f.raw_xml = Some(xml);
                                kept.push(f);
                            }
                            None => clipped_away += 1,
                        }
                    }
                    None => kept.push(f),
                }
            }
            features = kept;
            if features.is_empty() {
                return Err(ExportError::ClipRemovedEverything);
            }
            if kept_whole > 0 {
                warnings.push(format!(
                    "{kept_whole} feature(s) contain geometry that cannot be clipped (models, overlay footprints or gx tracks) and were kept whole"
                ));
            }
            if clipped_away > 0 {
                warnings.push(format!(
                    "{clipped_away} feature(s) had no geometry left inside the region and were omitted"
                ));
            }
        }
        let folder_rows = store.folder_rows(dataset_id)?;
        let styles = store.style_rows(dataset_id)?;
        let namespaces = store.dataset_namespaces(dataset_id)?;
        let dataset_name = store.dataset_name(dataset_id)?;
        let folder_items = store.folder_items(dataset_id)?;
        let doc_items = store.document_items(dataset_id)?;

        let mut index: HashMap<i64, usize> = HashMap::new();
        for (i, f) in folder_rows.iter().enumerate() {
            index.insert(f.id, i);
        }

        // Keep only folders that are ancestors of a selected feature.
        let mut keep: HashSet<i64> = HashSet::new();
        for f in &features {
            let mut cur = f.folder_id;
            while let Some(id) = cur {
                if !keep.insert(id) {
                    break;
                }
                cur = index.get(&id).and_then(|i| folder_rows[*i].parent_id);
            }
        }

        // Ordered content per container: folders, placemarks and metadata, all
        // keyed by the position they held in the source document.
        let mut buckets: BTreeMap<Option<i64>, Vec<(i64, u8, Slot)>> = BTreeMap::new();
        for row in &folder_rows {
            if !keep.contains(&row.id) {
                continue;
            }
            let parent = row.parent_id.filter(|p| keep.contains(p));
            buckets
                .entry(parent)
                .or_default()
                .push((row.position, 0, Slot::Folder(row.id)));
        }
        for f in &features {
            buckets
                .entry(f.folder_id)
                .or_default()
                .push((f.position, 1, Slot::Feature(f)));
        }
        for (folder_id, position, xml) in &folder_items {
            if keep.contains(folder_id) {
                buckets.entry(Some(*folder_id)).or_default().push((
                    *position,
                    2,
                    Slot::Raw(xml.as_str()),
                ));
            }
        }
        for (position, xml) in &doc_items {
            buckets
                .entry(None)
                .or_default()
                .push((*position, 2, Slot::Raw(xml.as_str())));
        }
        for v in buckets.values_mut() {
            v.sort_by_key(|(pos, order, _)| (*pos, *order));
        }

        let name = opts
            .document_name
            .clone()
            .or_else(|| {
                let n = dataset_name.trim();
                if n.is_empty() {
                    None
                } else {
                    Some(n.to_string())
                }
            })
            .unwrap_or_else(|| "GeoPoint export".to_string());

        let mut out: Vec<u8> = Vec::new();
        out.extend_from_slice(b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        out.extend_from_slice(b"<kml xmlns=\"http://www.opengis.net/kml/2.2\"");
        let mut seen_prefix: HashSet<String> = HashSet::new();
        for (p, u) in &namespaces {
            if p.is_empty() || !seen_prefix.insert(p.clone()) {
                continue;
            }
            out.extend_from_slice(format!(" xmlns:{p}=\"{}\"", escape_attr(u)).as_bytes());
        }
        out.extend_from_slice(b">\n");
        out.extend_from_slice(b"<Document>\n");
        out.extend_from_slice(format!("<name>{}</name>\n", escape_text(&name)).as_bytes());
        if let Some(p) = &opts.provenance {
            out.extend_from_slice(
                format!("<description>{}</description>\n", escape_text(p)).as_bytes(),
            );
        }
        for (_, raw) in &styles {
            out.extend_from_slice(raw.as_bytes());
            out.push(b'\n');
        }
        if let Some(items) = buckets.get(&None) {
            for (_, _, slot) in items {
                match slot {
                    Slot::Folder(id) => {
                        emit_folder(*id, &folder_rows, &index, &buckets, &mut warnings, &mut out)
                    }
                    Slot::Feature(f) => push_raw(f, &mut warnings, &mut out),
                    Slot::Raw(raw) => {
                        out.extend_from_slice(raw.as_bytes());
                        out.push(b'\n');
                    }
                }
            }
        }
        out.extend_from_slice(b"</Document>\n</kml>\n");

        // Resources: copy everything referenced, keeping its archive path.
        let mut hrefs: Vec<String> = Vec::new();
        for (_, raw) in &styles {
            scan_hrefs(raw, &mut hrefs);
        }
        for f in &features {
            if let Some(raw) = &f.raw_xml {
                scan_hrefs(raw, &mut hrefs);
            }
        }
        for (_, raw) in &doc_items {
            scan_hrefs(raw, &mut hrefs);
        }
        hrefs.sort();
        hrefs.dedup();

        let is_zip = is_archive(archive)?;
        let mut pairs: Vec<(String, String)> = Vec::new();
        // Hrefs whose written form differs from their archive entry need the
        // markup rewritten, otherwise Google Earth looks for a path we did not
        // write.
        let mut rewrites: Vec<(String, String)> = Vec::new();
        if is_zip {
            let mut src = zip::ZipArchive::new(File::open(archive)?)?;
            for h in &hrefs {
                let entry = normalise_relative(h);
                if entry.starts_with("..") || entry.is_empty() {
                    warnings.push(format!("skipped resource outside the archive: {h}"));
                    continue;
                }
                if src.by_name(&entry).is_err() {
                    warnings.push(format!("resource not found in archive: {h}"));
                    continue;
                }
                if entry != *h {
                    rewrites.push((h.clone(), entry.clone()));
                    // Raw markup carries the escaped form of `&`.
                    if h.contains('&') {
                        rewrites.push((h.replace('&', "&amp;"), entry.clone()));
                    }
                }
                pairs.push((entry.clone(), entry));
            }
        } else if !hrefs.is_empty() {
            warnings.push(format!(
                "{} referenced resources cannot be embedded from a KML file",
                hrefs.len()
            ));
        }

        let rewritten_entries: HashSet<String> =
            rewrites.iter().map(|(_, to)| to.clone()).collect();
        if !rewrites.is_empty() {
            let mut text = String::from_utf8(out.clone())
                .map_err(|_| ExportError::Io(std::io::Error::other("non-utf8 kml")))?;
            for (from, to) in &rewrites {
                let target = format!("<href>{}</href>", escape_text(to));
                text = text.replace(&format!("<href>{from}</href>"), &target);
            }
            out = text.into_bytes();
        }

        // The last point at which cancelling changes anything: after this the
        // archive is written in one pass, and a half-written KMZ would be worse
        // than none.
        if cancel.load(Ordering::Relaxed) {
            return Err(ExportError::Cancelled);
        }
        progress(features.len(), total);

        let tmp = temp_path(output);
        if let Some(parent) = output.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let mut src_archive = if is_zip {
            Some(zip::ZipArchive::new(File::open(archive)?)?)
        } else {
            None
        };
        write_archive(&tmp, &out, &pairs, src_archive.as_mut())?;
        std::fs::rename(&tmp, output)?;

        let source_after = hash_file(archive)?;
        if source_after != source_before {
            return Err(ExportError::SourceModified);
        }

        let output_bytes = std::fs::metadata(output).map(|m| m.len()).unwrap_or(0);
        Ok(ExportReport {
            features: features.len(),
            folders: keep.len(),
            styles: styles.len(),
            resources: pairs
                .iter()
                .map(|(src, out)| ResourceEntry {
                    source_entry: src.clone(),
                    output_entry: out.clone(),
                    bytes: 0,
                    sha256: String::new(),
                    rewritten: rewritten_entries.contains(out),
                })
                .collect(),
            warnings,
            output_bytes,
            clipped_away,
            source_sha256: source_after,
            source_unchanged: true,
        })
    }

    fn push_raw(f: &ExportFeature, warnings: &mut Vec<String>, out: &mut Vec<u8>) {
        match &f.raw_xml {
            Some(raw) => {
                out.extend_from_slice(raw.as_bytes());
                out.push(b'\n');
            }
            None => warnings.push(format!(
                "feature {} has no stored markup and was skipped",
                f.id
            )),
        }
    }

    fn emit_folder(
        id: i64,
        rows: &[FolderRow],
        index: &HashMap<i64, usize>,
        buckets: &BTreeMap<Option<i64>, Vec<(i64, u8, Slot<'_>)>>,
        warnings: &mut Vec<String>,
        out: &mut Vec<u8>,
    ) {
        let Some(&i) = index.get(&id) else {
            return;
        };
        let row = &rows[i];
        match row.raw_start_tag.as_deref().map(str::trim) {
            Some(t) if !t.is_empty() => out.extend_from_slice(t.as_bytes()),
            _ => out.extend_from_slice(b"<Folder>"),
        }
        out.push(b'\n');

        let has_items = buckets
            .get(&Some(id))
            .map(|v| v.iter().any(|(_, _, s)| matches!(s, Slot::Raw(_))))
            .unwrap_or(false);
        if !has_items {
            // A folder with no stored children still needs its name.
            if let Some(n) = &row.name {
                if !n.is_empty() {
                    out.extend_from_slice(format!("<name>{}</name>\n", escape_text(n)).as_bytes());
                }
            }
        }

        if let Some(items) = buckets.get(&Some(id)) {
            for (_, _, slot) in items {
                match slot {
                    Slot::Folder(child) => emit_folder(*child, rows, index, buckets, warnings, out),
                    Slot::Feature(f) => push_raw(f, warnings, out),
                    Slot::Raw(raw) => {
                        out.extend_from_slice(raw.as_bytes());
                        out.push(b'\n');
                    }
                }
            }
        }
        out.extend_from_slice(b"</Folder>\n");
    }

    fn scan_hrefs(xml: &str, out: &mut Vec<String>) {
        let mut rest = xml;
        while let Some(i) = rest.find("<href>") {
            rest = &rest[i + 6..];
            let Some(j) = rest.find("</href>") else { break };
            let href = rest[..j].trim();
            if !href.is_empty()
                && !href.starts_with('#')
                && !href.starts_with("data:")
                && !href.contains("://")
                && !href.starts_with('/')
                && !has_drive_prefix(href)
            {
                out.push(href.replace("&amp;", "&"));
            }
            rest = &rest[j + 7..];
        }
    }
}

pub use db_export::{export_dataset, export_dataset_with, DatasetExportOptions};
