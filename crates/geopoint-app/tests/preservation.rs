//! What an area export must keep: not just points, but every path, polygon,
//! track and attribute the source held for the selected ground.
//!
//! The business case is handing a chunk of a company's KMZ to another company,
//! so a technician never has to carry the whole field. A lost pipeline route or
//! a stripped attribute is the failure that matters, not a lost icon. These
//! tests compare the exported placemark markup with the source index byte for
//! byte, then re-import the file and compare again.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use geopoint_app::area::{Area, ExportMode};
use geopoint_app::Library;
use geopoint_core::search::Circle;
use geopoint_core::store::MapGeometry;

const KML: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2" xmlns:gx="http://www.google.com/kml/ext/2.2">
  <Document>
    <name>North Field</name>
    <Style id="route"><LineStyle><color>ff0000ff</color><width>4</width></LineStyle></Style>
    <Style id="well"><IconStyle><Icon><href>files/well.png</href></Icon></IconStyle></Style>
    <Schema id="assets" name="Assets"><SimpleField name="AssetId" type="string"/></Schema>
    <ScreenOverlay id="legend"><name>Legend</name>
      <Icon><href>files/legend.png</href></Icon>
      <overlayXY x="0" y="0" xunits="fraction" yunits="fraction"/>
      <screenXY x="10" y="10" xunits="pixels" yunits="pixels"/>
    </ScreenOverlay>
    <Folder><name>North Field</name><description>issued by operations</description>
      <Folder><name>Pipelines</name>
        <Placemark id="route-cross"><name>Export line PL-001</name>
          <styleUrl>#route</styleUrl>
          <ExtendedData><SchemaData schemaUrl="#assets">
            <SimpleData name="AssetId">PL-001</SimpleData>
          </SchemaData></ExtendedData>
          <LineString><tessellate>1</tessellate><altitudeMode>absolute</altitudeMode>
            <coordinates>-1.05,53.0,10 -1.0,53.0,11 -0.95,53.0,12</coordinates>
          </LineString>
        </Placemark>
        <Placemark id="multi"><name>Gathering lines</name>
          <MultiGeometry>
            <LineString><coordinates>-1.0,53.005,0 -1.0,52.995,0</coordinates></LineString>
            <LineString><coordinates>-1.002,53.0,0 -0.998,53.002,0</coordinates></LineString>
          </MultiGeometry>
        </Placemark>
        <Placemark id="track"><name>Survey track</name>
          <gx:Track>
            <when>2026-01-01T09:00:00Z</when><gx:coord>-1.01 53.0 5</gx:coord>
            <when>2026-01-01T09:05:00Z</when><gx:coord>-0.99 53.0 6</gx:coord>
          </gx:Track>
        </Placemark>
      </Folder>
      <Folder><name>Leases</name>
        <Placemark id="lease"><name>Lease boundary</name>
          <Polygon>
            <outerBoundaryIs><LinearRing><coordinates>-1.02,52.98,0 -0.98,52.98,0 -0.98,53.02,0 -1.02,53.02,0 -1.02,52.98,0</coordinates></LinearRing></outerBoundaryIs>
            <innerBoundaryIs><LinearRing><coordinates>-1.015,52.99,0 -1.005,52.99,0 -1.005,53.0,0 -1.015,53.0,0 -1.015,52.99,0</coordinates></LinearRing></innerBoundaryIs>
          </Polygon>
        </Placemark>
      </Folder>
      <Folder><name>Wells</name>
        <Placemark id="well"><name>Wellhead 7</name><styleUrl>#well</styleUrl>
          <Point><coordinates>-1.0,53.0,120</coordinates></Point>
        </Placemark>
      </Folder>
      <Placemark id="notes"><name>Permit notes</name>
        <description>No geometry: a filing note</description>
        <ExtendedData><Data name="Permit"><value>P-17</value></Data></ExtendedData>
      </Placemark>
      <Placemark id="far"><name>Far pad</name>
        <Point><coordinates>5.0,5.0,0</coordinates></Point>
      </Placemark>
    </Folder>
  </Document>
</kml>
"##;

const RESOURCES: &[(&str, &[u8])] = &[
    ("files/well.png", b"\x89PNG\r\n\x1a\nwell"),
    ("files/legend.png", b"\x89PNG\r\n\x1a\nlegend"),
];

fn make_kmz(path: &Path) {
    write_kmz(path, KML);
}

fn write_kmz(path: &Path, kml: &str) {
    let mut zw = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let opts = zip::write::SimpleFileOptions::default();
    zw.start_file("doc.kml", opts).unwrap();
    zw.write_all(kml.as_bytes()).unwrap();
    for (name, bytes) in RESOURCES {
        zw.start_file(*name, opts).unwrap();
        zw.write_all(bytes).unwrap();
    }
    zw.finish().unwrap();
}

fn read_kml(path: &Path) -> String {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let name = (0..zip.len())
        .map(|i| zip.by_index(i).unwrap().name().to_string())
        .find(|n| n.ends_with(".kml"))
        .unwrap();
    let mut kml = String::new();
    std::io::Read::read_to_string(&mut zip.by_name(&name).unwrap(), &mut kml).unwrap();
    kml
}

fn has_entry(path: &Path, wanted: &str) -> bool {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    (0..zip.len()).any(|i| zip.by_index(i).unwrap().name() == wanted)
}

/// Stored placemark markup by name: the source of truth an export must copy.
fn markup_by_name(lib: &Library, dataset: i64) -> BTreeMap<String, String> {
    lib.store()
        .export_features(dataset, None)
        .unwrap()
        .into_iter()
        .filter_map(|f| f.raw_xml.map(|xml| (f.name.unwrap_or_default(), xml)))
        .collect()
}

fn near_center() -> Circle {
    Circle {
        lon: -1.0,
        lat: 53.0,
        radius_m: 3000.0,
    }
}

#[test]
fn an_area_export_keeps_paths_polygons_tracks_and_attributes() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("north-field.kmz");
    make_kmz(&src);
    let root = dir.path().join("library");
    let mut lib = Library::open(&root).unwrap();
    let imported = lib.import(&src, Some("North Field")).unwrap();

    let out = root.join("exports").join("chunk.kmz");
    let result = lib
        .export_area(
            imported.dataset_id,
            &Area::Circle(near_center()),
            ExportMode::WholeFeatures,
            &out,
            Some("GeoPoint chunk".into()),
        )
        .unwrap();

    // Two routes, a multi-line, a track, the lease and the well; not the far
    // pad and not the note that has no location to select by.
    assert_eq!(result.selected, 5, "{:?}", result.summary.warnings);
    assert_eq!(result.summary.features, 5);
    assert!(
        result.summary.validation_ok,
        "{:?}",
        result.summary.mismatches
    );

    let kml = read_kml(&out);

    // A route that crosses the chunk with both endpoints outside it is part of
    // the chunk: pipeline routes are selected by intersection, not containment.
    assert!(
        kml.contains("-1.05,53.0,10 -1.0,53.0,11 -0.95,53.0,12"),
        "crossing route coordinates lost or re-rounded"
    );
    // Both legs of a MultiGeometry, in their original structure.
    assert!(
        kml.contains("-1.0,53.005,0 -1.0,52.995,0")
            && kml.contains("-1.002,53.0,0 -0.998,53.002,0"),
        "a multi-line leg was lost"
    );
    assert!(
        kml.contains("<MultiGeometry>"),
        "multi-LineString wrapper lost"
    );
    // The track's own coordinate form and its altitude.
    assert!(
        kml.contains("<gx:coord>-1.01 53.0 5</gx:coord>"),
        "track position lost"
    );
    // Polygon outline and its inner ring, with altitude and precision intact.
    assert!(kml.contains("-1.02,52.98,0 -0.98,52.98,0 -0.98,53.02,0 -1.02,53.02,0 -1.02,52.98,0"));
    assert!(
        kml.contains("-1.015,52.99,0 -1.005,52.99,0 -1.005,53.0,0 -1.015,53.0,0 -1.015,52.99,0"),
        "inner ring lost"
    );
    // Attributes, styles and schema definitions.
    assert!(
        kml.contains(r#"<SimpleData name="AssetId">PL-001</SimpleData>"#),
        "SchemaData attribute lost"
    );
    assert!(kml.contains(r#"<Schema id="assets""#), "schema lost");
    assert!(kml.contains(r#"<Style id="route">"#), "line style lost");
    // Folder structure and folder metadata.
    assert!(kml.contains("<name>Pipelines</name>"));
    assert!(kml.contains("<name>Leases</name>"));
    assert!(kml.contains("<description>issued by operations</description>"));
    // Resources an icon or overlay points at travel with the chunk.
    assert!(has_entry(&out, "files/well.png"), "icon lost");
    assert!(has_entry(&out, "files/legend.png"), "overlay image lost");
    assert!(kml.contains("<ScreenOverlay id=\"legend\">"));

    // Nothing from outside the area.
    assert!(
        !kml.contains("Far pad"),
        "feature outside the area leaked in"
    );
    assert!(!kml.contains("5.0,5.0,0"), "outside coordinates leaked in");

    // The note has no location, so an area cannot place it: that must be said
    // out loud rather than quietly dropping it.
    assert!(
        result
            .summary
            .warnings
            .iter()
            .any(|w| w.contains("1 feature(s) have no location")),
        "{:?}",
        result.summary.warnings
    );
    assert!(!kml.contains("Permit notes"), "unselectable note leaked in");

    // Measurement on the exported file counts every path and the land.
    assert_eq!(result.summary.totals.polygons, 1);
    assert_eq!(result.summary.totals.points, 1);
    assert!(
        result.summary.totals.lines >= 3,
        "paths measured: {:?}",
        result.summary.totals
    );
    assert!(result.summary.totals.length_m > 6_000.0);
    assert!(result.summary.totals.area_m2 > 0.0);
}

#[test]
fn the_exported_placemark_markup_is_identical_to_the_source() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("north-field.kmz");
    make_kmz(&src);
    let root = dir.path().join("library");
    let mut lib = Library::open(&root).unwrap();
    let imported = lib.import(&src, Some("North Field")).unwrap();

    let out = root.join("exports").join("chunk.kmz");
    lib.export_area(
        imported.dataset_id,
        &Area::Circle(near_center()),
        ExportMode::WholeFeatures,
        &out,
        None,
    )
    .unwrap();

    // Re-import the chunk through the same reader and compare each placemark
    // with the markup captured from the original import: byte for byte.
    let check_root = dir.path().join("check");
    let mut check = Library::open(&check_root).unwrap();
    let reimported = check.import(&out, Some("chunk")).unwrap();

    let source = markup_by_name(&lib, imported.dataset_id);
    let exported = markup_by_name(&check, reimported.dataset_id);
    for name in [
        "Export line PL-001",
        "Gathering lines",
        "Survey track",
        "Lease boundary",
        "Wellhead 7",
    ] {
        let want = source.get(name).unwrap_or_else(|| panic!("{name} missing"));
        let got = exported
            .get(name)
            .unwrap_or_else(|| panic!("{name} missing from the chunk"));
        assert_eq!(want, got, "{name}: placemark markup changed in the chunk");
    }
    assert!(!exported.contains_key("Far pad"));
    assert!(!exported.contains_key("Permit notes"));
}

#[test]
fn a_whole_dataset_export_keeps_features_that_have_no_location() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("north-field.kmz");
    make_kmz(&src);
    let root = dir.path().join("library");
    let mut lib = Library::open(&root).unwrap();
    let imported = lib.import(&src, Some("North Field")).unwrap();

    let out = root.join("exports").join("whole.kmz");
    let result = lib.export(imported.dataset_id, None, &out, None).unwrap();

    assert_eq!(result.features, 7, "every placemark in the source");
    assert!(result.validation_ok, "{:?}", result.mismatches);
    let kml = read_kml(&out);
    assert!(kml.contains("Permit notes"), "note lost from a full export");
    assert!(kml.contains("<value>P-17</value>"), "note attribute lost");
    assert!(!result.warnings.iter().any(|w| w.contains("no location")));
}

/// Two lease blocks drawn as one `MultiGeometry`, the second with a hole. KML
/// dissolves a lease layer this way, so the index must keep two outlines rather
/// than turning the second block into a hole in the first.
const MULTI_POLYGON_KML: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
  <Document>
    <name>Leases</name>
    <Folder><name>Leases</name>
      <Placemark id="two"><name>Two lease blocks</name>
        <MultiGeometry>
          <Polygon><outerBoundaryIs><LinearRing><coordinates>0,0,0 0.01,0,0 0.01,0.01,0 0,0.01,0 0,0,0</coordinates></LinearRing></outerBoundaryIs></Polygon>
          <Polygon>
            <outerBoundaryIs><LinearRing><coordinates>0.1,0.1,0 0.11,0.1,0 0.11,0.11,0 0.1,0.11,0 0.1,0.1,0</coordinates></LinearRing></outerBoundaryIs>
            <innerBoundaryIs><LinearRing><coordinates>0.102,0.102,0 0.108,0.102,0 0.108,0.108,0 0.102,0.108,0 0.102,0.102,0</coordinates></LinearRing></innerBoundaryIs>
          </Polygon>
        </MultiGeometry>
      </Placemark>
    </Folder>
  </Document>
</kml>
"##;

#[test]
fn two_polygons_in_one_multigeometry_keep_separate_outlines() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("leases.kmz");
    write_kmz(&src, MULTI_POLYGON_KML);
    let root = dir.path().join("library");
    let mut lib = Library::open(&root).unwrap();
    let imported = lib.import(&src, Some("Leases")).unwrap();

    let area = Area::Circle(Circle {
        lon: 0.055,
        lat: 0.055,
        radius_m: 20_000.0,
    });

    // A 0.01° square at the equator measures about 1.237 km²; the second block
    // is the same size, less a 0.006° hole (0.36 of a block). Read as one
    // outline with the second treated as a hole, the total would be negative.
    let square = 1_237_000.0;
    let expected = 2.0 * square - 0.36 * square;
    let preview = lib.prepare_export(imported.dataset_id, &area).unwrap();
    assert_eq!(preview.features(), 1, "one placemark holds both blocks");
    assert_eq!(preview.totals.polygons, 1);
    assert_eq!(preview.totals.length_m, 0.0, "outlines are not road length");
    assert!(
        (preview.totals.area_m2 - expected).abs() / expected < 0.01,
        "area {:.0} m², expected about {:.0}: a second outline was counted as a hole",
        preview.totals.area_m2,
        expected
    );
    assert!(
        preview.totals.area_m2 > 1.5 * square,
        "area {:.0} m² is not two blocks",
        preview.totals.area_m2
    );

    // Two polygons, with the hole attached to the second one only.
    let shapes = lib
        .store()
        .map_shapes(imported.dataset_id, (-0.01, -0.01, 0.12, 0.12), 100, 500)
        .unwrap();
    let shape = shapes
        .shapes
        .iter()
        .find(|s| s.name.as_deref() == Some("Two lease blocks"))
        .expect("the lease is not on the map");
    let polygons: Vec<&Vec<Vec<(f64, f64)>>> = shape
        .parts
        .iter()
        .filter_map(|p| match p {
            MapGeometry::Polygon(rings) => Some(rings),
            _ => None,
        })
        .collect();
    assert_eq!(polygons.len(), 2, "two separate outlines expected");
    assert_eq!(polygons[0].len(), 1, "first block has no hole");
    assert_eq!(polygons[1].len(), 2, "second block keeps its hole");

    // And the chunk carries the whole multi-polygon placemark unchanged.
    let out = root.join("exports").join("leases.kmz");
    let exported = lib
        .export_area(
            imported.dataset_id,
            &area,
            ExportMode::WholeFeatures,
            &out,
            None,
        )
        .unwrap();
    assert!(
        exported.summary.validation_ok,
        "{:?}",
        exported.summary.mismatches
    );
    assert!(
        (exported.summary.totals.area_m2 - preview.totals.area_m2).abs() < 1.0,
        "preview {:?} vs export {:?}",
        preview.totals,
        exported.summary.totals
    );

    let check_root = dir.path().join("check");
    let mut check = Library::open(&check_root).unwrap();
    let reimported = check.import(&out, Some("chunk")).unwrap();
    let source = markup_by_name(&lib, imported.dataset_id);
    let got = markup_by_name(&check, reimported.dataset_id);
    assert_eq!(
        source.get("Two lease blocks"),
        got.get("Two lease blocks"),
        "multi-polygon markup changed in the chunk"
    );
}
