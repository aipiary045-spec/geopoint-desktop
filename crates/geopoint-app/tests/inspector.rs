//! The inspector: one placemark, everything GeoPoint knows about it.

mod common;

use geopoint_app::{Library, LibraryError};
use geopoint_core::store::StoreError;

const KML: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
  <Document>
    <name>Inspector</name>
    <Folder><name>Yard</name>
      <Placemark id="shed">
        <name>Shed A</name>
        <description><![CDATA[<b>Tin</b> roof &amp; a door]]></description>
        <TimeStamp><when>2024-01-01T00:00:00Z</when></TimeStamp>
        <styleUrl>#s</styleUrl>
        <ExtendedData>
          <Data name="height"><value>3.2</value></Data>
          <Data name="owner"><value>Ann</value></Data>
        </ExtendedData>
        <Polygon><outerBoundaryIs><LinearRing><coordinates>
          0,0 0,0.01 0.01,0.01 0.01,0 0,0
        </coordinates></LinearRing></outerBoundaryIs></Polygon>
      </Placemark>
    </Folder>
  </Document>
</kml>
"##;

fn import(kml: &str) -> (tempfile::TempDir, Library, i64) {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("input.kmz");
    common::make_kmz(&src, kml);
    let root = dir.path().join("library");
    let mut lib = Library::open(&root).unwrap();
    let summary = lib.import(&src, Some("Inspector")).unwrap();
    let id = first_feature_id(&lib, summary.dataset_id);
    (dir, lib, id)
}

fn first_feature_id(lib: &Library, dataset_id: i64) -> i64 {
    let ids = lib.store().feature_ids(dataset_id).unwrap();
    *ids.first().expect("fixture has a feature")
}

#[test]
fn a_click_returns_the_whole_record() {
    let (_dir, lib, id) = import(KML);
    let detail = lib.feature_detail(id).unwrap();

    assert_eq!(detail.name.as_deref(), Some("Shed A"));
    assert_eq!(detail.source_id.as_deref(), Some("shed"));
    assert_eq!(detail.folder_path.as_deref(), Some("Yard"));
    assert!(
        detail
            .description
            .as_deref()
            .unwrap_or_default()
            .contains("Tin"),
        "description should survive CDATA unwrapping: {:?}",
        detail.description
    );
    assert!(
        detail
            .geom_type
            .as_deref()
            .unwrap_or_default()
            .to_lowercase()
            .contains("polygon"),
        "geometry type was {:?}",
        detail.geom_type
    );
    assert!(
        detail
            .time_begin
            .as_deref()
            .unwrap_or_default()
            .contains("2024"),
        "timestamp was {:?}",
        detail.time_begin
    );

    // ExtendedData, ordered by key so the panel is stable.
    assert_eq!(
        detail.attributes,
        vec![
            ("height".to_string(), "3.2".to_string()),
            ("owner".to_string(), "Ann".to_string()),
        ]
    );

    // Measured at import: a 0.01° square at the equator is about 1.23 km².
    assert!(
        detail.area_m2 > 1_200_000.0 && detail.area_m2 < 1_260_000.0,
        "area was {}",
        detail.area_m2
    );
    assert!(detail.centroid.is_some());
    assert!(detail.bbox.is_some());

    let xml = detail.raw_xml.expect("markup is stored");
    assert!(xml.contains("<Placemark"));
    assert!(!detail.raw_xml_truncated);
}

#[test]
fn huge_markup_is_capped_instead_of_sent_whole() {
    let filler = "x".repeat(30_000);
    let kml = format!(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2"><Document><name>Big</name>
  <Placemark><name>Huge</name><description>{filler}</description>
    <Point><coordinates>0,0</coordinates></Point></Placemark>
</Document></kml>"##
    );
    let (_dir, lib, id) = import(&kml);
    let detail = lib.feature_detail(id).unwrap();

    assert!(detail.raw_xml_truncated, "30 KB of markup should be capped");
    let xml = detail.raw_xml.unwrap();
    assert_eq!(
        xml.len(),
        geopoint_core::store::DETAIL_XML_LIMIT as usize,
        "the cap is applied in SQL, not after transfer"
    );
    // The full description is still reported, because the column is separate.
    assert_eq!(
        detail.description.as_deref().map(str::len),
        Some(30_000),
        "capping the markup must not truncate the description"
    );
}

#[test]
fn a_feature_that_is_not_there_says_so() {
    let (_dir, lib, _id) = import(KML);
    let err = lib.feature_detail(9_999_999).unwrap_err();
    assert!(
        matches!(
            err,
            LibraryError::Store(StoreError::FeatureMissing(9_999_999))
        ),
        "unexpected error: {err}"
    );
    assert!(err.to_string().contains("does not exist"));
}

#[test]
fn the_stored_markup_is_the_source_markup() {
    // What the inspector shows has to be what export would write, otherwise a
    // user inspecting a feature is reading a summary of it.
    let (_dir, lib, id) = import(KML);
    let detail = lib.feature_detail(id).unwrap();
    let raw = lib.store().feature_raw_xml(id).unwrap().unwrap();
    assert_eq!(detail.raw_xml.as_deref(), Some(raw.as_str()));
}
