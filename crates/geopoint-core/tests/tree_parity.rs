//! Both readers must file a `MultiGeometry` the same way.
//!
//! The streaming import builds the index the app uses; the node tree is what
//! the tree-based export and its validation read. If only one of them sees the
//! parts of a `MultiGeometry`, the two disagree about what a feature contains.

mod common;

use common::{id_of, ingest_kml};
use geopoint_core::tree::{Document, Feature, Index};

const KML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
  <Document>
    <Placemark id="blocks"><name>Two blocks</name>
      <MultiGeometry>
        <Polygon><outerBoundaryIs><LinearRing><coordinates>0,0 0,1 1,1 0,0</coordinates></LinearRing></outerBoundaryIs></Polygon>
        <Polygon>
          <outerBoundaryIs><LinearRing><coordinates>2,2 2,3 3,3 2,2</coordinates></LinearRing></outerBoundaryIs>
          <innerBoundaryIs><LinearRing><coordinates>2.2,2.2 2.4,2.2 2.4,2.4 2.2,2.2</coordinates></LinearRing></innerBoundaryIs>
        </Polygon>
      </MultiGeometry>
    </Placemark>
    <Placemark id="route"><name>Two legs</name>
      <MultiGeometry>
        <LineString><coordinates>0,0 1,0</coordinates></LineString>
        <LineString><coordinates>2,0 3,0</coordinates></LineString>
      </MultiGeometry>
    </Placemark>
  </Document>
</kml>"#;

fn feature<'a>(idx: &'a Index, name: &str) -> &'a Feature {
    idx.features
        .iter()
        .find(|f| f.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no feature named {name}"))
}

#[test]
fn the_tree_index_keeps_every_part_of_a_multigeometry() {
    let doc = Document::parse(KML).unwrap();
    let idx = doc.index();

    let blocks = feature(&idx, "Two blocks");
    assert_eq!(
        blocks.geom_type.as_deref(),
        Some("MultiPolygon"),
        "a container is named by its parts, not by itself"
    );
    assert_eq!(
        blocks.coords_text, None,
        "a container has no single coordinate text"
    );
    assert_eq!(
        blocks.rings,
        vec![
            ("outer".to_string(), "0,0 0,1 1,1 0,0".to_string()),
            ("outer".to_string(), "2,2 2,3 3,3 2,2".to_string()),
            (
                "inner".to_string(),
                "2.2,2.2 2.4,2.2 2.4,2.4 2.2,2.2".to_string()
            ),
        ],
        "two outlines and the hole of the second"
    );
    assert_eq!(blocks.bbox, Some((0.0, 0.0, 3.0, 3.0)));

    let route = feature(&idx, "Two legs");
    assert_eq!(route.geom_type.as_deref(), Some("MultiLineString"));
    assert!(route.rings.is_empty(), "a line has no outline");
    assert_eq!(
        route.paths,
        vec!["0,0 1,0".to_string(), "2,0 3,0".to_string()]
    );
    assert_eq!(route.bbox, Some((0.0, 0.0, 3.0, 0.0)));
}

#[test]
fn the_tree_and_the_streaming_import_agree_part_for_part() {
    let doc = Document::parse(KML).unwrap();
    let idx = doc.index();
    let (store, _dir) = ingest_kml(KML, "multi");
    let dataset = store.list_datasets().unwrap()[0].0;
    let ids = store.feature_ids(dataset).unwrap();
    let mut geometry = store.geometries_for(&ids).unwrap();
    assert!(
        geometry.contains_key(&id_of(&store, "Two blocks")),
        "the multi-polygon has no geometry rows"
    );

    for f in store.export_features(dataset, None).unwrap() {
        let name = f.name.clone().unwrap_or_default();
        let rows = geometry.remove(&f.id).unwrap_or_default();
        let tree = feature(&idx, &name);

        // The index writes a feature's paths first, then its rings, which is
        // how `geometry_parts` enumerates them.
        let mut expected: Vec<(String, String)> = tree
            .paths
            .iter()
            .map(|p| ("path".to_string(), p.clone()))
            .collect();
        expected.extend(tree.rings.iter().cloned());

        let got: Vec<(String, String)> = rows
            .iter()
            .map(|(_, role, coords)| (role.clone(), coords.clone()))
            .collect();
        assert_eq!(
            got, expected,
            "{name}: the two readers file different parts"
        );
    }
}
