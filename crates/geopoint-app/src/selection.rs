//! The export-ready result set.
//!
//! Phase 5's last piece: one object carrying the selection, the dataset it came
//! from and the measurements of that selection, so every writer describes the
//! same thing. Before this, each writer re-selected the area and measured it
//! again; two calls seconds apart could disagree, and there was nothing for an
//! Export Center to hold between "the user picked this" and "write the files".
//!
//! The object is deliberately not a file, a job or a path: it is the answer to
//! "what would be exported, and how much is there?". The writers in
//! [`crate::report`] consume it; the KMZ export uses it for its selection; and
//! the XLSX/PDF exports in Phase 6 will read the same fields for their
//! selection-metadata and measurement-summary sheets.

use geopoint_core::measure::Totals;
use geopoint_core::store::{DatasetId, FeatureId};

use crate::area::{Area, PREVIEW_SAMPLE};
use crate::{Library, LibraryError};

/// An area's features, measured and ready to write.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportSelection {
    pub dataset_id: DatasetId,
    pub dataset_name: String,
    /// The area this result set came from, kept so a report can state it.
    pub area: Area,
    /// Selected features, in document order.
    pub feature_ids: Vec<FeatureId>,
    /// Land, road and geometry counts, from measurements cached at import.
    pub totals: Totals,
    /// Up to [`PREVIEW_SAMPLE`] names, sorted so repeated selections match.
    pub sample: Vec<String>,
    /// Selected features that have no name; counted, but not sampled.
    pub unnamed: usize,
    /// Features in the dataset with no location. An area can never select them,
    /// so every report built from this selection says how many were left out.
    pub unplaced: usize,
}

impl ExportSelection {
    /// How many features the result set holds.
    pub fn features(&self) -> usize {
        self.feature_ids.len()
    }

    /// True when the area holds nothing. That is a normal answer while the user
    /// is still dragging, not an error.
    pub fn is_empty(&self) -> bool {
        self.feature_ids.is_empty()
    }
}

impl Library {
    /// Measure what an area selects, without writing anything.
    ///
    /// This is the one selection path: the map preview, the KMZ export and both
    /// tabular writers go through it, so the count and the totals they show
    /// cannot come from different queries.
    pub fn prepare_export(
        &self,
        dataset_id: DatasetId,
        area: &Area,
    ) -> Result<ExportSelection, LibraryError> {
        let ids = match area {
            Area::Circle(circle) => self.select_circle(dataset_id, circle, usize::MAX)?,
            Area::Polygon(ring) => self.select_polygon(dataset_id, ring, usize::MAX)?,
        };

        let mut names: Vec<String> = Vec::new();
        let mut unnamed = 0usize;
        for name in self.store().feature_names(dataset_id, &ids)? {
            match name.as_deref().map(str::trim) {
                Some(n) if !n.is_empty() => names.push(n.to_string()),
                _ => unnamed += 1,
            }
        }
        names.sort();
        names.truncate(PREVIEW_SAMPLE);

        Ok(ExportSelection {
            dataset_id,
            dataset_name: self.store().dataset_name(dataset_id)?,
            area: area.clone(),
            // Cached at import, so this is a SQL sum rather than a geometry parse.
            totals: self.store().totals_for(&ids)?,
            feature_ids: ids,
            sample: names,
            unnamed,
            unplaced: self.store().unplaced_feature_count(dataset_id)? as usize,
        })
    }
}
