//! Tabular and printable companions to the KMZ export.
//!
//! A KMZ is the data. Someone reviewing an export usually also wants the same
//! selection as a table they can sort, and a one-page summary they can send on.
//! Both are written from the index, so they report what the selection contains
//! without re-reading the archive, and both say only what GeoPoint measured.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{SystemTime, UNIX_EPOCH};

use geopoint_core::measure::Totals;
use geopoint_core::store::DatasetId;

use crate::area::Area;
use crate::selection::ExportSelection;
use crate::{check_cancel, write_atomic, ExportPhase, ExportProgress, Library, LibraryError};

#[derive(Debug, Clone)]
pub struct CsvReport {
    pub output: PathBuf,
    pub rows: usize,
}

#[derive(Debug, Clone)]
pub struct SummaryReport {
    pub output: PathBuf,
    pub features: usize,
    pub totals: Totals,
}

/// A description long enough for a report row, short enough for one cell.
const DESCRIPTION_LIMIT: usize = 2_000;

impl Library {
    /// Write the area's features as a CSV table.
    ///
    /// Columns are fixed rather than one per `ExtendedData` key: a KMZ can have
    /// a different key on every placemark, and a table with ten thousand
    /// near-empty columns is worse than a column holding `key=value` pairs.
    pub fn export_area_csv(
        &self,
        dataset_id: DatasetId,
        area: &Area,
        output: &Path,
    ) -> Result<CsvReport, LibraryError> {
        let never = AtomicBool::new(false);
        self.export_area_csv_with(dataset_id, area, output, &never, &mut |_| {})
    }

    /// Select and write a CSV, honouring cancellation and reporting progress.
    pub fn export_area_csv_with(
        &self,
        dataset_id: DatasetId,
        area: &Area,
        output: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(ExportProgress),
    ) -> Result<CsvReport, LibraryError> {
        check_cancel(cancel)?;
        progress(ExportProgress {
            phase: ExportPhase::Selecting,
            done: 0,
            total: 0,
        });
        let selection = self.prepare_export(dataset_id, area)?;
        self.export_selection_csv_with(&selection, output, cancel, progress)
    }

    /// Write an already-measured selection as a CSV table.
    ///
    /// The Export Center holds the selection between measuring and writing, so
    /// the table has exactly the rows whose totals it was shown.
    pub fn export_selection_csv(
        &self,
        selection: &ExportSelection,
        output: &Path,
    ) -> Result<CsvReport, LibraryError> {
        let never = AtomicBool::new(false);
        self.export_selection_csv_with(selection, output, &never, &mut |_| {})
    }

    /// Write an already-measured selection as CSV, stopping when asked.
    ///
    /// The rows are read in one query, so cancellation is checked every 256
    /// rows while the text is built and once more before the file is written;
    /// a cancelled export therefore creates no file at all.
    pub fn export_selection_csv_with(
        &self,
        selection: &ExportSelection,
        output: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(ExportProgress),
    ) -> Result<CsvReport, LibraryError> {
        check_cancel(cancel)?;
        let rows = self.store().report_rows(&selection.feature_ids)?;
        let total = rows.len();
        let mut text = String::with_capacity(rows.len() * 160 + 512);
        // Excel needs the BOM to read UTF-8 without mangling names.
        text.push('\u{feff}');
        text.push_str(&csv_row(&[
            "Name",
            "Folder",
            "Type",
            "Longitude",
            "Latitude",
            "Area m2",
            "Length m",
            "Description",
            "Attributes",
        ]));
        for (i, row) in rows.iter().enumerate() {
            if i % 256 == 0 {
                check_cancel(cancel)?;
                progress(ExportProgress {
                    phase: ExportPhase::Writing,
                    done: i,
                    total,
                });
            }
            text.push_str(&csv_row(&[
                &row.name.clone().unwrap_or_default(),
                &row.folder.clone().unwrap_or_default(),
                &row.geom_type.clone().unwrap_or_default(),
                &row.lon.map(|v| format!("{v:.7}")).unwrap_or_default(),
                &row.lat.map(|v| format!("{v:.7}")).unwrap_or_default(),
                &format!("{:.2}", row.area_m2),
                &format!("{:.1}", row.length_m),
                &clip(
                    &row.description.clone().unwrap_or_default(),
                    DESCRIPTION_LIMIT,
                ),
                &row.attributes
                    .iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join("; "),
            ]));
        }
        check_cancel(cancel)?;
        progress(ExportProgress {
            phase: ExportPhase::Writing,
            done: total,
            total,
        });
        write_atomic(output, text.as_bytes())?;
        Ok(CsvReport {
            output: output.to_path_buf(),
            rows: total,
        })
    }

    /// Write a one-page HTML summary of the area's contents.
    ///
    /// HTML rather than PDF: every Windows machine can open and print it with
    /// no dependency bundled into the app, and it stays selectable text.
    pub fn export_area_summary(
        &self,
        dataset_id: DatasetId,
        area: &Area,
        output: &Path,
    ) -> Result<SummaryReport, LibraryError> {
        let never = AtomicBool::new(false);
        self.export_area_summary_with(dataset_id, area, output, &never, &mut |_| {})
    }

    /// Select and write the HTML summary, honouring cancellation.
    pub fn export_area_summary_with(
        &self,
        dataset_id: DatasetId,
        area: &Area,
        output: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(ExportProgress),
    ) -> Result<SummaryReport, LibraryError> {
        check_cancel(cancel)?;
        let selection = self.prepare_export(dataset_id, area)?;
        self.export_selection_summary_with(&selection, output, cancel, progress)
    }

    /// Write an already-measured selection as a one-page HTML summary.
    pub fn export_selection_summary(
        &self,
        selection: &ExportSelection,
        output: &Path,
    ) -> Result<SummaryReport, LibraryError> {
        let never = AtomicBool::new(false);
        self.export_selection_summary_with(selection, output, &never, &mut |_| {})
    }

    /// Write the HTML summary, stopping when asked.
    pub fn export_selection_summary_with(
        &self,
        selection: &ExportSelection,
        output: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(ExportProgress),
    ) -> Result<SummaryReport, LibraryError> {
        check_cancel(cancel)?;
        let rows = self.store().report_rows(&selection.feature_ids)?;
        progress(ExportProgress {
            phase: ExportPhase::Writing,
            done: 0,
            total: rows.len(),
        });
        let totals = selection.totals;
        let dataset = selection.dataset_name.clone();

        let mut by_type: BTreeMap<String, usize> = BTreeMap::new();
        for row in &rows {
            let key = row
                .geom_type
                .clone()
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| "no geometry".to_string());
            *by_type.entry(key).or_insert(0) += 1;
        }
        let mut folders: BTreeMap<String, usize> = BTreeMap::new();
        for row in &rows {
            let key = row
                .folder
                .clone()
                .filter(|f| !f.trim().is_empty())
                .unwrap_or_else(|| "Top level".to_string());
            *folders.entry(key).or_insert(0) += 1;
        }
        let mut folders: Vec<(String, usize)> = folders.into_iter().collect();
        folders.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        folders.truncate(15);

        let mut html = String::with_capacity(4096);
        html.push_str("<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\n");
        html.push_str(&format!(
            "<title>GeoPoint summary — {}</title>\n",
            escape_html(&dataset)
        ));
        html.push_str(
            "<style>body{font:14px/1.55 system-ui,Segoe UI,Roboto,sans-serif;color:#111;margin:40px;\
             max-width:820px}h1{font-size:22px;margin:0 0 4px}h2{font-size:13px;text-transform:uppercase;\
             letter-spacing:.1em;color:#666;margin:26px 0 6px}table{border-collapse:collapse;width:100%}\
             td,th{border-bottom:1px solid #e5e7eb;padding:6px 8px;text-align:left}th{color:#666;\
             font-weight:600;font-size:12px}td.n{text-align:right;font-variant-numeric:tabular-nums}\
             .sub{color:#666;margin:0 0 22px}footer{margin-top:28px;color:#666;font-size:12px}</style>\n\
             </head><body>\n",
        );
        html.push_str(&format!("<h1>{}</h1>\n", escape_html(&dataset)));
        html.push_str(&format!(
            "<p class=\"sub\">Area export summary · {}</p>\n",
            utc_stamp()
        ));

        html.push_str("<h2>Selection</h2>\n<table>\n");
        html.push_str(&row2("Area", &describe_area(&selection.area)));
        html.push_str(&row2("Features", &rows.len().to_string()));
        html.push_str(&row2("Dataset", &dataset));
        // An area can only select features that have a location; saying how
        // many were left out is the report's half of the preservation promise.
        html.push_str(&row2(
            "Left out (no location)",
            &selection.unplaced.to_string(),
        ));
        html.push_str("</table>\n");

        html.push_str("<h2>Contents</h2>\n<table>\n");
        html.push_str("<tr><th>Geometry</th><th class=\"n\">Features</th></tr>\n");
        for (kind, count) in &by_type {
            html.push_str(&format!(
                "<tr><td>{}</td><td class=\"n\">{}</td></tr>\n",
                escape_html(kind),
                count
            ));
        }
        html.push_str("</table>\n");

        html.push_str("<h2>Land and road</h2>\n<table>\n");
        html.push_str(&row2("Polygon area", &format!("{:.2} m²", totals.area_m2)));
        html.push_str(&row2("Line length", &format!("{:.1} m", totals.length_m)));
        html.push_str(&row2(
            "Polygons / lines / points",
            &format!("{} / {} / {}", totals.polygons, totals.lines, totals.points),
        ));
        html.push_str("</table>\n");

        if !folders.is_empty() {
            html.push_str("<h2>Folders</h2>\n<table>\n");
            html.push_str("<tr><th>Folder</th><th class=\"n\">Features</th></tr>\n");
            for (folder, count) in &folders {
                html.push_str(&format!(
                    "<tr><td>{}</td><td class=\"n\">{}</td></tr>\n",
                    escape_html(folder),
                    count
                ));
            }
            html.push_str("</table>\n");
        }

        html.push_str(
            "<footer>Measured by GeoPoint from its index of the imported file. \
             Areas project each ring onto a local plane using WGS84 radii of curvature \
             and lengths use haversine segments, so both are good to well under 0.1% at \
             city and regional scale but should not be quoted as geodetic results. The \
             exported KMZ is the data itself; this page only describes it.</footer>\n\
             </body></html>\n",
        );

        check_cancel(cancel)?;
        progress(ExportProgress {
            phase: ExportPhase::Writing,
            done: rows.len(),
            total: rows.len(),
        });
        write_atomic(output, html.as_bytes())?;
        Ok(SummaryReport {
            output: output.to_path_buf(),
            features: rows.len(),
            totals,
        })
    }
}

pub(crate) fn describe_area(area: &Area) -> String {
    match area {
        Area::Circle(c) => format!("{:.5}, {:.5} within {:.0} m", c.lon, c.lat, c.radius_m),
        Area::Polygon(ring) => format!("drawn outline, {} corners", ring.len()),
    }
}

fn csv_row(fields: &[&str]) -> String {
    let mut line = String::new();
    for (i, field) in fields.iter().enumerate() {
        if i > 0 {
            line.push(',');
        }
        line.push_str(&csv_field(field));
    }
    line.push_str("\r\n");
    line
}

/// RFC 4180 quoting. Always quoted, so a field that grows a comma later cannot
/// silently shift the columns.
fn csv_field(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        if ch == '"' {
            out.push('"');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

fn escape_html(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

fn row2(label: &str, value: &str) -> String {
    format!(
        "<tr><td>{}</td><td>{}</td></tr>\n",
        escape_html(label),
        escape_html(value)
    )
}

pub(crate) fn clip(value: &str, limit: usize) -> String {
    if value.chars().count() <= limit {
        return value.to_string();
    }
    let mut out: String = value.chars().take(limit).collect();
    out.push('…');
    out
}

/// UTC timestamp with no date-library dependency.
pub(crate) fn utc_stamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let rem = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02} UTC",
        rem / 3600,
        (rem % 3600) / 60
    )
}

/// Days since 1970-01-01 to a proleptic Gregorian date (Howard Hinnant's
/// `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quoted_field_survives_commas_quotes_and_newlines() {
        assert_eq!(csv_field("plain"), "\"plain\"");
        assert_eq!(csv_field("a,b"), "\"a,b\"");
        assert_eq!(csv_field("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(csv_field("two\nlines"), "\"two\nlines\"");
    }

    #[test]
    fn html_escapes_the_five_dangerous_characters() {
        assert_eq!(
            escape_html("<b>A & B</b> \"x\" 'y'"),
            "&lt;b&gt;A &amp; B&lt;/b&gt; &quot;x&quot; &#39;y&#39;"
        );
    }

    #[test]
    fn dates_are_gregorian() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_723), (2024, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
    }

    #[test]
    fn a_long_description_is_clipped_on_a_character_boundary() {
        let text = "é".repeat(50);
        let clipped = clip(&text, 10);
        assert_eq!(clipped.chars().count(), 11);
        assert!(clipped.ends_with('…'));
    }
}
