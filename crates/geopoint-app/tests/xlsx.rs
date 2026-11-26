//! The workbook is read back with a real spreadsheet reader: the sheets, typed
//! cells and numbers a person would see, not a guess at the ZIP contents.

mod common;

use std::path::Path;

use calamine::{open_workbook, Data, Range, Reader, Xlsx};
use geopoint_app::area::Area;
use geopoint_app::selection::ExportSelection;
use geopoint_app::xlsx::SHEETS;
use geopoint_app::Library;
use geopoint_core::search::Circle;

const KML: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
  <Document>
    <name>Field</name>
    <Folder><name>Parcels</name>
      <Placemark><name>Square parcel</name>
        <description>A fenced parcel.</description>
        <ExtendedData>
          <Data name="owner"><value>Ann</value></Data>
          <Data name="height"><value>3.2</value></Data>
        </ExtendedData>
        <Polygon><outerBoundaryIs><LinearRing><coordinates>
          0,0 0.01,0 0.01,0.01 0,0.01 0,0
        </coordinates></LinearRing></outerBoundaryIs></Polygon>
      </Placemark>
      <Placemark><name>Access road</name>
        <LineString><coordinates>0,0 0.01,0</coordinates></LineString>
      </Placemark>
      <Placemark><name>Gate</name><Point><coordinates>0.005,0.005,0</coordinates></Point></Placemark>
      <Placemark><Point><coordinates>0.002,0.002,0</coordinates></Point></Placemark>
      <Placemark><name>Far parcel</name>
        <Polygon><outerBoundaryIs><LinearRing><coordinates>
          5,5 5.01,5 5.01,5.01 5,5.01 5,5
        </coordinates></LinearRing></outerBoundaryIs></Polygon>
      </Placemark>
      <Placemark><name>Note only</name>
        <description>No geometry, so no area can select it.</description>
      </Placemark>
    </Folder>
  </Document>
</kml>
"##;

fn library() -> (tempfile::TempDir, Library, i64) {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("input.kmz");
    common::make_kmz(&src, KML);
    let root = dir.path().join("library");
    let mut lib = Library::open(&root).unwrap();
    let imported = lib.import(&src, Some("Field")).unwrap();
    (dir, lib, imported.dataset_id)
}

fn circle() -> Area {
    Area::Circle(Circle {
        lon: 0.005,
        lat: 0.005,
        radius_m: 2_000.0,
    })
}

fn book(path: &Path) -> Xlsx<std::io::BufReader<std::fs::File>> {
    open_workbook(path).unwrap()
}

fn text(range: &Range<Data>, row: usize, col: usize) -> String {
    match range.get((row, col)) {
        Some(Data::String(s)) => s.clone(),
        other => panic!("expected text at ({row}, {col}), found {other:?}"),
    }
}

fn number(range: &Range<Data>, row: usize, col: usize) -> f64 {
    match range.get((row, col)) {
        Some(Data::Float(f)) => *f,
        Some(Data::Int(i)) => *i as f64,
        other => panic!("expected a number at ({row}, {col}), found {other:?}"),
    }
}

/// Row whose first cell is exactly `label`.
fn row_of(range: &Range<Data>, label: &str) -> usize {
    for row in 0..range.get_size().0 {
        if let Some(Data::String(s)) = range.get((row, 0)) {
            if s == label {
                return row;
            }
        }
    }
    panic!("no row labelled {label:?}");
}

#[test]
fn the_workbook_holds_the_selection_and_its_measurements() {
    let (dir, lib, dataset) = library();
    let selection: ExportSelection = lib.prepare_export(dataset, &circle()).unwrap();
    let out = dir.path().join("area.xlsx");
    let report = lib.export_selection_xlsx(&selection, &out).unwrap();

    assert_eq!(report.features, 4);
    assert_eq!(report.attributes, 2, "owner and height on the parcel");
    assert_eq!(report.folders, 1);
    assert_eq!(report.sheets, SHEETS.to_vec());
    assert!(out.is_file());
    assert!(
        !out.with_extension("part").exists(),
        "the atomic write must leave no partial file"
    );

    let mut workbook = book(&out);
    assert_eq!(workbook.sheet_names(), SHEETS);

    let features = workbook.worksheet_range(SHEETS[0]).unwrap();
    assert_eq!(features.get_size(), (5, 8), "header plus four features");
    assert_eq!(text(&features, 0, 0), "Name");
    assert_eq!(text(&features, 0, 5), "Area (m²)");
    assert_eq!(text(&features, 0, 7), "Description");
    let parcel = row_of(&features, "Square parcel");
    assert_eq!(text(&features, parcel, 1), "Parcels");
    assert_eq!(text(&features, parcel, 2), "Polygon");
    assert!(
        number(&features, parcel, 5) > 1_000_000.0,
        "the parcel is about 1.2 km²"
    );
    assert_eq!(text(&features, parcel, 7), "A fenced parcel.");
    // The unnamed point is a row with an empty name, not a dropped feature.
    assert_eq!(features.get_size().0 - 1, selection.features());

    let attributes = workbook.worksheet_range(SHEETS[1]).unwrap();
    assert_eq!(attributes.get_size(), (3, 4), "header plus two pairs");
    assert_eq!(text(&attributes, 1, 2), "height");
    assert_eq!(text(&attributes, 1, 3), "3.2");
    assert_eq!(text(&attributes, 2, 2), "owner");
    assert_eq!(text(&attributes, 2, 3), "Ann");

    let folders = workbook.worksheet_range(SHEETS[2]).unwrap();
    assert_eq!(text(&folders, 1, 0), "Parcels");
    assert_eq!(number(&folders, 1, 1), 4.0);

    let selection_sheet = workbook.worksheet_range(SHEETS[3]).unwrap();
    assert_eq!(
        text(&selection_sheet, row_of(&selection_sheet, "Dataset"), 1),
        "Field"
    );
    assert_eq!(
        number(
            &selection_sheet,
            row_of(&selection_sheet, "Features selected"),
            1
        ),
        selection.features() as f64
    );
    assert_eq!(
        number(
            &selection_sheet,
            row_of(&selection_sheet, "Left out (no location)"),
            1
        ),
        1.0
    );
    assert!(
        text(&selection_sheet, row_of(&selection_sheet, "Area"), 1).contains("within"),
        "a radius selection states its centre and radius"
    );

    let measurements = workbook.worksheet_range(SHEETS[4]).unwrap();
    let area_row = row_of(&measurements, "Polygon area (holes subtracted)");
    assert!((number(&measurements, area_row, 1) - selection.totals.area_m2).abs() < 1e-6);
    assert_eq!(text(&measurements, area_row, 2), "m²");
    let length_row = row_of(&measurements, "Line length");
    assert!((number(&measurements, length_row, 1) - selection.totals.length_m).abs() < 1e-6);
    assert_eq!(text(&measurements, length_row, 2), "m");

    let notes = workbook.worksheet_range(SHEETS[5]).unwrap();
    let left_out = row_of(&notes, "Left out");
    assert!(text(&notes, left_out, 1).contains("1 feature(s)"));
    assert_eq!(
        text(&notes, row_of(&notes, "Preserved but not modelled"), 1),
        "Nothing: every element in the imported file was modelled."
    );
}

#[test]
fn an_empty_selection_is_still_a_valid_workbook() {
    let (dir, lib, dataset) = library();
    let selection = lib
        .prepare_export(
            dataset,
            &Area::Circle(Circle {
                lon: 20.0,
                lat: 20.0,
                radius_m: 100.0,
            }),
        )
        .unwrap();
    let out = dir.path().join("empty.xlsx");
    let report = lib.export_selection_xlsx(&selection, &out).unwrap();
    assert_eq!(report.features, 0);
    assert_eq!(report.attributes, 0);

    let mut workbook = book(&out);
    let features = workbook.worksheet_range(SHEETS[0]).unwrap();
    assert_eq!(features.get_size(), (1, 8), "the header and nothing else");
    let measurements = workbook.worksheet_range(SHEETS[4]).unwrap();
    assert_eq!(
        number(
            &measurements,
            row_of(&measurements, "Polygon area (holes subtracted)"),
            1
        ),
        0.0
    );
}

#[test]
fn the_area_entry_point_writes_the_same_workbook() {
    let (dir, lib, dataset) = library();
    let out = dir.path().join("area.xlsx");
    let report = lib.export_area_xlsx(dataset, &circle(), &out).unwrap();
    assert_eq!(report.features, 4);
    assert_eq!(report.attributes, 2);
    let workbook = book(&out);
    assert_eq!(workbook.sheet_names(), SHEETS);
}
