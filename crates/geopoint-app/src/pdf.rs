//! The PDF report: the selection as a document someone can print and file.
//!
//! Written from [`ExportSelection`], like every other writer, with `printpdf`.
//! The Phase 6 spike showed that the library has no table and no automatic
//! pagination — a table is rules plus text at computed positions — so this
//! module owns its layout: a masthead, the selection parameters, the measurement
//! summary, a feature table whose names wrap and which breaks across pages, and
//! the fidelity notes saying what a summary cannot contain.
//!
//! Two deliberate limits, both stated in the document itself:
//!
//! * Units are SI (m² and m). The window can display the reader's units; the
//!   report chooses one and says so rather than duplicating conversion factors.
//! * There is no map snapshot. Rendering the current view needs the window, and
//!   a report written from the index must be reproducible without one.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use geopoint_core::store::ReportRow;
use printpdf::*;

use crate::report::{describe_area, utc_stamp};
use crate::selection::ExportSelection;
use crate::{check_cancel, write_atomic, ExportPhase, ExportProgress, Library, LibraryError};

/// What the report contains, for the window to report.
#[derive(Debug, Clone)]
pub struct PdfReport {
    pub output: PathBuf,
    pub pages: usize,
    /// Feature rows written.
    pub features: usize,
}

/// A4, in millimetres.
const PAGE_W: f32 = 210.0;
const PAGE_H: f32 = 297.0;
const LEFT: f32 = 15.0;
const RIGHT: f32 = 195.0;
const TOP: f32 = 280.0;
/// The table may not run below this; the footer needs the rest.
const BOTTOM: f32 = 26.0;

/// Table columns, millimetres from the left edge.
const NAME_X: f32 = 15.0;
const TYPE_X: f32 = 92.0;
const AREA_RIGHT: f32 = 168.0;

/// A name wraps at this many characters. Helvetica's average advance at 7.6 pt
/// is about half the size, so 44 characters inside 76 mm is deliberately
/// conservative: a name that nearly fits loses a word rather than overrunning
/// the next column.
const NAME_LIMIT: usize = 44;
/// Long names stop after three lines; the rest is an ellipsis, not a page.
const MAX_NAME_LINES: usize = 3;
const LINE: f32 = 3.6;
const ROW_PAD: f32 = 3.0;
const TABLE_HEADER: f32 = 6.5;

const BODY: f32 = 7.6;
const SMALL: f32 = 7.0;
/// Wrap width for the notes, in characters.
const NOTE_LIMIT: usize = 112;

fn font(bold: bool) -> PdfFontHandle {
    PdfFontHandle::Builtin(if bold {
        BuiltinFont::HelveticaBold
    } else {
        BuiltinFont::Helvetica
    })
}

fn color(grey: f32) -> Color {
    Color::Rgb(Rgb::new(grey, grey, grey * 1.02, None))
}

fn text(ops: &mut Vec<Op>, x: f32, y: f32, size: f32, value: &str, bold: bool, grey: f32) {
    ops.extend_from_slice(&[
        Op::StartTextSection,
        Op::SetTextCursor {
            pos: Point::new(Mm(x), Mm(y)),
        },
        Op::SetFont {
            font: font(bold),
            size: Pt(size),
        },
        Op::SetFillColor { col: color(grey) },
        Op::ShowText {
            items: vec![TextItem::Text(value.to_string())],
        },
        Op::EndTextSection,
    ]);
}

/// Helvetica's advance width is roughly half the point size; good enough to sit
/// a number under its heading, and stated as an approximation rather than
/// pretended to be measurement.
fn approximate_mm(value: &str, size: f32) -> f32 {
    value.chars().count() as f32 * size * 0.5 / 2.834_646
}

fn right_text(ops: &mut Vec<Op>, right: f32, y: f32, size: f32, value: &str, grey: f32) {
    text(
        ops,
        right - approximate_mm(value, size),
        y,
        size,
        value,
        false,
        grey,
    );
}

fn line(ops: &mut Vec<Op>, x1: f32, y1: f32, x2: f32, y2: f32) {
    ops.push(Op::DrawLine {
        line: Line {
            points: vec![
                LinePoint {
                    p: Point::new(Mm(x1), Mm(y1)),
                    bezier: false,
                },
                LinePoint {
                    p: Point::new(Mm(x2), Mm(y2)),
                    bezier: false,
                },
            ],
            is_closed: false,
        },
    });
}

fn fill_rect(ops: &mut Vec<Op>, x: f32, y: f32, w: f32, h: f32) {
    ops.push(Op::DrawRectangle {
        rectangle: Rect {
            x: Pt::from(Mm(x)),
            y: Pt::from(Mm(y)),
            width: Pt::from(Mm(w)),
            height: Pt::from(Mm(h)),
            mode: Some(PaintMode::Fill),
            winding_order: Some(WindingOrder::NonZero),
        },
    });
}

fn heading(ops: &mut Vec<Op>, y: f32, value: &str) {
    text(ops, LEFT, y, 10.0, value, true, 0.12);
}

fn masthead(ops: &mut Vec<Op>, dataset: &str, written: &str, y: &mut f32) {
    text(ops, LEFT, *y, 18.0, "GeoPoint area report", true, 0.10);
    *y -= 7.5;
    text(
        ops,
        LEFT,
        *y,
        SMALL,
        &format!("Area export · {dataset} · {written}"),
        false,
        0.45,
    );
    *y -= 4.0;
    ops.push(Op::SetOutlineColor { col: color(0.85) });
    ops.push(Op::SetOutlineThickness { pt: Pt(0.5) });
    line(ops, LEFT, *y, RIGHT, *y);
    *y -= 9.0;
}

fn selection_block(ops: &mut Vec<Op>, selection: &ExportSelection, written: &str, y: &mut f32) {
    heading(ops, *y, "Selection");
    *y -= 6.5;
    let rows: [(&str, String); 7] = [
        ("Dataset", selection.dataset_name.clone()),
        ("Features selected", number(selection.features() as f64, 0)),
        ("Area", describe_area(&selection.area)),
        (
            "Export mode",
            "Whole features — geometry crossing the boundary is kept complete".to_string(),
        ),
        (
            "Left out (no location)",
            number(selection.unplaced as f64, 0),
        ),
        ("Features with no name", number(selection.unnamed as f64, 0)),
        ("Written", written.to_string()),
    ];
    for (label, value) in rows {
        text(ops, LEFT, *y, BODY, label, true, 0.35);
        text(ops, 62.0, *y, BODY, &value, false, 0.12);
        *y -= 5.2;
    }
}

fn measurements_block(ops: &mut Vec<Op>, selection: &ExportSelection, y: &mut f32) {
    *y -= 3.0;
    heading(ops, *y, "Measurements");
    *y -= 6.5;
    let t = selection.totals;
    let rows: [(&str, String, &str); 5] = [
        (
            "Polygon area (holes subtracted)",
            number(t.area_m2, 2),
            "m²",
        ),
        ("Line length", number(t.length_m, 1), "m"),
        ("Polygons", number(t.polygons as f64, 0), "features"),
        ("Lines", number(t.lines as f64, 0), "features"),
        ("Points", number(t.points as f64, 0), "features"),
    ];
    for (label, value, unit) in rows {
        text(ops, LEFT, *y, BODY, label, false, 0.12);
        text(
            ops,
            105.0 - approximate_mm(&value, BODY),
            *y,
            BODY,
            &value,
            false,
            0.12,
        );
        text(ops, 108.0, *y, BODY, unit, false, 0.45);
        *y -= 5.2;
    }
    *y -= 1.5;
    text(
        ops,
        LEFT,
        *y,
        SMALL,
        "Measured by GeoPoint from its index; area uses WGS84 ellipsoidal radii \
         and length uses haversine segments.",
        false,
        0.45,
    );
    *y -= 3.0;
}

fn table_header(ops: &mut Vec<Op>, top: f32) {
    ops.push(Op::SetFillColor { col: color(0.94) });
    fill_rect(ops, LEFT, top - TABLE_HEADER, RIGHT - LEFT, TABLE_HEADER);
    let baseline = top - 4.4;
    text(ops, NAME_X + 1.0, baseline, SMALL, "Name", true, 0.25);
    text(ops, TYPE_X + 1.0, baseline, SMALL, "Type", true, 0.25);
    text(ops, 137.0, baseline, SMALL, "Area (m²)", true, 0.25);
    text(ops, 175.0, baseline, SMALL, "Length (m)", true, 0.25);
}

fn row_height(lines: usize) -> f32 {
    lines as f32 * LINE + ROW_PAD
}

/// Draw one feature row and return the y of the rule under it.
fn draw_row(ops: &mut Vec<Op>, row: &ReportRow, name: &[String], top: f32) -> f32 {
    let baseline = top - 3.2;
    for (i, part) in name.iter().enumerate() {
        text(
            ops,
            NAME_X + 1.0,
            baseline - i as f32 * LINE,
            BODY,
            part,
            false,
            0.12,
        );
    }
    let kind = row.geom_type.clone().unwrap_or_default();
    text(ops, TYPE_X + 1.0, baseline, BODY, &kind, false, 0.30);
    right_text(
        ops,
        AREA_RIGHT,
        baseline,
        BODY,
        &number(row.area_m2, 2),
        0.12,
    );
    right_text(ops, RIGHT, baseline, BODY, &number(row.length_m, 1), 0.12);
    let bottom = top - row_height(name.len());
    line(ops, LEFT, bottom, RIGHT, bottom);
    bottom
}

/// A new page's masthead and table header; returns the y where rows start.
fn continuation(ops: &mut Vec<Op>, dataset: &str) -> f32 {
    text(ops, LEFT, TOP, 11.0, "GeoPoint area report", true, 0.10);
    text(
        ops,
        LEFT,
        TOP - 5.2,
        SMALL,
        &format!("{dataset} · continued"),
        false,
        0.45,
    );
    let top = TOP - 12.0;
    table_header(ops, top);
    top - TABLE_HEADER
}

/// The fidelity notes: every way this document is not the data.
fn notes(
    selection: &ExportSelection,
    unsupported: &[(String, i64)],
) -> Vec<(&'static str, String)> {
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
    vec![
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
             tenth of a percent of a geodesic area at city and regional scale, but not \
             a geodetic result."
                .to_string(),
        ),
        (
            "Units",
            "Square metres and metres. GeoPoint's window can display the same figures in \
             hectares, acres, square kilometres, square miles, feet or miles."
                .to_string(),
        ),
        ("Left out", left_out),
        ("Preserved but not modelled", unmodelled),
        (
            "This report",
            "A summary for reading and printing. The workbook has one row per feature and \
             per attribute; the KMZ is the data itself."
                .to_string(),
        ),
    ]
}

fn notes_height(items: &[(&'static str, String)]) -> f32 {
    8.0 + items
        .iter()
        .map(|(_, detail)| 4.6 + wrap(detail, NOTE_LIMIT).len() as f32 * 3.4 + 1.4)
        .sum::<f32>()
}

fn notes_block(ops: &mut Vec<Op>, items: &[(&'static str, String)], y: &mut f32) {
    heading(ops, *y, "What this report leaves out");
    *y -= 7.0;
    for (label, detail) in items {
        text(ops, LEFT, *y, 8.0, label, true, 0.30);
        *y -= 4.6;
        for part in wrap(detail, NOTE_LIMIT) {
            text(ops, LEFT, *y, SMALL, &part, false, 0.20);
            *y -= 3.4;
        }
        *y -= 1.4;
    }
}

fn footer(ops: &mut Vec<Op>, page: usize, pages: usize) {
    let label = format!("Page {page} of {pages}");
    right_text(ops, RIGHT, 13.0, SMALL, &label, 0.55);
    text(
        ops,
        LEFT,
        13.0,
        SMALL,
        "GeoPoint · local-only KMZ area export",
        false,
        0.55,
    );
}

/// Break text into lines no longer than `limit` characters, on word boundaries.
///
/// Nothing in `printpdf` measures text, so this is character-based and stated
/// as such. A word longer than the limit is cut rather than allowed to leave
/// its column.
pub(crate) fn wrap(value: &str, limit: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    for word in value.split_whitespace() {
        let mut word = word.to_string();
        while word.chars().count() > limit {
            let head: String = word.chars().take(limit).collect();
            if !current.is_empty() {
                lines.push(std::mem::take(&mut current));
            }
            lines.push(head);
            word = word.chars().skip(limit).collect();
        }
        if word.is_empty() {
            continue;
        }
        let needed =
            current.chars().count() + usize::from(!current.is_empty()) + word.chars().count();
        if needed <= limit {
            if !current.is_empty() {
                current.push(' ');
            }
            current.push_str(&word);
        } else {
            if !current.is_empty() {
                lines.push(std::mem::take(&mut current));
            }
            current = word;
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// At most [`MAX_NAME_LINES`] lines, with the tail replaced by an ellipsis.
fn name_lines(value: &str) -> Vec<String> {
    let mut lines = wrap(value, NAME_LIMIT);
    if lines.len() > MAX_NAME_LINES {
        lines.truncate(MAX_NAME_LINES);
        if let Some(last) = lines.last_mut() {
            if last.chars().count() >= NAME_LIMIT {
                last.pop();
            }
            last.push('…');
        }
    }
    lines
}

/// Thousands-grouped fixed-point number: `1,234,567.89`.
pub(crate) fn number(value: f64, decimals: usize) -> String {
    let text = format!("{value:.decimals$}");
    let (integer, fraction) = match text.split_once('.') {
        Some((i, f)) => (i.to_string(), Some(f.to_string())),
        None => (text, None),
    };
    let mut grouped = String::new();
    for (i, ch) in integer.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    let integer: String = grouped.chars().rev().collect();
    match fraction {
        Some(f) => format!("{integer}.{f}"),
        None => integer,
    }
}

impl Library {
    /// Write the area's selection as a printable PDF report.
    pub fn export_area_pdf(
        &self,
        dataset_id: i64,
        area: &crate::area::Area,
        output: &Path,
    ) -> Result<PdfReport, LibraryError> {
        let never = AtomicBool::new(false);
        self.export_area_pdf_with(dataset_id, area, output, &never, &mut |_| {})
    }

    /// Select and write the PDF report, honouring cancellation.
    pub fn export_area_pdf_with(
        &self,
        dataset_id: i64,
        area: &crate::area::Area,
        output: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(ExportProgress),
    ) -> Result<PdfReport, LibraryError> {
        check_cancel(cancel)?;
        progress(ExportProgress {
            phase: ExportPhase::Selecting,
            done: 0,
            total: 0,
        });
        let selection = self.prepare_export(dataset_id, area)?;
        self.export_selection_pdf_with(&selection, output, cancel, progress)
    }

    /// Write an already-measured selection as a printable PDF report.
    pub fn export_selection_pdf(
        &self,
        selection: &ExportSelection,
        output: &Path,
    ) -> Result<PdfReport, LibraryError> {
        let never = AtomicBool::new(false);
        self.export_selection_pdf_with(selection, output, &never, &mut |_| {})
    }

    /// Write the PDF report, stopping when asked.
    pub fn export_selection_pdf_with(
        &self,
        selection: &ExportSelection,
        output: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(ExportProgress),
    ) -> Result<PdfReport, LibraryError> {
        check_cancel(cancel)?;
        let rows = self.store().report_rows(&selection.feature_ids)?;
        let total = rows.len();
        let unsupported = self.store().unsupported(selection.dataset_id)?;
        let written = utc_stamp();

        let mut pages: Vec<Vec<Op>> = Vec::new();
        let mut ops: Vec<Op> = Vec::new();
        let mut y = TOP;

        masthead(&mut ops, &selection.dataset_name, &written, &mut y);
        selection_block(&mut ops, selection, &written, &mut y);
        measurements_block(&mut ops, selection, &mut y);

        y -= 2.0;
        table_header(&mut ops, y);
        y -= TABLE_HEADER;

        for (i, row) in rows.iter().enumerate() {
            if i % 256 == 0 {
                check_cancel(cancel)?;
                progress(ExportProgress {
                    phase: ExportPhase::Writing,
                    done: i,
                    total,
                });
            }
            let name = name_lines(&row.name.clone().unwrap_or_else(|| "(no name)".to_string()));
            let height = row_height(name.len());
            if y - height < BOTTOM {
                pages.push(std::mem::take(&mut ops));
                y = continuation(&mut ops, &selection.dataset_name);
            }
            y = draw_row(&mut ops, row, &name, y);
        }
        if rows.is_empty() {
            text(
                &mut ops,
                NAME_X + 1.0,
                y - 4.0,
                BODY,
                "No features in this selection.",
                false,
                0.45,
            );
            y -= 8.0;
        }

        let items = notes(selection, &unsupported);
        if y - notes_height(&items) < BOTTOM {
            pages.push(std::mem::take(&mut ops));
            y = continuation(&mut ops, &selection.dataset_name);
        }
        y -= 7.0;
        notes_block(&mut ops, &items, &mut y);
        pages.push(ops);

        let page_count = pages.len();
        for (i, page) in pages.iter_mut().enumerate() {
            footer(page, i + 1, page_count);
        }

        check_cancel(cancel)?;
        progress(ExportProgress {
            phase: ExportPhase::Writing,
            done: total,
            total,
        });

        let mut doc = PdfDocument::new("GeoPoint area report");
        let built: Vec<PdfPage> = pages
            .into_iter()
            .map(|ops| PdfPage::new(Mm(PAGE_W), Mm(PAGE_H), ops))
            .collect();
        let bytes = doc
            .with_pages(built)
            .save(&PdfSaveOptions::default(), &mut Vec::new());
        write_atomic(output, &bytes)?;

        Ok(PdfReport {
            output: output.to_path_buf(),
            pages: page_count,
            features: rows.len(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapping_breaks_on_spaces_and_never_exceeds_the_limit() {
        let lines = wrap("the northern gathering line isolation valve", 20);
        assert_eq!(
            lines,
            vec![
                "the northern".to_string(),
                "gathering line".to_string(),
                "isolation valve".to_string()
            ]
        );
        assert!(lines.iter().all(|l| l.chars().count() <= 20));
    }

    #[test]
    fn a_word_longer_than_the_limit_is_cut_rather_than_overrunning() {
        let lines = wrap("antidisestablishmentarianism", 10);
        assert!(lines.iter().all(|l| l.chars().count() <= 10));
        assert_eq!(lines.concat(), "antidisestablishmentarianism");
    }

    #[test]
    fn a_long_name_stops_after_three_lines() {
        let name = "a ".repeat(120);
        let lines = name_lines(&name);
        assert_eq!(lines.len(), MAX_NAME_LINES);
        assert!(lines.last().unwrap().ends_with('…'));
    }

    #[test]
    fn empty_text_still_gets_one_line() {
        assert_eq!(wrap("", 10), vec![String::new()]);
    }

    #[test]
    fn numbers_are_grouped_and_fixed_point() {
        assert_eq!(number(1_234_567.891, 2), "1,234,567.89");
        assert_eq!(number(999.0, 0), "999");
        assert_eq!(number(0.0, 2), "0.00");
        assert_eq!(number(1_000.0, 1), "1,000.0");
    }
}
