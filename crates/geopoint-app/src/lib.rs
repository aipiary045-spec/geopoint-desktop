//! GeoPoint application layer.
//!
//! Everything the desktop shell calls lives here, with no GUI dependency, so
//! the behaviour can be tested head-lessly. The library on disk keeps the
//! original import forever:
//!
//! ```text
//! <root>/
//!   library.db              derived index, rebuildable
//!   originals/<sha256>.kmz  immutable source of truth, content addressed
//!   scratch/                working space for decoded KML
//!   exports/                default output location (the user may choose another)
//! ```
//!
//! An import copies the source to `originals/` first and indexes the copy, so
//! a file the user later moves, edits or deletes cannot change what GeoPoint
//! believes it was given. Re-importing identical bytes reuses the existing
//! dataset instead of duplicating it.
pub mod area;
pub mod view;

use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};

use geopoint_core::clip::ClipRegion;
use geopoint_core::export::{export_dataset, DatasetExportOptions, ExportError};
use geopoint_core::ingest::{ingest, IngestError};
use geopoint_core::kmz::ArchiveLimits;
use geopoint_core::measure::Totals;
use geopoint_core::search::{select_circle, select_polygon, Circle, Point};
use geopoint_core::store::{
    DatasetId, FeatureId, MapPoint, MapShapes, SearchHit, Store, StoreError,
};
use geopoint_core::validate::{
    validate_clipped_export, validate_dataset_export, DatasetValidationError,
};
use sha2::{Digest, Sha256};

#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Ingest(#[from] IngestError),
    #[error(transparent)]
    Export(#[from] ExportError),
    #[error(transparent)]
    Validation(#[from] DatasetValidationError),
    #[error("not a file: {0}")]
    NotAFile(PathBuf),
    #[error("dataset {0} has no stored original, so it cannot be exported")]
    NoOriginal(DatasetId),
    #[error("the stored original for dataset {0} is missing from the library")]
    MissingOriginal(DatasetId),
}

#[derive(Debug, Clone)]
pub struct ImportSummary {
    pub dataset_id: DatasetId,
    pub name: String,
    pub features: usize,
    pub folders: usize,
    pub styles: usize,
    pub sha256: String,
    pub stored: PathBuf,
    /// True when these bytes were already imported and nothing was copied.
    pub deduplicated: bool,
    /// Elements preserved verbatim but not modelled, most frequent first.
    pub unsupported: Vec<(String, i64)>,
}

#[derive(Debug, Clone)]
pub struct DatasetInfo {
    pub id: DatasetId,
    pub name: String,
    pub features: i64,
    pub folders: i64,
    pub styles: i64,
    pub sha256: Option<String>,
    pub bounds: Option<(f64, f64, f64, f64)>,
    pub unsupported: Vec<(String, i64)>,
}

#[derive(Debug, Clone)]
pub struct ExportSummary {
    pub output: PathBuf,
    pub features: usize,
    pub folders: usize,
    pub styles: usize,
    pub resources: usize,
    pub warnings: Vec<String>,
    /// Result of re-importing the output and comparing it with the index.
    pub validation_ok: bool,
    pub mismatches: Vec<String>,
    /// Area and length actually written to the file, measured on re-import.
    pub totals: Totals,
}

pub struct Library {
    root: PathBuf,
    store: Store,
}

impl Library {
    /// Open (or create) a library at `root`.
    pub fn open(root: &Path) -> Result<Self, LibraryError> {
        std::fs::create_dir_all(root.join("originals"))?;
        std::fs::create_dir_all(root.join("scratch"))?;
        std::fs::create_dir_all(root.join("exports"))?;
        let store = Store::open(&root.join("library.db"))?;
        Ok(Self {
            root: root.to_path_buf(),
            store,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    /// Copy an archive into the library and index it.
    pub fn import(
        &mut self,
        source: &Path,
        name: Option<&str>,
    ) -> Result<ImportSummary, LibraryError> {
        if !source.is_file() {
            return Err(LibraryError::NotAFile(source.to_path_buf()));
        }
        let sha = hash_file(source)?;

        // Same bytes already indexed: reuse the dataset, but make sure the
        // stored original is still present.
        if let Some((dataset_id, existing_name, features)) = self.store.dataset_by_sha(&sha)? {
            let stored = self.original_path(&sha, source);
            if !stored.is_file() {
                self.copy_in(source, &stored)?;
            }
            return Ok(ImportSummary {
                dataset_id,
                name: existing_name,
                features: features as usize,
                folders: self.store.folder_count(dataset_id)? as usize,
                styles: self.store.style_count(dataset_id)? as usize,
                sha256: sha,
                stored,
                deduplicated: true,
                unsupported: self.store.unsupported(dataset_id)?,
            });
        }

        let stored = self.original_path(&sha, source);
        if !stored.is_file() {
            self.copy_in(source, &stored)?;
        }
        // The copy is now the source of truth: index that, never the user's file.
        let name = name.map(|n| n.to_string()).unwrap_or_else(|| {
            source
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Imported dataset".to_string())
        });
        let scratch = self.root.join("scratch");
        let report = ingest(
            &stored,
            &mut self.store,
            &scratch,
            &name,
            &ArchiveLimits::default(),
        )?;
        self.store.set_archive_sha(report.dataset_id, &sha)?;

        // Integrity check: the stored copy must still hash to what we recorded.
        let stored_sha = hash_file(&stored)?;
        if stored_sha != sha {
            return Err(LibraryError::Io(std::io::Error::other(
                "stored original changed while importing",
            )));
        }

        Ok(ImportSummary {
            dataset_id: report.dataset_id,
            name,
            features: report.features,
            folders: report.folders,
            styles: report.styles,
            sha256: sha,
            stored,
            deduplicated: false,
            unsupported: report.unsupported.clone(),
        })
    }

    pub fn datasets(&self) -> Result<Vec<DatasetInfo>, LibraryError> {
        let mut out = Vec::new();
        for (id, name, features, sha) in self.store.list_datasets()? {
            out.push(DatasetInfo {
                id,
                name,
                features,
                folders: self.store.folder_count(id)?,
                styles: self.store.style_count(id)?,
                sha256: sha,
                bounds: self.store.dataset_bounds(id)?,
                unsupported: self.store.unsupported(id)?,
            });
        }
        Ok(out)
    }

    /// Search this dataset's feature names and descriptions.
    pub fn search(
        &self,
        dataset_id: DatasetId,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SearchHit>, LibraryError> {
        Ok(self.store.search_features(dataset_id, query, limit)?)
    }

    /// Drawable geometry inside a viewport, simplified and bounded.
    pub fn map_shapes(
        &self,
        dataset_id: DatasetId,
        bbox: (f64, f64, f64, f64),
        feature_limit: usize,
        max_vertices: usize,
    ) -> Result<MapShapes, LibraryError> {
        Ok(self
            .store
            .map_shapes(dataset_id, bbox, feature_limit, max_vertices)?)
    }

    /// Drawable geometry at the detail appropriate to `zoom`.
    ///
    /// The map asks with a zoom rather than a limit so the policy lives in one
    /// place: far out, fewer and coarser features; close in, more and finer.
    pub fn map_shapes_at_zoom(
        &self,
        dataset_id: DatasetId,
        bbox: (f64, f64, f64, f64),
        zoom: f64,
    ) -> Result<MapShapes, LibraryError> {
        let lod = crate::view::lod_for_zoom(zoom);
        self.map_shapes(dataset_id, bbox, lod.feature_limit, lod.max_vertices)
    }

    /// Feature centres inside a viewport, for drawing on the map.
    pub fn map_points(
        &self,
        dataset_id: DatasetId,
        bbox: (f64, f64, f64, f64),
        limit: usize,
    ) -> Result<Vec<MapPoint>, LibraryError> {
        Ok(self.store.map_points(dataset_id, bbox, limit)?)
    }

    pub fn select_circle(
        &self,
        dataset_id: DatasetId,
        circle: &Circle,
        limit: usize,
    ) -> Result<Vec<FeatureId>, LibraryError> {
        Ok(select_circle(&self.store, dataset_id, circle, limit)?)
    }

    pub fn select_polygon(
        &self,
        dataset_id: DatasetId,
        ring: &[Point],
        limit: usize,
    ) -> Result<Vec<FeatureId>, LibraryError> {
        Ok(select_polygon(&self.store, dataset_id, ring, limit)?)
    }

    /// Export a selection (or the whole dataset) and validate the result.
    pub fn export(
        &self,
        dataset_id: DatasetId,
        feature_ids: Option<Vec<FeatureId>>,
        output: &Path,
        provenance: Option<String>,
    ) -> Result<ExportSummary, LibraryError> {
        self.export_with_clip(dataset_id, feature_ids, output, provenance, None)
    }

    /// Export, optionally cutting geometry to `clip` (ADR-021).
    ///
    /// A clipped export is validated differently: its geometry is meant to
    /// differ, so the check is that the file re-imports and that no coordinate
    /// outside the region survived.
    pub fn export_with_clip(
        &self,
        dataset_id: DatasetId,
        feature_ids: Option<Vec<FeatureId>>,
        output: &Path,
        provenance: Option<String>,
        clip: Option<ClipRegion>,
    ) -> Result<ExportSummary, LibraryError> {
        let sha = self
            .store
            .dataset_sha(dataset_id)?
            .ok_or(LibraryError::NoOriginal(dataset_id))?;
        let original = self
            .find_original(&sha)
            .ok_or(LibraryError::MissingOriginal(dataset_id))?;

        let report = export_dataset(
            &self.store,
            dataset_id,
            &original,
            output,
            &DatasetExportOptions {
                feature_ids: feature_ids.clone(),
                document_name: None,
                provenance,
                clip: clip.clone(),
            },
        )?;

        let scratch = self.root.join("scratch").join("verify");
        let validation = match &clip {
            Some(region) => {
                validate_clipped_export(&self.store, dataset_id, output, &scratch, region)?
            }
            None => validate_dataset_export(
                &self.store,
                dataset_id,
                output,
                &scratch,
                feature_ids.as_deref(),
            )?,
        };

        Ok(ExportSummary {
            output: output.to_path_buf(),
            features: report.features,
            folders: report.folders,
            styles: report.styles,
            resources: report.resources.len(),
            warnings: report.warnings,
            validation_ok: validation.ok,
            mismatches: validation.mismatches,
            totals: validation.totals.unwrap_or_default(),
        })
    }

    fn copy_in(&self, source: &Path, dest: &Path) -> Result<(), LibraryError> {
        // Write to a temporary name first so an interrupted copy can never look
        // like a complete original.
        let tmp = dest.with_extension("part");
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        {
            let mut input = BufReader::new(File::open(source)?);
            let mut out = File::create(&tmp)?;
            std::io::copy(&mut input, &mut out)?;
            out.sync_all()?;
        }
        std::fs::rename(&tmp, dest)?;
        Ok(())
    }

    fn original_path(&self, sha: &str, source: &Path) -> PathBuf {
        let ext = source
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .filter(|e| e == "kmz" || e == "kml")
            .unwrap_or_else(|| "kmz".to_string());
        self.root.join("originals").join(format!("{sha}.{ext}"))
    }

    fn find_original(&self, sha: &str) -> Option<PathBuf> {
        for ext in ["kmz", "kml"] {
            let p = self.root.join("originals").join(format!("{sha}.{ext}"));
            if p.is_file() {
                return Some(p);
            }
        }
        None
    }
}

/// SHA-256 of a file, streamed so large archives never sit in memory.
pub fn hash_file(path: &Path) -> Result<String, std::io::Error> {
    let mut file = BufReader::new(File::open(path)?);
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// Write bytes to `path` via a temporary file, so a partial write is never
/// mistaken for a finished export.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), std::io::Error> {
    let tmp = path.with_extension("part");
    {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}
