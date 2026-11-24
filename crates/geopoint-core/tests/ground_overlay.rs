//! A `GroundOverlay` has a footprint, so an area query can select it.
//!
//! The footprint is a `LatLonBox` (a rectangle, optionally rotated, which may
//! wrap the antimeridian) or a `LatLonQuad` (four corners). It is neither a
//! `Placemark` nor a `<coordinates>` geometry, so without reading those two
//! elements the overlay was preserved but never part of an area export.

mod common;

use common::{id_of, ingest_kml};
use geopoint_core::search::{select_circle, Circle};
use geopoint_core::store::MapGeometry;

const KML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
  <Document>
    <GroundOverlay id="drone">
      <name>Drone photo</name>
      <Icon><href>files/photo.jpg</href></Icon>
      <LatLonBox><north>1</north><south>0</south><east>1</east><west>0</west></LatLonBox>
    </GroundOverlay>
    <GroundOverlay id="quad">
      <name>Quadrant</name>
      <LatLonQuad><coordinates>2,0 3,0 3,1 2,1</coordinates></LatLonQuad>
    </GroundOverlay>
    <GroundOverlay id="thin">
      <name>Thin strip</name>
      <LatLonBox><north>1</north><south>0</south><east>6.02</east><west>6</west><rotation>90</rotation></LatLonBox>
    </GroundOverlay>
    <GroundOverlay id="wrap">
      <name>Dateline</name>
      <LatLonBox><north>1</north><south>-1</south><east>-179</east><west>179</west></LatLonBox>
    </GroundOverlay>
    <GroundOverlay id="broken">
      <name>Broken box</name>
      <LatLonBox><north>10</north><south>9</south><east>10</east></LatLonBox>
    </GroundOverlay>
  </Document>
</kml>
"#;

fn circle(lon: f64, lat: f64, radius_m: f64) -> Circle {
    Circle { lon, lat, radius_m }
}

fn selected(store: &geopoint_core::store::Store, c: Circle) -> Vec<i64> {
    select_circle(store, 1, &c, 1000).unwrap()
}

#[test]
fn a_box_overlay_is_selected_and_measured_as_a_polygon() {
    let (store, _dir) = ingest_kml(KML, "overlays");
    let id = id_of(&store, "Drone photo");
    let row = store
        .features_all(1, 100)
        .unwrap()
        .into_iter()
        .find(|f| f.id == id)
        .unwrap();
    assert_eq!(row.geom_type.as_deref(), Some("GroundOverlay"));
    assert!(row.bbox.is_some(), "overlay has no bounding box");

    assert!(selected(&store, circle(0.5, 0.5, 100.0)).contains(&id));
    assert!(
        !selected(&store, circle(5.5, 0.5, 100.0)).contains(&id),
        "overlay selected by an area nowhere near it"
    );

    let totals = store.totals_for(&[id]).unwrap();
    assert_eq!(totals.polygons, 1);
    // One degree square near the equator: about 12.3 billion square metres.
    assert!(
        (1.1e10..1.4e10).contains(&totals.area_m2),
        "footprint area {} m² is not one degree square",
        totals.area_m2
    );
}

#[test]
fn an_overlay_is_drawn_as_a_closed_polygon() {
    let (store, _dir) = ingest_kml(KML, "overlays");
    let shapes = store
        .map_shapes(1, (-0.1, -0.1, 1.1, 1.1), 100, 500)
        .unwrap();
    let shape = shapes
        .shapes
        .iter()
        .find(|s| s.name.as_deref() == Some("Drone photo"))
        .expect("overlay missing from the map");
    let rings = shape
        .parts
        .iter()
        .find_map(|p| match p {
            MapGeometry::Polygon(rings) => Some(rings),
            _ => None,
        })
        .expect("overlay should draw as a polygon");
    assert_eq!(rings.len(), 1, "one rectangle is one ring");
    let ring = &rings[0];
    assert_eq!(
        ring.len(),
        5,
        "a rectangle ring needs four corners plus close"
    );
    assert_eq!(ring.first(), ring.last());
}

#[test]
fn a_lat_lon_quad_overlay_is_selectable() {
    let (store, _dir) = ingest_kml(KML, "overlays");
    let id = id_of(&store, "Quadrant");
    assert!(selected(&store, circle(2.5, 0.5, 100.0)).contains(&id));
    assert!(!selected(&store, circle(1.5, 0.5, 100.0)).contains(&id));
}

#[test]
fn a_rotated_box_is_indexed_where_it_is_drawn() {
    let (store, _dir) = ingest_kml(KML, "overlays");
    let id = id_of(&store, "Thin strip");
    // The unrotated strip is 0.02 degrees wide around 6.01; a 90 degree turn
    // about its centre spreads it along latitude instead.
    assert!(
        selected(&store, circle(5.8, 0.5, 100.0)).contains(&id),
        "rotation was ignored, so the footprint is not where the image is"
    );
    assert!(!selected(&store, circle(6.01, 0.95, 100.0)).contains(&id));
}

#[test]
fn a_box_across_the_antimeridian_selects_on_both_sides() {
    let (store, _dir) = ingest_kml(KML, "overlays");
    let id = id_of(&store, "Dateline");
    assert!(
        selected(&store, circle(179.5, 0.0, 100.0)).contains(&id),
        "east side of a wrapped box missed"
    );
    assert!(
        selected(&store, circle(-179.5, 0.0, 100.0)).contains(&id),
        "west side of a wrapped box missed"
    );
    assert!(
        !selected(&store, circle(0.0, 0.0, 100.0)).contains(&id),
        "a wrapped box must not cover the whole world"
    );
}

#[test]
fn a_box_without_all_four_edges_stays_unlocatable() {
    let (store, _dir) = ingest_kml(KML, "overlays");
    let id = id_of(&store, "Broken box");
    let row = store
        .features_all(1, 100)
        .unwrap()
        .into_iter()
        .find(|f| f.id == id)
        .unwrap();
    assert!(
        row.bbox.is_none(),
        "a half-written box must not produce a guessed footprint"
    );
    assert!(!selected(&store, circle(9.5, 9.5, 10_000.0)).contains(&id));
}

#[test]
fn overlay_markup_is_kept_verbatim_for_export() {
    let (store, _dir) = ingest_kml(KML, "overlays");
    let raw = store
        .feature_raw_xml(id_of(&store, "Drone photo"))
        .unwrap()
        .unwrap();
    assert!(raw.starts_with("<GroundOverlay"), "{raw:.80}");
    assert!(raw.ends_with("</GroundOverlay>"));
    assert!(raw.contains("<Icon><href>files/photo.jpg</href></Icon>"));
    assert!(raw.contains(
        "<LatLonBox><north>1</north><south>0</south><east>1</east><west>0</west></LatLonBox>"
    ));
}
