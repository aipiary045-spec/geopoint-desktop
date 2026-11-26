//! The primary user journey, as one call.
//!
//! "Pick an area on the map or by coordinates, and get a new KMZ containing
//! everything the original held for that area." Selection, export and
//! validation already exist; this module states the journey in one place so
//! the UI cannot accidentally assemble a different one, and so the promise is
//! testable end to end.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use geopoint_core::clip::{ClipError, ClipRegion};
use geopoint_core::search::{Circle, Point};
use geopoint_core::store::DatasetId;

use crate::{check_cancel, ExportPhase, ExportProgress, ExportSummary, Library, LibraryError};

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

/// How many feature names a selection samples.
///
/// The map shows these while the user drags a radius; the full list would be
/// useless at forty names and unaffordable at a hundred thousand.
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
        progress: &mut dyn FnMut(ExportPhase),
    ) -> Result<AreaExport, AreaError> {
        let never = AtomicBool::new(false);
        // The coarse callback reports phase changes, not every count update.
        let mut last: Option<ExportPhase> = None;
        self.export_area_cancellable(
            dataset_id,
            area,
            mode,
            output,
            provenance,
            &never,
            &mut |p| {
                if last != Some(p.phase) {
                    last = Some(p.phase);
                    progress(p.phase);
                }
            },
        )
    }

    /// The same journey, reporting counts and stopping when `cancel` is set.
    #[allow(clippy::too_many_arguments)]
    pub fn export_area_cancellable(
        &self,
        dataset_id: DatasetId,
        area: &Area,
        mode: ExportMode,
        output: &Path,
        provenance: Option<String>,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(ExportProgress),
    ) -> Result<AreaExport, AreaError> {
        check_cancel(cancel)?;
        progress(ExportProgress {
            phase: ExportPhase::Selecting,
            done: 0,
            total: 0,
        });
        // The same measured object the preview and the tabular writers use, so
        // the KMZ's "selected" count is the one the user was shown.
        let selection = self.prepare_export(dataset_id, area)?;
        if selection.is_empty() {
            return Err(AreaError::NothingSelected);
        }
        let selected = selection.features();

        let clip = match mode {
            ExportMode::WholeFeatures => None,
            ExportMode::ClipToArea => Some(match area {
                Area::Circle(circle) => ClipRegion::from_circle(circle),
                Area::Polygon(ring) => ClipRegion::from_polygon(ring)?,
            }),
        };

        let summary = self.export_with_clip_cancellable(
            dataset_id,
            Some(selection.feature_ids),
            output,
            provenance,
            clip,
            cancel,
            progress,
        )?;
        Ok(AreaExport {
            selected,
            mode,
            summary,
        })
    }
}
