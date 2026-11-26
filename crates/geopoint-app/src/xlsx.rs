//! The XLSX workbook: one selection as a workbook someone can sort, filter and
//! sort out.
//!
//! A CSV is one flat table, which is right for a machine and awkward for a
//! person reviewing a chunk of field data. This writes the same selection as six
//! sheets — features, their `ExtendedData` pairs, folders, how the selection was
//! made, its measurement summary, and what the workbook does not contain — from
//! one [`ExportSelection`], so the workbook and the KMZ cannot describe
//! different sets.
//!
//! Numbers stay in SI (square metres and metres), the units the index stores.
//! The window can print them in hectares, acres, square miles, feet or miles,
//! but a workbook is read by other people and other machines, so it states one
//! unit and says so in every sheet that uses it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use rust_xlsxwriter::{Color, Format, Workbook, Worksheet, XlsxError};

use crate::report::{clip, describe_area, utc_stamp};
use crate::selection::ExportSelection;
use crate::{check_cancel, write_atomic, ExportPhase, ExportProgress, Library, LibraryError};

/// What the workbook contains, for the window to report.
#[derive(Debug, Clone)]
pub struct WorkbookReport {
    pub output: PathBuf,
    /// Feature rows written.
    pub features: usize,
    /// `ExtendedData` key/value pairs written.
    pub attributes: usize,
    /// Distinct folders among the selected features.
    pub folders: usize,
    pub sheets: Vec<&'static str>,
}

/// Sheet order, which is also the order the report lists them in.
pub const SHEETS: [&str; 6] = [
    "Features",
    "Attributes",
    "Folders",
    "Selection",
    "Measurements",
    "Notes",
];

/// A description fits one cell without turning the row into a wall of text.
const DESCRIPTION_LIMIT: usize = 2_000;

impl Library {
    /// Write the area's selection as an Excel workbook.
    pub fn export_area_xlsx(
        &self,
        dataset_id: i64,
        area: &crate::area::Area,
        output: &Path,
    ) -> Result<WorkbookReport, LibraryError> {
        let never = AtomicBool::new(false);
        self.export_area_xlsx_with(dataset_id, area, output, &never, &mut |_| {})
    }

    /// Select and write the workbook, honouring cancellation.
    pub fn export_area_xlsx_with(
        &self,
        dataset_id: i64,
        area: &crate::area::Area,
        output: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(ExportProgress),
    ) -> Result<WorkbookReport, LibraryError> {
        check_cancel(cancel)?;
        progress(ExportProgress {
            phase: ExportPhase::Selecting,
            done: 0,
            total: 0,
        });
        let selection = self.prepare_export(dataset_id, area)?;
        self.export_selection_xlsx_with(&selection, output, cancel, progress)
    }

    /// Write an already-measured selection as an Excel workbook.
    pub fn export_selection_xlsx(
        &self,
        selection: &ExportSelection,
        output: &Path,
    ) -> Result<WorkbookReport, LibraryError> {
        let never = AtomicBool::new(false);
        self.export_selection_xlsx_with(selection, output, &never, &mut |_| {})
    }

    /// Write the workbook, stopping when asked.
    pub fn export_selection_xlsx_with(
        &self,
        selection: &ExportSelection,
        output: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(ExportProgress),
    ) -> Result<WorkbookReport, LibraryError> {
        check_cancel(cancel)?;
        let rows = self.store().report_rows(&selection.feature_ids)?;
        let total = rows.len();
        let unsupported = self.store().unsupported(selection.dataset_id)?;

        let header = Format::new()
            .set_bold()
            .set_background_color(Color::RGB(0xF1F3F5));
        let bold = Format::new().set_bold();
        let coord = Format::new().set_num_format("0.0000000");
        let area = Format::new().set_num_format("#,##0.00");
        let length = Format::new().set_num_format("#,##0.0");
        let count = Format::new().set_num_format("#,##0");

        let mut workbook = Workbook::new();

        let features_sheet = workbook.add_worksheet();
        features_sheet.set_name(SHEETS[0])?;
        write_headers(
            features_sheet,
            &[
                ("Name", 38.0),
                ("Folder", 30.0),
                ("Type", 14.0),
                ("Longitude", 13.0),
                ("Latitude", 13.0),
                ("Area (m²)", 15.0),
                ("Length (m)", 14.0),
                ("Description", 60.0),
            ],
            &header,
        )?;
        features_sheet.set_freeze_panes(1, 0)?;
        for (i, row) in rows.iter().enumerate() {
            if i % 256 == 0 {
                check_cancel(cancel)?;
                progress(ExportProgress {
                    phase: ExportPhase::Writing,
                    done: i,
                    total,
                });
            }
            let r = i as u32 + 1;
            features_sheet.write_string(r, 0, row.name.clone().unwrap_or_default())?;
            features_sheet.write_string(r, 1, row.folder.clone().unwrap_or_default())?;
            features_sheet.write_string(r, 2, row.geom_type.clone().unwrap_or_default())?;
            if let Some(lon) = row.lon {
                features_sheet.write_number_with_format(r, 3, lon, &coord)?;
            }
            if let Some(lat) = row.lat {
                features_sheet.write_number_with_format(r, 4, lat, &coord)?;
            }
            features_sheet.write_number_with_format(r, 5, row.area_m2, &area)?;
            features_sheet.write_number_with_format(r, 6, row.length_m, &length)?;
            features_sheet.write_string(
                r,
                7,
                clip(
                    &row.description.clone().unwrap_or_default(),
                    DESCRIPTION_LIMIT,
                ),
            )?;
        }
        features_sheet.autofilter(0, 0, 1.max(rows.len() as u32), 7)?;

        let attributes_sheet = workbook.add_worksheet();
        attributes_sheet.set_name(SHEETS[1])?;
        write_headers(
            attributes_sheet,
            &[
                ("Feature id", 12.0),
                ("Feature", 38.0),
                ("Key", 28.0),
                ("Value", 50.0),
            ],
            &header,
        )?;
        attributes_sheet.set_freeze_panes(1, 0)?;
        let mut attributes = 0usize;
        let mut attribute_row = 1u32;
        for row in &rows {
            for (key, value) in &row.attributes {
                attributes_sheet.write_number(attribute_row, 0, row.id as f64)?;
                attributes_sheet.write_string(
                    attribute_row,
                    1,
                    row.name.clone().unwrap_or_default(),
                )?;
                attributes_sheet.write_string(attribute_row, 2, key)?;
                attributes_sheet.write_string(attribute_row, 3, value)?;
                attributes += 1;
                attribute_row += 1;
            }
        }
        attributes_sheet.autofilter(0, 0, 1.max(attribute_row), 3)?;

        let folder_counts = folder_counts(&rows);
        let folders_sheet = workbook.add_worksheet();
        folders_sheet.set_name(SHEETS[2])?;
        write_headers(
            folders_sheet,
            &[("Folder", 60.0), ("Features", 12.0)],
            &header,
        )?;
        folders_sheet.set_freeze_panes(1, 0)?;
        for (i, (folder, n)) in folder_counts.iter().enumerate() {
            let r = i as u32 + 1;
            folders_sheet.write_string(r, 0, folder)?;
            folders_sheet.write_number_with_format(r, 1, *n as f64, &count)?;
        }
        folders_sheet.autofilter(0, 0, 1.max(folder_counts.len() as u32), 1)?;

        // How the user got this set: the one sheet that makes the workbook a
        // record of a decision rather than an anonymous table.
        let selection_sheet = workbook.add_worksheet();
        selection_sheet.set_name(SHEETS[3])?;
        write_headers(selection_sheet, &[("Item", 32.0), ("Value", 90.0)], &header)?;
        let mut r = 1u32;
        selection_sheet.write_string_with_format(r, 0, "Dataset", &bold)?;
        selection_sheet.write_string(r, 1, &selection.dataset_name)?;
        r += 1;
        selection_sheet.write_string_with_format(r, 0, "Features selected", &bold)?;
        selection_sheet.write_number_with_format(r, 1, selection.features() as f64, &count)?;
        r += 1;
        selection_sheet.write_string_with_format(r, 0, "Area", &bold)?;
        selection_sheet.write_string(r, 1, describe_area(&selection.area))?;
        r += 1;
        selection_sheet.write_string_with_format(r, 0, "Export mode", &bold)?;
        selection_sheet.write_string(
            r,
            1,
            "Whole features: geometry crossing the boundary is kept complete",
        )?;
        r += 1;
        selection_sheet.write_string_with_format(r, 0, "Features with no name", &bold)?;
        selection_sheet.write_number_with_format(r, 1, selection.unnamed as f64, &count)?;
        r += 1;
        selection_sheet.write_string_with_format(r, 0, "Left out (no location)", &bold)?;
        selection_sheet.write_number_with_format(r, 1, selection.unplaced as f64, &count)?;
        r += 1;
        selection_sheet.write_string_with_format(r, 0, "Measured from", &bold)?;
        selection_sheet.write_string(r, 1, "GeoPoint's index of the imported file")?;
        r += 1;
        selection_sheet.write_string_with_format(r, 0, "Written", &bold)?;
        selection_sheet.write_string(r, 1, utc_stamp())?;

        let measurements_sheet = workbook.add_worksheet();
        measurements_sheet.set_name(SHEETS[4])?;
        write_headers(
            measurements_sheet,
            &[("Metric", 26.0), ("Value", 18.0), ("Unit", 12.0)],
            &header,
        )?;
        let metrics: [(&str, f64, &str, &Format); 5] = [
            (
                "Polygon area (holes subtracted)",
                selection.totals.area_m2,
                "m²",
                &area,
            ),
            ("Line length", selection.totals.length_m, "m", &length),
            (
                "Polygons",
                selection.totals.polygons as f64,
                "features",
                &count,
            ),
            ("Lines", selection.totals.lines as f64, "features", &count),
            ("Points", selection.totals.points as f64, "features", &count),
        ];
        for (i, (label, value, unit, format)) in metrics.iter().enumerate() {
            let row = i as u32 + 1;
            measurements_sheet.write_string(row, 0, *label)?;
            measurements_sheet.write_number_with_format(row, 1, *value, format)?;
            measurements_sheet.write_string(row, 2, *unit)?;
        }

        // What the workbook does not contain. A table is not the data, and the
        // notes say so in the file itself rather than in a conversation.
        let notes_sheet = workbook.add_worksheet();
        notes_sheet.set_name(SHEETS[5])?;
        write_headers(notes_sheet, &[("Topic", 30.0), ("Detail", 110.0)], &header)?;
        let left_out = if selection.unplaced == 0 {
            "None: every feature in this dataset has a location.".to_string()
        } else {
            format!(
                "{} feature(s) in this dataset have no location, so no area can select them.",
                selection.unplaced
            )
        };
        let unmodelled = if unsupported.is_empty() {
            "Nothing: every element in the imported file was modelled.".to_string()
        } else {
            unsupported
                .iter()
                .map(|(tag, n)| format!("{tag} ×{n}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let notes = [
            ("Source", format!("Dataset “{}”", selection.dataset_name)),
            (
                "Geometry",
                "Longitude and latitude are each feature's centre. Full geometry, styles, \
                 descriptions and unknown elements stay in the KMZ export, not here."
                    .to_string(),
            ),
            (
                "Measurements",
                "Area projects each ring onto a local plane at its mean latitude using \
                 WGS84 radii of curvature, and length uses haversine segments: within a \
                 tenth of a percent of a geodesic area at city and regional scale, but \
                 not a geodetic result."
                    .to_string(),
            ),
            ("Units", "Square metres and metres. The window can display the same figures in hectares, acres, square kilometres, square miles, feet or miles.".to_string()),
            ("Left out", left_out),
            ("Preserved but not modelled", unmodelled),
            (
                "This workbook",
                "A table for reading and sorting. Use the KMZ export for anything another GIS will open.".to_string(),
            ),
        ];
        for (i, (topic, detail)) in notes.iter().enumerate() {
            let row = i as u32 + 1;
            notes_sheet.write_string_with_format(row, 0, *topic, &bold)?;
            notes_sheet.write_string(row, 1, detail)?;
        }

        // One buffer, one atomic rename: a cancelled or crashed write can never
        // leave a half workbook that looks complete.
        check_cancel(cancel)?;
        progress(ExportProgress {
            phase: ExportPhase::Writing,
            done: total,
            total,
        });
        let bytes = workbook.save_to_buffer()?;
        write_atomic(output, &bytes)?;

        Ok(WorkbookReport {
            output: output.to_path_buf(),
            features: rows.len(),
            attributes,
            folders: folder_counts.len(),
            sheets: SHEETS.to_vec(),
        })
    }
}

/// Write a bold header row and set a width for every column that names one.
fn write_headers(
    sheet: &mut Worksheet,
    titles: &[(&str, f64)],
    header: &Format,
) -> Result<(), XlsxError> {
    for (col, (title, width)) in titles.iter().enumerate() {
        let c = col as u16;
        sheet.write_string_with_format(0, c, *title, header)?;
        sheet.set_column_width(c, *width)?;
    }
    Ok(())
}

/// Folder path to feature count, most crowded first, then alphabetical.
///
/// Features outside a folder are grouped under "Top level" rather than dropped:
/// a folder sheet that does not add up to the feature sheet is a bug report.
fn folder_counts(rows: &[geopoint_core::store::ReportRow]) -> Vec<(String, usize)> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for row in rows {
        let key = row
            .folder
            .clone()
            .filter(|f| !f.trim().is_empty())
            .unwrap_or_else(|| "Top level".to_string());
        *counts.entry(key).or_insert(0) += 1;
    }
    let mut out: Vec<(String, usize)> = counts.into_iter().collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}
