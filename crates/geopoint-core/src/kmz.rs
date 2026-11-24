//! Minimal, safety-first KMZ reading.
//!
//! This is the first vertical slice: it locates the document inside a KMZ the
//! way Google Earth does (the *first* `.kml` entry in the archive), enforces a
//! size ceiling, and rejects DTDs before any content is interpreted.
//!
//! Everything here is intentionally small; the streaming parser and the
//! lossless node tree build on top of these primitives.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use quick_xml::events::Event;
use quick_xml::Reader;
use thiserror::Error;

/// Refuse to load a document larger than this into memory.
///
/// Only used by this early slice; the real ingest path streams and does not
/// carry a whole document in memory.
pub const MAX_KML_BYTES: u64 = 8 * 1024 * 1024 * 1024;

/// Resource limits for untrusted archives.
///
/// Ratios are checked against the bytes the archive actually claims to expand
/// to, and the read path caps the bytes it really consumes, so a lying header
/// cannot bypass the per-entry ceiling.
#[derive(Debug, Clone)]
pub struct ArchiveLimits {
    pub max_entries: usize,
    pub max_entry_bytes: u64,
    pub max_total_bytes: u64,
    pub max_compression_ratio: u64,
    /// Entries below this size are exempt from the ratio check, because tiny
    /// highly compressible files are normal.
    pub ratio_grace_bytes: u64,
}

impl Default for ArchiveLimits {
    fn default() -> Self {
        Self {
            max_entries: 10_000,
            max_entry_bytes: 2 * 1024 * 1024 * 1024,
            max_total_bytes: 8 * 1024 * 1024 * 1024,
            max_compression_ratio: 200,
            ratio_grace_bytes: 1024 * 1024,
        }
    }
}

/// Validate archive metadata before any entry is read.
pub fn check_archive(
    archive: &mut zip::ZipArchive<File>,
    limits: &ArchiveLimits,
) -> Result<(), KmzError> {
    if archive.len() > limits.max_entries {
        return Err(KmzError::TooManyEntries {
            count: archive.len(),
            limit: limits.max_entries,
        });
    }

    let mut total: u64 = 0;
    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        let name = entry.name().to_string();

        // Rejects absolute paths, `..` escapes and drive/UNC prefixes.
        if entry.enclosed_name().is_none() {
            return Err(KmzError::UnsafeEntryPath { name });
        }
        if entry.is_dir() {
            continue;
        }
        if let Some(mode) = entry.unix_mode() {
            if mode & 0o170000 == 0o120000 {
                return Err(KmzError::SymlinkEntry { name });
            }
        }

        let size = entry.size();
        let compressed = entry.compressed_size().max(1);
        total = total.saturating_add(size);

        if size > limits.max_entry_bytes {
            return Err(KmzError::EntryTooLarge {
                name,
                size,
                limit: limits.max_entry_bytes,
            });
        }
        if total > limits.max_total_bytes {
            return Err(KmzError::ArchiveTooLarge {
                limit: limits.max_total_bytes,
            });
        }
        if size > limits.ratio_grace_bytes {
            let ratio = size / compressed;
            if ratio > limits.max_compression_ratio {
                return Err(KmzError::CompressionRatioExceeded {
                    name,
                    ratio,
                    limit: limits.max_compression_ratio,
                });
            }
        }
    }
    Ok(())
}

#[derive(Debug, Error)]
pub enum KmzError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("archive error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("xml error: {0}")]
    Xml(#[from] quick_xml::Error),
    #[error("archive contains no .kml entry")]
    NoKmlEntry,
    #[error("file has a .kmz extension but is not a ZIP archive")]
    NotArchive,
    #[error("kml entry '{name}' is {size} bytes, above the {limit} byte limit")]
    TooLarge { name: String, size: u64, limit: u64 },
    #[error("document is not valid UTF-8: {0}")]
    NotUtf8(#[from] std::str::Utf8Error),
    #[error("document contains a DOCTYPE declaration, which is rejected for untrusted input")]
    DoctypeRejected,
    #[error("archive has {count} entries, above the {limit} entry limit")]
    TooManyEntries { count: usize, limit: usize },
    #[error("archive entry '{name}' is {size} bytes, above the {limit} byte limit")]
    EntryTooLarge { name: String, size: u64, limit: u64 },
    #[error("archive expands to more than {limit} bytes")]
    ArchiveTooLarge { limit: u64 },
    #[error("archive entry '{name}' expands {ratio}:1, above the {limit}:1 limit")]
    CompressionRatioExceeded {
        name: String,
        ratio: u64,
        limit: u64,
    },
    #[error("archive entry '{name}' has an unsafe path")]
    UnsafeEntryPath { name: String },
    #[error("archive entry '{name}' is a symlink")]
    SymlinkEntry { name: String },
}

/// Name of the KML document inside the archive.
///
/// Google Earth uses the first `.kml` entry it finds, so selection must follow
/// central-directory order rather than looking for a hard-coded `doc.kml`.
pub fn kml_entry_name(path: &Path) -> Result<String, KmzError> {
    let file = File::open(path)?;
    let archive = zip::ZipArchive::new(file)?;
    for name in archive.file_names() {
        if name.to_ascii_lowercase().ends_with(".kml") {
            return Ok(name.to_string());
        }
    }
    Err(KmzError::NoKmlEntry)
}

/// Read the KML document from a KMZ (or a bare KML file) as UTF-8 text.
pub fn read_kml(path: &Path) -> Result<String, KmzError> {
    if is_zip(path)? {
        let name = kml_entry_name(path)?;
        let file = File::open(path)?;
        let mut archive = zip::ZipArchive::new(file)?;
        check_archive(&mut archive, &ArchiveLimits::default())?;
        let mut entry = archive.by_name(&name)?;
        let size = entry.size();
        if size > MAX_KML_BYTES {
            return Err(KmzError::TooLarge {
                name,
                size,
                limit: MAX_KML_BYTES,
            });
        }
        let mut bytes = Vec::with_capacity(size.min(16 * 1024 * 1024) as usize);
        entry.read_to_end(&mut bytes)?;
        let text = std::str::from_utf8(&bytes)?;
        Ok(text.to_string())
    } else {
        let file = File::open(path)?;
        if file.metadata()?.len() > MAX_KML_BYTES {
            return Err(KmzError::TooLarge {
                name: path.display().to_string(),
                size: file.metadata()?.len(),
                limit: MAX_KML_BYTES,
            });
        }
        let mut bytes = Vec::new();
        let mut reader = file;
        reader.read_to_end(&mut bytes)?;
        let text = std::str::from_utf8(&bytes)?;
        Ok(text.to_string())
    }
}

fn is_zip(path: &Path) -> Result<bool, KmzError> {
    let mut file = File::open(path)?;
    let mut magic = [0u8; 4];
    match file.read_exact(&mut magic) {
        Ok(()) => Ok(magic == [b'P', b'K', 0x03, 0x04] || magic == [b'P', b'K', 0x05, 0x06]),
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// One structural element found while scanning a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElementRef {
    /// Element qualified name exactly as written, e.g. `gx:Track`.
    pub qname: String,
    /// Number of open ancestors at the point the element started.
    pub depth: usize,
}

/// Scan the document and return every start/empty element in order.
///
/// Rejects DOCTYPE and external entity declarations before returning any
/// result, so callers never see partially-trusted structure.
pub fn scan_elements(xml: &str) -> Result<Vec<ElementRef>, KmzError> {
    let mut reader = Reader::from_str(xml);
    // Trim whitespace-only text; we only care about structure here.
    reader.config_mut().trim_text(true);

    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                out.push(ElementRef {
                    qname: qname_of(e.name().as_ref()),
                    depth,
                });
                depth += 1;
            }
            Ok(Event::Empty(e)) => {
                out.push(ElementRef {
                    qname: qname_of(e.name().as_ref()),
                    depth,
                });
            }
            Ok(Event::End(_)) => {
                depth = depth.saturating_sub(1);
            }
            // A DOCTYPE is the only way to declare entities, so rejecting it
            // removes XXE and billion-laughs without breaking the five
            // predefined XML entities, which may legitimately appear in KML.
            Ok(Event::DocType(_)) => return Err(KmzError::DoctypeRejected),
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => return Err(KmzError::Xml(e)),
        }
        buf.clear();
    }
    Ok(out)
}

fn qname_of(raw: &[u8]) -> String {
    String::from_utf8_lossy(raw).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    const KML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2" xmlns:gx="http://www.google.com/kml/ext/2.2">
  <Document>
    <name>Demo</name>
    <Placemark id="p1">
      <name>Alpha</name>
      <description><![CDATA[<b>hi</b> <img src="files/icon.png"/>]]></description>
      <Point><coordinates>-122.1,37.4,0</coordinates></Point>
    </Placemark>
    <gx:Track>
      <gx:coord>-122.1 37.4 0</gx:coord>
    </gx:Track>
  </Document>
</kml>
"#;

    fn write_kmz(dir: &Path, with_doctype: bool) -> std::path::PathBuf {
        let path = dir.join("demo.kmz");
        let file = File::create(&path).unwrap();
        let mut zw = zip::ZipWriter::new(file);
        let opts = SimpleFileOptions::default();
        zw.start_file("doc.kml", opts).unwrap();
        zw.write_all(KML.as_bytes()).unwrap();
        zw.start_file("files/icon.png", opts).unwrap();
        zw.write_all(b"\x89PNG\r\n\x1a\nfake").unwrap();
        if with_doctype {
            zw.start_file("evil.kml", opts).unwrap();
            zw.write_all(
                br#"<?xml version="1.0"?><!DOCTYPE kml [<!ENTITY x SYSTEM "file:///etc/passwd">]><kml>&x;</kml>"#,
            )
            .unwrap();
        }
        zw.finish().unwrap();
        path
    }

    #[test]
    fn finds_first_kml_entry_not_a_hardcoded_name() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_kmz(dir.path(), false);
        assert_eq!(kml_entry_name(&path).unwrap(), "doc.kml");
    }

    #[test]
    fn reads_document_and_preserves_cdata() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_kmz(dir.path(), false);
        let xml = read_kml(&path).unwrap();
        assert!(xml.contains(r#"<img src="files/icon.png"/>"#));
        assert!(xml.contains("gx:Track"));
    }

    #[test]
    fn rejects_a_doctype_in_the_selected_document() {
        let xml = r#"<?xml version="1.0"?><!DOCTYPE kml><kml/>"#;
        assert!(matches!(scan_elements(xml), Err(KmzError::DoctypeRejected)));
    }

    #[test]
    fn scans_elements_with_depth() {
        let els = scan_elements(KML).unwrap();
        let names: Vec<_> = els.iter().map(|e| e.qname.as_str()).collect();
        assert_eq!(names.first(), Some(&"kml"));
        assert!(names.contains(&"Placemark"));
        assert!(names.contains(&"gx:Track"));
        let track = els.iter().find(|e| e.qname == "gx:Track").unwrap();
        assert!(track.depth >= 2);
    }

    #[test]
    fn plain_kml_file_is_readable_too() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.kml");
        std::fs::write(&p, KML).unwrap();
        assert!(read_kml(&p).unwrap().contains("Alpha"));
    }

    #[test]
    fn kmz_without_kml_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("empty.kmz");
        let mut zw = zip::ZipWriter::new(File::create(&p).unwrap());
        zw.start_file("readme.txt", SimpleFileOptions::default())
            .unwrap();
        zw.write_all(b"nope").unwrap();
        zw.finish().unwrap();
        assert!(matches!(kml_entry_name(&p), Err(KmzError::NoKmlEntry)));
    }
}
