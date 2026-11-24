//! The primary user journey, as one call.
//!
//! "Pick an area on the map or by coordinates, and get a new KMZ containing
//! everything the original held for that area." Selection, export and
//! validation already exist; this module states the journey in one place so
//! the UI cannot accidentally assemble a different one, and so the promise is
//! testable end to end.

use std::path::Path;

use geopoint_core::clip::{ClipError, ClipRegion};
use geopoint_core::search::{Circle, Point};
use geopoint_core::store::DatasetId;

use crate::{ExportSummary, Library, LibraryError};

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

#[derive(Debug, thiserror::Error)]
pub enum AreaError {
    #[error(transparent)]
    Library(#[from] LibraryError),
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

        let summary =
            self.export_with_clip(dataset_id, Some(ids.clone()), output, provenance, clip)?;
        Ok(AreaExport {
            selected: ids.len(),
            mode,
            summary,
        })
    }
}
