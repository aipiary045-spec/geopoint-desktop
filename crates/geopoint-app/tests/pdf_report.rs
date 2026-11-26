//! The PDF report, read back with a PDF parser: pages, text, wrapping and the
//! notes, rather than trusting that a file was written.

mod common;

use geopoint_app::area::Area;
use geopoint_app::pdf::PdfReport;
use geopoint_app::Library;
use geopoint_core::search::Circle;
use lopdf::Document;

/// Features in the report fixture: enough to need several pages.
const FEATURES: usize = 60;

/// Every feature name is long enough to wrap at the report's 44-character limit.
fn kml() -> String {
    let mut text = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <kml xmlns=\"http://www.opengis.net/kml/2.2\"><Document><name>Field</name>\
         <Folder><name>Lines</name>",
    );
    for i in 0..FEATURES {
        let lon = (i % 10) as f64 * 0.001;
        let lat = (i / 10) as f64 * 0.001;
        text.push_str(&format!(
            "<Placemark><name>Feature {i}: northern gathering line isolation valve and access track</name>\
             <description>Valve {i} on the gathering line.</description>\
             <ExtendedData><Data name=\"ref\"><value>{i}</value></Data></ExtendedData>\
             <Point><coordinates>{lon:.4},{lat:.4},0</coordinates></Point></Placemark>"
        ));
    }
    text.push_str(
        "</Folder>\
         <Placemark><name>Far field</name><Point><coordinates>5,5,0</coordinates></Point></Placemark>\
         <Placemark><name>Note only</name><description>No geometry.</description></Placemark>\
         </Document></kml>",
    );
    text
}

fn library() -> (tempfile::TempDir, Library, i64) {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("field.kml");
    std::fs::write(&src, kml()).unwrap();
    let root = dir.path().join("library");
    let mut lib = Library::open(&root).unwrap();
    let imported = lib.import(&src, Some("Field")).unwrap();
    (dir, lib, imported.dataset_id)
}

fn circle() -> Area {
    Area::Circle(Circle {
        lon: 0.0025,
        lat: 0.0025,
        radius_m: 2_000.0,
    })
}

fn empty_circle() -> Area {
    Area::Circle(Circle {
        lon: 20.0,
        lat: 20.0,
        radius_m: 100.0,
    })
}

/// The strings a page actually shows.
///
/// `printpdf` writes plain text as a literal `(...)` string but switches to a
/// hex string when the text contains a parenthesis, a superscript or a middle
/// dot, so a reader has to decode both forms. Literal escapes are undone and hex
/// bytes are read as Latin-1, which is what the built-in fonts use.
fn shown_text(page: &str) -> String {
    let mut out = String::new();
    for line in page.lines() {
        let Some(operand) = line.trim_end().strip_suffix(" Tj") else {
            continue;
        };
        let operand = operand.trim();
        if let Some(inner) = operand.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
            let mut chars = inner.chars();
            while let Some(c) = chars.next() {
                if c == '\\' {
                    if let Some(escaped) = chars.next() {
                        out.push(escaped);
                    }
                } else {
                    out.push(c);
                }
            }
        } else if let Some(inner) = operand.strip_prefix('<').and_then(|s| s.strip_suffix('>')) {
            for pair in inner.as_bytes().chunks(2) {
                if let Ok(text) = std::str::from_utf8(pair) {
                    if let Ok(byte) = u8::from_str_radix(text, 16) {
                        out.push(byte as char);
                    }
                }
            }
        }
        out.push('\n');
    }
    out
}

/// The visible text of every page, in order.
fn pages_text(doc: &Document) -> Vec<String> {
    doc.get_pages()
        .values()
        .map(|id| shown_text(&String::from_utf8_lossy(&doc.get_page_content(*id))))
        .collect()
}

#[test]
fn the_report_has_selection_parameters_measurements_and_every_feature() {
    let (dir, lib, dataset) = library();
    let selection = lib.prepare_export(dataset, &circle()).unwrap();
    assert_eq!(selection.features(), FEATURES);
    let out = dir.path().join("report.pdf");
    let report: PdfReport = lib.export_selection_pdf(&selection, &out).unwrap();

    assert_eq!(report.features, FEATURES);
    assert!(report.pages >= 3, "60 features must break across pages");
    assert!(out.is_file());
    assert!(!out.with_extension("part").exists(), "atomic write");

    let bytes = std::fs::read(&out).unwrap();
    assert!(bytes.starts_with(b"%PDF-"));
    let doc = Document::load_mem(&bytes).unwrap();
    let pages = pages_text(&doc);
    assert_eq!(pages.len(), report.pages);
    let all = pages.join("\n");

    // Masthead and the two summary blocks.
    assert!(all.contains("GeoPoint area report"));
    assert!(all.contains("Selection"));
    assert!(all.contains("Measurements"));
    assert!(all.contains("Field"));
    assert!(all.contains("Whole features"));
    assert!(all.contains("within 2000 m"), "the area is stated");
    assert!(all.contains("Polygon area"));
    assert!(all.contains("m²"));

    // Names wrap at the column instead of running into the type or number.
    assert!(all.contains("Feature 0: northern gathering line"));
    assert!(all.contains("isolation valve and access track"));

    // Every row was written, and the table really broke: the last feature is
    // not on the first page.
    for i in 0..FEATURES {
        assert!(
            all.contains(&format!("Feature {i}:")),
            "feature {i} is missing from the report"
        );
    }
    assert!(!pages[0].contains("Feature 59:"));
    assert!(pages.last().unwrap().contains("Feature 59:"));
    assert!(!pages[0].contains("Far field"), "outside features stay out");

    // Fidelity notes follow the table.
    assert!(all.contains("What this report leaves out"));
    assert!(all.contains("Left out"));
    assert!(all.contains("have no location"));
    // Prose in the notes wraps, so compare with the line breaks collapsed.
    let prose = all.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(prose.contains("not a geodetic result"));

    // Page numbers are correct on every page, including the last.
    for (i, page) in pages.iter().enumerate() {
        assert!(
            page.contains(&format!("Page {} of {}", i + 1, pages.len())),
            "page {} is not numbered",
            i + 1
        );
    }
}

#[test]
fn an_empty_selection_is_one_page_that_says_so() {
    let (dir, lib, dataset) = library();
    let selection = lib.prepare_export(dataset, &empty_circle()).unwrap();
    let out = dir.path().join("empty.pdf");
    let report = lib.export_selection_pdf(&selection, &out).unwrap();

    assert_eq!(report.features, 0);
    assert_eq!(report.pages, 1);
    let bytes = std::fs::read(&out).unwrap();
    let doc = Document::load_mem(&bytes).unwrap();
    let pages = pages_text(&doc);
    assert_eq!(pages.len(), 1);
    assert!(pages[0].contains("No features in this selection."));
    // The notes still say what is missing from the dataset, because an empty
    // area is a fact about the selection, not about the file.
    assert!(pages[0].contains("have no location"));
    assert!(pages[0].contains("Page 1 of 1"));
}

#[test]
fn the_area_entry_point_writes_the_same_report() {
    let (dir, lib, dataset) = library();
    let out = dir.path().join("report.pdf");
    let report = lib.export_area_pdf(dataset, &circle(), &out).unwrap();
    assert_eq!(report.features, FEATURES);
    assert!(report.pages >= 3);
    let doc = Document::load_mem(&std::fs::read(&out).unwrap()).unwrap();
    assert_eq!(doc.get_pages().len(), report.pages);
}

#[test]
fn the_selection_totals_are_the_numbers_printed() {
    let (dir, lib, dataset) = library();
    let selection = lib.prepare_export(dataset, &circle()).unwrap();
    let out = dir.path().join("report.pdf");
    lib.export_selection_pdf(&selection, &out).unwrap();
    let doc = Document::load_mem(&std::fs::read(&out).unwrap()).unwrap();
    let all = pages_text(&doc).join("\n");

    // The fixture is points, so the printed area and road are exactly zero and
    // the counts are the object's counts.
    assert_eq!(selection.totals.area_m2, 0.0);
    assert_eq!(selection.totals.length_m, 0.0);
    assert!(all.contains("0.00"));
    assert!(all.contains("0.0"));
    assert!(all.contains("Measurements"));
    assert!(all.contains(&FEATURES.to_string()), "feature count");
}
