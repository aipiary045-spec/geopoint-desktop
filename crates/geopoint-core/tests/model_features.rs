//! `Model` placemarks have a location, so an area query can find them.
//!
//! A 3D model keeps its position in `<Model><Location><longitude>/<latitude>`,
//! not in `<coordinates>`. Without reading that, the placemark had no bounding
//! box and no geometry row, so an area export silently never contained it.
//! `LookAt`/`Camera` also carry longitude and latitude, but those describe a
//! viewpoint, not a feature, so they must not be mistaken for a location.

mod common;

use common::{id_of, ingest_kml};
use geopoint_core::search::{select_circle, Circle};
use geopoint_core::store::MapGeometry;

const KML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
  <Document>
    <Placemark id="turbine"><name>Wind turbine</name>
      <Model>
        <Location><longitude>0.5000</longitude><latitude>0.5000</latitude><altitude>120</altitude></Location>
        <Orientation><heading>0</heading></Orientation>
        <Link><href>files/turbine.dae</href></Link>
      </Model>
    </Placemark>
    <Placemark id="nowhere"><name>Model without a location</name>
      <Model><Link><href>files/unknown.dae</href></Link></Model>
    </Placemark>
    <Placemark id="viewpoint"><name>Viewpoint only</name>
      <LookAt><longitude>9.0</longitude><latitude>9.0</latitude><altitude>500</altitude></LookAt>
    </Placemark>
  </Document>
</kml>
"#;

#[test]
fn a_model_location_is_indexed_and_selectable() {
    let (store, _dir) = ingest_kml(KML, "models");
    let turbine = id_of(&store, "Wind turbine");
    let row = store
        .features_all(1, 100)
        .unwrap()
        .into_iter()
        .find(|f| f.id == turbine)
        .unwrap();
    assert!(
        row.bbox.is_some(),
        "a Model with a Location must get a bounding box"
    );
    assert_eq!(row.geom_type.as_deref(), Some("Model"));

    let ids = select_circle(
        &store,
        1,
        &Circle {
            lon: 0.5,
            lat: 0.5,
            radius_m: 100.0,
        },
        1000,
    )
    .unwrap();
    assert!(ids.contains(&turbine), "model missed by the area: {ids:?}");

    let totals = store.totals_for(&[turbine]).unwrap();
    assert_eq!(totals.points, 1, "a model location is a point");
    assert_eq!(totals.lines, 0);
    assert_eq!(totals.length_m, 0.0);
}

#[test]
fn a_model_is_drawn_as_a_point() {
    let (store, _dir) = ingest_kml(KML, "models");
    let shapes = store.map_shapes(1, (0.4, 0.4, 0.6, 0.6), 100, 500).unwrap();
    let shape = shapes
        .shapes
        .iter()
        .find(|s| s.name.as_deref() == Some("Wind turbine"))
        .expect("model missing from the map");
    assert!(
        matches!(shape.parts.as_slice(), [MapGeometry::Point(..)]),
        "model should draw as one point: {:?}",
        shape.parts
    );
}

#[test]
fn a_model_location_is_kept_verbatim_for_export() {
    let (store, _dir) = ingest_kml(KML, "models");
    let raw = store
        .feature_raw_xml(id_of(&store, "Wind turbine"))
        .unwrap()
        .unwrap();
    assert!(raw.contains("<Model>"), "model element lost: {raw}");
    assert!(
        raw.contains("<longitude>0.5000</longitude>"),
        "location rewritten: {raw}"
    );
}

#[test]
fn a_viewpoint_is_not_a_location() {
    let (store, _dir) = ingest_kml(KML, "models");
    let row = store
        .features_all(1, 100)
        .unwrap()
        .into_iter()
        .find(|f| f.id == id_of(&store, "Viewpoint only"))
        .unwrap();
    assert!(
        row.bbox.is_none(),
        "a LookAt viewpoint must not give a placemark a location"
    );
    let ids = select_circle(
        &store,
        1,
        &Circle {
            lon: 9.0,
            lat: 9.0,
            radius_m: 100.0,
        },
        1000,
    )
    .unwrap();
    assert!(!ids.contains(&row.id));
}

#[test]
fn a_model_without_a_location_stays_unlocatable() {
    let (store, _dir) = ingest_kml(KML, "models");
    let row = store
        .features_all(1, 100)
        .unwrap()
        .into_iter()
        .find(|f| f.id == id_of(&store, "Model without a location"))
        .unwrap();
    assert!(
        row.bbox.is_none(),
        "inventing a location for a Model would be worse than admitting it has none"
    );
}
