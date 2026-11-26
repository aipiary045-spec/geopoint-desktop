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
//!   logs/                   crash reports, written by the shell's panic hook
//! ```
//!
//! An import copies the source to `originals/` first and indexes the copy, so
//! a file the user later moves, edits or deletes cannot change what GeoPoint
//! believes it was given. Re-importing identical bytes reuses the existing
//! dataset instead of duplicating it.
pub mod area;
pub mod clock;
pub mod crash;
pub mod geocode;
pub mod pdf;
pub mod prefs;
pub mod report;
pub mod selection;
pub mod startup;
pub mod sysinfo;
pub mod view;
pub mod windows;
pub mod xlsx;

use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use geopoint_core::clip::ClipRegion;
use geopoint_core::export::{export_dataset_with, DatasetExportOptions, ExportError};
use geopoint_core::ingest::{ingest_with, IngestError, IngestObserver};
use geopoint_core::kmz::ArchiveLimits;
use geopoint_core::measure::Totals;
use geopoint_core::search::{select_circle, select_polygon, Circle, Point};
use geopoint_core::store::{
    DatasetId, ExplorerFacets, ExplorerFilter, ExplorerPage, FeatureDetail, FeatureId, MapPoint,
    MapShapes, SearchHit, Store, StoreError,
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
    #[error(
        "not enough free disk space: this needs about {needed_mb} MB, but only {free_mb} MB is free"
    )]
    InsufficientSpace { needed_mb: u64, free_mb: u64 },
    #[error("cancelled")]
    Cancelled,
    #[error("could not write the workbook: {0}")]
    Workbook(#[from] rust_xlsxwriter::XlsxError),
}

/// Which part of an import is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportPhase {
    Reading,
    Copying,
    Indexing,
    Verifying,
}

/// One progress update. `done`/`total` are bytes *of the current phase*: the
/// archive while reading, copying or verifying, and the decoded KML while
/// indexing. `features` is the count written to the index so far.
#[derive(Debug, Clone, Copy)]
pub struct ImportProgress {
    pub phase: ImportPhase,
    pub done: u64,
    pub total: u64,
    pub features: usize,
}

/// Which part of an export is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportPhase {
    Selecting,
    Writing,
    Validating,
}

/// One progress update for an export, shaped like [`ImportProgress`].
///
/// `done`/`total` count features: selected while selecting, written while
/// writing (loaded, for a KMZ), and re-imported while validating. A phase whose
/// size is not known yet reports `total: 0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportProgress {
    pub phase: ExportPhase,
    pub done: usize,
    pub total: usize,
}

/// Stop an export that was asked to stop.
pub(crate) fn check_cancel(cancel: &AtomicBool) -> Result<(), LibraryError> {
    if cancel.load(Ordering::Relaxed) {
        Err(LibraryError::Cancelled)
    } else {
        Ok(())
    }
}

/// Bytes to reserve before indexing a source of `source_bytes`.
///
/// The decoded KML is commonly several times the compressed archive, the index
/// roughly follows it, and validation writes a second copy of that index. The
/// fixed reserve covers small sources that still need database pages.
///
/// This is deliberately conservative: refusing a legitimate import because a
/// disk is nearly full is recoverable, while a half-written index in a full
/// disk is not.
pub fn import_space_estimate(source_bytes: u64) -> u64 {
    source_bytes
        .saturating_mul(6)
        .saturating_add(256 * 1024 * 1024)
}

/// Fail before writing anything when the volume holding `dir` cannot hold
/// `needed` more bytes.
///
/// Running out of space mid-decode otherwise surfaces as a write error after
/// minutes of work, and can leave a partial index behind.
pub fn ensure_free_space(dir: &Path, needed: u64) -> Result<(), LibraryError> {
    let free = fs4::available_space(dir)?;
    if free < needed {
        return Err(LibraryError::InsufficientSpace {
            needed_mb: needed / (1024 * 1024),
            free_mb: free / (1024 * 1024),
        });
    }
    Ok(())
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
    /// Size of the stored original, so the UI can say what deleting frees.
    pub archive_bytes: u64,
}

/// Disk use of the library, for an honest "what is this costing me" line.
#[derive(Debug, Clone, Copy, Default)]
pub struct StorageInfo {
    pub index_bytes: u64,
    pub originals_bytes: u64,
    pub datasets: usize,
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
        // Scratch is disposable: drop anything a crash left behind so a stopped
        // import cannot cost gigabytes forever.
        let scratch = root.join("scratch");
        let _ = std::fs::remove_dir_all(&scratch);
        std::fs::create_dir_all(root.join("originals"))?;
        std::fs::create_dir_all(&scratch)?;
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
        self.import_with(source, name, &AtomicBool::new(false), &mut |_| {})
    }

    /// Import while reporting progress and honouring cancellation.
    ///
    /// `cancel` is checked between stages and every 1024 XML events. A
    /// cancelled import rolls its partial index back, so retrying is clean.
    pub fn import_with(
        &mut self,
        source: &Path,
        name: Option<&str>,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<ImportSummary, LibraryError> {
        if !source.is_file() {
            return Err(LibraryError::NotAFile(source.to_path_buf()));
        }
        let total = std::fs::metadata(source)?.len();
        progress(ImportProgress {
            phase: ImportPhase::Reading,
            done: 0,
            total,
            features: 0,
        });
        let sha = hash_file_progress(source, &mut |done| {
            progress(ImportProgress {
                phase: ImportPhase::Reading,
                done,
                total,
                features: 0,
            })
        })?;
        if cancel.load(Ordering::Relaxed) {
            return Err(LibraryError::Cancelled);
        }

        // Same bytes already indexed: reuse the dataset, but make sure the
        // stored original is still present.
        if let Some((dataset_id, existing_name, features)) = self.store.dataset_by_sha(&sha)? {
            let stored = self.original_path(&sha, source);
            if !stored.is_file() {
                self.copy_in_with(source, &stored, cancel, &mut |done| {
                    progress(ImportProgress {
                        phase: ImportPhase::Copying,
                        done,
                        total,
                        features: 0,
                    })
                })?;
            }
            progress(ImportProgress {
                phase: ImportPhase::Verifying,
                done: total,
                total,
                features: features as usize,
            });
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

        // Refuse before copying or decoding anything: a 500 MB archive needs
        // several GB to decode and index, and failing halfway is worse than
        // failing now.
        let source_bytes = std::fs::metadata(source)?.len();
        ensure_free_space(&self.root, import_space_estimate(source_bytes))?;

        let stored = self.original_path(&sha, source);
        if !stored.is_file() {
            self.copy_in_with(source, &stored, cancel, &mut |done| {
                progress(ImportProgress {
                    phase: ImportPhase::Copying,
                    done,
                    total,
                    features: 0,
                })
            })?;
        }
        // The copy is now the source of truth: index that, never the user's file.
        let name = name.map(|n| n.to_string()).unwrap_or_else(|| {
            source
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Imported dataset".to_string())
        });
        let scratch = self.root.join("scratch");
        progress(ImportProgress {
            phase: ImportPhase::Indexing,
            done: 0,
            total,
            features: 0,
        });
        let mut observer = ImportObserver { cancel, progress };
        let report = ingest_with(
            &stored,
            &mut self.store,
            &scratch,
            &name,
            &ArchiveLimits::default(),
            &mut observer,
        )?;
        self.store.set_archive_sha(report.dataset_id, &sha)?;
        self.clean_scratch()?;

        // Integrity check: the stored copy must still hash to what we recorded.
        progress(ImportProgress {
            phase: ImportPhase::Verifying,
            done: total,
            total,
            features: report.features,
        });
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
            let archive_bytes = sha
                .as_deref()
                .and_then(|s| self.find_original(s))
                .and_then(|p| std::fs::metadata(p).ok())
                .map(|m| m.len())
                .unwrap_or(0);
            out.push(DatasetInfo {
                id,
                name,
                features,
                folders: self.store.folder_count(id)?,
                styles: self.store.style_count(id)?,
                sha256: sha,
                bounds: self.store.dataset_bounds(id)?,
                unsupported: self.store.unsupported(id)?,
                archive_bytes,
            });
        }
        Ok(out)
    }

    /// Disk use of the whole library.
    pub fn storage(&self) -> Result<StorageInfo, LibraryError> {
        let mut index_bytes = 0;
        for name in ["library.db", "library.db-wal", "library.db-shm"] {
            if let Ok(meta) = std::fs::metadata(self.root.join(name)) {
                if meta.is_file() {
                    index_bytes += meta.len();
                }
            }
        }
        let mut originals_bytes = 0;
        for entry in std::fs::read_dir(self.root.join("originals"))?.flatten() {
            if let Ok(meta) = entry.metadata() {
                if meta.is_file() {
                    originals_bytes += meta.len();
                }
            }
        }
        Ok(StorageInfo {
            index_bytes,
            originals_bytes,
            datasets: self.store.list_datasets()?.len(),
        })
    }

    /// Remove a dataset from the index, and optionally its stored original.
    ///
    /// The original is the user's data, so keeping it is the default: the
    /// dataset can be re-imported from it. Deleting it is only safe once no
    /// other dataset refers to the same bytes, which deduplication normally
    /// guarantees but is checked anyway.
    pub fn delete_dataset(
        &mut self,
        dataset_id: DatasetId,
        delete_original: bool,
    ) -> Result<(), LibraryError> {
        let sha = self.store.dataset_sha(dataset_id)?;
        self.store.delete_dataset(dataset_id)?;
        if delete_original {
            if let Some(sha) = sha {
                if self.store.dataset_by_sha(&sha)?.is_none() {
                    if let Some(path) = self.find_original(&sha) {
                        match std::fs::remove_file(&path) {
                            Ok(()) => {}
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                            Err(e) => return Err(e.into()),
                        }
                    }
                }
            }
        }
        // Reclaiming space is best effort: the rows are already gone, and a
        // locked database must not turn a successful delete into an error.
        let _ = self.store.vacuum();
        self.clean_scratch()?;
        Ok(())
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

    /// One page of the explorer table: filtered, sorted and counted in SQL.
    pub fn explorer_page(&self, filter: &ExplorerFilter) -> Result<ExplorerPage, LibraryError> {
        Ok(self.store.explorer_page(filter)?)
    }

    /// The geometry types and folder paths this dataset actually has.
    pub fn explorer_facets(&self, dataset_id: DatasetId) -> Result<ExplorerFacets, LibraryError> {
        Ok(self.store.explorer_facets(dataset_id)?)
    }

    /// Everything the inspector shows about one placemark.
    pub fn feature_detail(&self, feature_id: FeatureId) -> Result<FeatureDetail, LibraryError> {
        Ok(self.store.feature_detail(feature_id)?)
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
        self.export_with_clip_progress(
            dataset_id,
            feature_ids,
            output,
            provenance,
            clip,
            &mut |_| {},
        )
    }

    /// Export while reporting which phase is running.
    ///
    /// Export cannot be interrupted mid-write, but the phases tell the UI that
    /// the long validation re-import is progress rather than a hang.
    pub fn export_with_clip_progress(
        &self,
        dataset_id: DatasetId,
        feature_ids: Option<Vec<FeatureId>>,
        output: &Path,
        provenance: Option<String>,
        clip: Option<ClipRegion>,
        progress: &mut dyn FnMut(ExportPhase),
    ) -> Result<ExportSummary, LibraryError> {
        let never = AtomicBool::new(false);
        // The coarse callback reports phase changes, not every count update.
        let mut last: Option<ExportPhase> = None;
        self.export_with_clip_cancellable(
            dataset_id,
            feature_ids,
            output,
            provenance,
            clip,
            &never,
            &mut |p| {
                if last != Some(p.phase) {
                    last = Some(p.phase);
                    progress(p.phase);
                }
            },
        )
    }

    /// Export, reporting how far it has got and stopping when `cancel` is set.
    ///
    /// Cancellation is honoured while the features are loaded and clipped. Once
    /// the file has been written, the job is done: the validation re-import runs
    /// to completion, because reporting a complete file as cancelled would be a
    /// lie and truncating it would be worse.
    #[allow(clippy::too_many_arguments)]
    pub fn export_with_clip_cancellable(
        &self,
        dataset_id: DatasetId,
        feature_ids: Option<Vec<FeatureId>>,
        output: &Path,
        provenance: Option<String>,
        clip: Option<ClipRegion>,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(ExportProgress),
    ) -> Result<ExportSummary, LibraryError> {
        check_cancel(cancel)?;
        let total = match &feature_ids {
            Some(ids) => ids.len(),
            None => self.store().feature_ids(dataset_id)?.len(),
        };
        let sha = self
            .store
            .dataset_sha(dataset_id)?
            .ok_or(LibraryError::NoOriginal(dataset_id))?;
        let original = self
            .find_original(&sha)
            .ok_or(LibraryError::MissingOriginal(dataset_id))?;

        let report = export_dataset_with(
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
            cancel,
            &mut |done, all| {
                progress(ExportProgress {
                    phase: ExportPhase::Writing,
                    done,
                    total: all.max(total),
                });
            },
        )
        .map_err(|e| match e {
            ExportError::Cancelled => LibraryError::Cancelled,
            other => LibraryError::from(other),
        })?;

        progress(ExportProgress {
            phase: ExportPhase::Validating,
            done: 0,
            total: report.features,
        });
        let scratch = self.root.join("scratch").join("verify");
        let validation = match &clip {
            Some(region) => {
                validate_clipped_export(&self.store, dataset_id, output, &scratch, region)
                    .map_err(LibraryError::from)
            }
            None => validate_dataset_export(
                &self.store,
                dataset_id,
                output,
                &scratch,
                feature_ids.as_deref(),
            )
            .map_err(LibraryError::from),
        };
        // Validation writes a whole re-imported index; its only purpose is the
        // report we are about to read, so it must not stay on disk — even when
        // validation itself failed.
        self.clean_scratch()?;
        let validation = validation?;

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

    fn copy_in_with(
        &self,
        source: &Path,
        dest: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64),
    ) -> Result<(), LibraryError> {
        // Write to a temporary name first so an interrupted copy can never look
        // like a complete original.
        let tmp = dest.with_extension("part");
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut cancelled = false;
        {
            let mut input = BufReader::new(File::open(source)?);
            let mut out = File::create(&tmp)?;
            let mut buf = vec![0u8; 1 << 20];
            let mut done = 0u64;
            loop {
                if cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                    break;
                }
                let n = input.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n])?;
                done += n as u64;
                progress(done);
            }
            out.sync_all()?;
            // Handles close here, before the partial file is removed: Windows
            // refuses to delete an open file.
        }
        if cancelled {
            let _ = std::fs::remove_file(&tmp);
            return Err(LibraryError::Cancelled);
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

    /// Remove and recreate the disposable working directory.
    fn clean_scratch(&self) -> Result<(), LibraryError> {
        let scratch = self.root.join("scratch");
        let _ = std::fs::remove_dir_all(&scratch);
        std::fs::create_dir_all(scratch)?;
        Ok(())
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
    hash_file_progress(path, &mut |_| {})
}

fn hash_file_progress(
    path: &Path,
    progress: &mut dyn FnMut(u64),
) -> Result<String, std::io::Error> {
    let mut file = BufReader::new(File::open(path)?);
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut done = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        done += n as u64;
        progress(done);
    }
    Ok(hex(&hasher.finalize()))
}

/// Forwards parser progress and cancellation into an import callback.
struct ImportObserver<'a> {
    cancel: &'a AtomicBool,
    progress: &'a mut dyn FnMut(ImportProgress),
}

impl IngestObserver for ImportObserver<'_> {
    fn progress(&mut self, features: usize, bytes: u64, total_bytes: u64) {
        // Both numbers are decoded-KML bytes. Using the archive size here would
        // make the percentage reach 100% early and report more MB than the file.
        (self.progress)(ImportProgress {
            phase: ImportPhase::Indexing,
            done: bytes,
            total: total_bytes,
            features,
        });
    }

    fn cancelled(&mut self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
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
