//! The primary user journey, as one call.
//!
//! "Pick an area on the map or by coordinates, and get a new KMZ containing
//! everything the original held for that area." Selection, export and
//! validation already exist; this module states the journey in one place so
//! the UI cannot accidentally assemble a different one, and so the promise is
//! testable end to end.

use std::path::Path;

use geopoint_core::clip::{ClipError, ClipRegion};
use geopoint_core::measure::Totals;
use geopoint_core::search::{Circle, Point};
use geopoint_core::store::DatasetId;

use crate::{ExportPhase, ExportProgress, ExportSummary, Library, LibraryError};

/// The area the user picked.
#[derive(Debug, Clone, PartialEq)]
pub enum Area {
    /// A point and a radius, from the map or from typed coordinates.
    Circle(Circle),
    /// A drawn ring, in drawing order.
    Polygon(Vec<Point>),
}

/// What to do with features that cross the area boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportMode {
    /// Keep whole geometry. Nothing is cut, so nothing is lost, but features
    /// that straddle the boundary bring their outside parts along.
    #[default]
    WholeFeatures,
    /// Cut geometry to the area. Features entirely outside are omitted.
    ClipToArea,
}

/// What the export actually contained, for showing the user.
#[derive(Debug, Clone)]
pub struct AreaExport {
    /// Features the area selected, before any clipping.
    pub selected: usize,
    pub mode: ExportMode,
    pub summary: ExportSummary,
}

/// How many features an area would select, and a few of their names.
///
/// This is what the map shows while the user drags a radius: it answers
/// "how much would this export?" without writing a file.
#[derive(Debug, Clone, PartialEq)]
pub struct AreaPreview {
    /// Exact number of features the area selects.
    pub count: usize,
    /// Up to [`PREVIEW_SAMPLE`] names, sorted so repeated previews match.
    pub sample: Vec<String>,
    /// Selected features that have no name; counted, but not sampled.
    pub unnamed: usize,
    /// Land area and road length in the selection, plus geometry counts.
    pub totals: Totals,
}

/// How many names a preview returns.
pub const PREVIEW_SAMPLE: usize = 5;

#[derive(Debug, thiserror::Error)]
pub enum AreaError {
    #[error(transparent)]
    Library(#[from] LibraryError),
    #[error(transparent)]
    Store(#[from] geopoint_core::store::StoreError),
    #[error("no features fall inside the selected area")]
    NothingSelected,
    #[error("the selected area cannot be clipped: {0}")]
    Clip(#[from] ClipError),
}

impl Library {
    /// Select an area and export it as a new, standalone KMZ.
    ///
    /// This is the app's main purpose in one call: the exported file contains
    /// the selected features with their folders, styles, descriptions,
    /// ExtendedData, resources and unknown elements intact, and is validated by
    /// re-importing it before the summary is returned.
    pub fn export_area(
        &self,
        dataset_id: DatasetId,
        area: &Area,
        mode: ExportMode,
        output: &Path,
        provenance: Option<String>,
    ) -> Result<AreaExport, AreaError> {
        self.export_area_progress(dataset_id, area, mode, output, provenance, &mut |_| {})
    }

    /// Same journey, reporting each phase so the window can show progress.
    pub fn export_area_progress(
        &self,
        dataset_id: DatasetId,
        area: &Area,
        mode: ExportMode,
        output: &Path,
        provenance: Option<String>,
        progress: &mut dyn FnMut(ExportProgress),
    ) -> Result<AreaExport, AreaError> {
        progress(ExportProgress {
            phase: ExportPhase::Selecting,
        });
        let ids = match area {
            Area::Circle(circle) => self.select_circle(dataset_id, circle, usize::MAX)?,
            Area::Polygon(ring) => self.select_polygon(dataset_id, ring, usize::MAX)?,
        };
        if ids.is_empty() {
            return Err(AreaError::NothingSelected);
        }

        let clip = match mode {
            ExportMode::WholeFeatures => None,
            ExportMode::ClipToArea => Some(match area {
                Area::Circle(circle) => ClipRegion::from_circle(circle),
                Area::Polygon(ring) => ClipRegion::from_polygon(ring)?,
            }),
        };

        let summary = self.export_with_clip_progress(
            dataset_id,
            Some(ids.clone()),
            output,
            provenance,
            clip,
            progress,
        )?;
        Ok(AreaExport {
            selected: ids.len(),
            mode,
            summary,
        })
    }

    /// Report what an area would select, without writing anything.
    ///
    /// An area with nothing in it is a normal answer here, not an error: the
    /// user is usually still dragging.
    pub fn preview_area(
        &self,
        dataset_id: DatasetId,
        area: &Area,
    ) -> Result<AreaPreview, AreaError> {
        let ids = match area {
            Area::Circle(circle) => self.select_circle(dataset_id, circle, usize::MAX)?,
            Area::Polygon(ring) => self.select_polygon(dataset_id, ring, usize::MAX)?,
        };
        if ids.is_empty() {
            return Ok(AreaPreview {
                count: 0,
                sample: Vec::new(),
                unnamed: 0,
                totals: Totals::default(),
            });
        }

        let mut unnamed = 0usize;
        let mut names: Vec<String> = Vec::new();
        for name in self.store.feature_names(dataset_id, &ids)? {
            match name.as_deref().map(str::trim) {
                Some(n) if !n.is_empty() => names.push(n.to_string()),
                _ => unnamed += 1,
            }
        }
        names.sort();
        names.truncate(PREVIEW_SAMPLE);

        // Cached at import, so a wide preview is a SQL sum rather than a
        // geometry parse.
        let totals = self.store.totals_for(&ids)?;

        Ok(AreaPreview {
            count: ids.len(),
            sample: names,
            unnamed,
            totals,
        })
    }
}
