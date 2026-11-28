//! The Data Explorer: one page of the index, filtered, sorted and counted in
//! SQL. Every case here is a filter the UI can actually produce.

use geopoint_core::ingest::ingest;
use geopoint_core::kmz::ArchiveLimits;
use geopoint_core::store::{ExplorerFilter, ExplorerSort, Store};

const KML: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2"><Document><name>Explorer</name>
  <Folder><name>Yard</name>
    <Folder><name>Tools</name>
      <Placemark><name>Shed A</name><description>Timber shed</description>
        <Point><coordinates>0,0,0</coordinates></Point></Placemark>
      <Placemark><name>Shed B</name><description>Brick store</description>
        <Point><coordinates>0.001,0,0</coordinates></Point></Placemark>
    </Folder>
    <Placemark><name>Gate</name><description>Five-bar gate</description>
      <Point><coordinates>0.002,0,0</coordinates></Point></Placemark>
  </Folder>
  <Folder><name>Fields</name>
    <Placemark><name>Far field</name>
      <Polygon><outerBoundaryIs><LinearRing>
        <coordinates>1,1 1,2 2,2 1,1</coordinates>
      </LinearRing></outerBoundaryIs></Polygon></Placemark>
    <Placemark><name>Drain</name>
      <LineString><coordinates>1,1 1.01,1.01</coordinates></LineString></Placemark>
    <Placemark><name>100% cover</name><description>Percent sign in the name</description>
      <Point><coordinates>1.5,1.5,0</coordinates></Point></Placemark>
  </Folder>
</Document></kml>
"##;

const OTHER: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2"><Document><name>Other</name>
  <Placemark><name>Shed Z</name><Point><coordinates>5,5,0</coordinates></Point></Placemark>
</Document></kml>
"##;

/// One placemark per kind of `MultiGeometry`, plus one that mixes two kinds.
const MULTI: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2"><Document><name>Multi</name>
  <Placemark><name>Two blocks</name>
    <MultiGeometry>
      <Polygon><outerBoundaryIs><LinearRing>
        <coordinates>0,0 0,1 1,1 0,0</coordinates>
      </LinearRing></outerBoundaryIs></Polygon>
      <Polygon><outerBoundaryIs><LinearRing>
        <coordinates>2,2 2,3 3,3 2,2</coordinates>
      </LinearRing></outerBoundaryIs></Polygon>
    </MultiGeometry></Placemark>
  <Placemark><name>Two legs</name>
    <MultiGeometry>
      <LineString><coordinates>0,0 1,0</coordinates></LineString>
      <LineString><coordinates>2,0 3,0</coordinates></LineString>
    </MultiGeometry></Placemark>
  <Placemark><name>Two pins</name>
    <MultiGeometry>
      <Point><coordinates>9,19,0</coordinates></Point>
      <Point><coordinates>9.1,19.1,0</coordinates></Point>
    </MultiGeometry></Placemark>
  <Placemark><name>Both</name>
    <MultiGeometry>
      <Polygon><outerBoundaryIs><LinearRing>
        <coordinates>4,4 4,5 5,5 4,4</coordinates>
      </LinearRing></outerBoundaryIs></Polygon>
      <LineString><coordinates>4,4 5,5</coordinates></LineString>
    </MultiGeometry></Placemark>
</Document></kml>
"##;

fn import_into(store: &mut Store, dir: &std::path::Path, file: &str, kml: &str) -> i64 {
    let path = dir.join(file);
    std::fs::write(&path, kml).unwrap();
    ingest(
        &path,
        store,
        &dir.join(format!("{file}-scratch")),
        file,
        &ArchiveLimits::default(),
    )
    .unwrap()
    .dataset_id
}

fn setup() -> (tempfile::TempDir, Store, i64) {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("lib.db")).unwrap();
    let id = import_into(&mut store, dir.path(), "explorer.kml", KML);
    (dir, store, id)
}

fn page(store: &Store, dataset: i64, f: impl FnOnce(&mut ExplorerFilter)) -> Vec<String> {
    let mut filter = ExplorerFilter::new(dataset);
    f(&mut filter);
    store
        .explorer_page(&filter)
        .unwrap()
        .rows
        .into_iter()
        .map(|r| r.name.unwrap_or_default())
        .collect()
}

#[test]
fn a_page_reports_the_total_it_is_cutting_into() {
    let (_dir, store, dataset) = setup();
    let mut filter = ExplorerFilter::new(dataset);
    filter.limit = 2;
    let first = store.explorer_page(&filter).unwrap();
    assert_eq!(first.total, 6);
    assert_eq!(first.rows.len(), 2);

    filter.offset = 4;
    let last = store.explorer_page(&filter).unwrap();
    assert_eq!(last.rows.len(), 2);
    assert_eq!(last.total, 6);

    // Past the end is an empty page, not an error and not a wrong total.
    filter.offset = 6;
    let beyond = store.explorer_page(&filter).unwrap();
    assert!(beyond.rows.is_empty());
    assert_eq!(beyond.total, 6);
}

#[test]
fn text_matches_names_descriptions_and_folder_paths() {
    let (_dir, store, dataset) = setup();
    assert_eq!(
        page(&store, dataset, |f| f.text = Some("shed".into())).len(),
        2
    );
    assert_eq!(
        page(&store, dataset, |f| f.text = Some("timber".into())),
        vec!["Shed A".to_string()]
    );
    // A folder name is part of the haystack, so browsing by area works.
    assert_eq!(
        page(&store, dataset, |f| f.text = Some("yard".into())).len(),
        3
    );
    // Every word must match, so a second word narrows rather than widens.
    assert_eq!(
        page(&store, dataset, |f| f.text = Some("shed brick".into())),
        vec!["Shed B".to_string()]
    );
}

#[test]
fn a_percent_sign_in_the_query_or_the_name_is_not_a_wildcard() {
    let (_dir, store, dataset) = setup();
    // Unescaped, `%` alone would match every feature.
    assert_eq!(
        page(&store, dataset, |f| f.text = Some("%".into())),
        vec!["100% cover".to_string()]
    );
    assert_eq!(
        page(&store, dataset, |f| f.text = Some("100%".into())),
        vec!["100% cover".to_string()]
    );
    assert!(page(&store, dataset, |f| f.text = Some("under_score".into())).is_empty());
}

#[test]
fn geometry_type_selects_one_kind() {
    let (_dir, store, dataset) = setup();
    assert_eq!(
        page(&store, dataset, |f| f.geom_type = Some("Polygon".into())),
        vec!["Far field".to_string()]
    );
    assert_eq!(
        page(&store, dataset, |f| f.geom_type = Some("LineString".into())),
        vec!["Drain".to_string()]
    );
    assert_eq!(
        page(&store, dataset, |f| f.geom_type = Some("Point".into())).len(),
        4
    );
    assert!(page(&store, dataset, |f| f.geom_type = Some("Model".into())).is_empty());
}

#[test]
fn a_kind_filter_covers_every_name_that_reads_as_that_word() {
    let (_dir, store, dataset) = setup();
    // The table offers `Area`, not `Polygon`: one option has to find every
    // shape the word covers, or it would hide rows it had just counted. The
    // multi-part spellings are the reason the filter is a word rather than a
    // name; the fixture has the single-part ones.
    assert_eq!(
        page(&store, dataset, |f| f.geom_type = Some("area".into())),
        vec!["Far field".to_string()]
    );
    assert_eq!(
        page(&store, dataset, |f| f.geom_type = Some("line".into())),
        vec!["Drain".to_string()]
    );
    assert_eq!(
        page(&store, dataset, |f| f.geom_type = Some("point".into())).len(),
        4
    );
    // A name the app has not met is still matched as the file spells it.
    assert!(page(&store, dataset, |f| f.geom_type = Some("Model".into())).is_empty());
    assert_eq!(
        page(&store, dataset, |f| f.geom_type = Some("Polygon".into())),
        vec!["Far field".to_string()]
    );
}

#[test]
fn a_multi_part_feature_is_found_by_what_it_holds() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("lib.db")).unwrap();
    let dataset = import_into(&mut store, dir.path(), "multi.kml", MULTI);
    // A `MultiGeometry` is a container, not a shape. Naming it by its parts is
    // what lets the three words find it; before that it was a fourth option
    // reading `MultiGeometry`, chosen by nobody and covering nothing.
    assert_eq!(
        page(&store, dataset, |f| f.geom_type = Some("area".into())),
        vec!["Two blocks".to_string(), "Both".to_string()]
    );
    assert_eq!(
        page(&store, dataset, |f| f.geom_type = Some("line".into())),
        vec!["Both".to_string(), "Two legs".to_string()]
    );
    assert_eq!(
        page(&store, dataset, |f| f.geom_type = Some("point".into())),
        vec!["Two pins".to_string()]
    );
    // A set that really does mix a shape and a line has no single word, so it
    // keeps the container's name rather than being called one of the two.
    assert_eq!(
        page(&store, dataset, |f| f.geom_type = Some("MultiGeometry".into())),
        vec!["Both".to_string()]
    );
    // The index's own names, which the Type column prints as words.
    let names: Vec<String> = store
        .explorer_page(&ExplorerFilter::new(dataset))
        .unwrap()
        .rows
        .into_iter()
        .map(|r| r.geom_type.unwrap_or_default())
        .collect();
    assert!(names.contains(&"MultiPolygon".to_string()), "{names:?}");
    assert!(names.contains(&"MultiLineString".to_string()), "{names:?}");
    assert!(names.contains(&"MultiPoint".to_string()), "{names:?}");
}

#[test]
fn a_folder_filter_includes_its_subfolders() {
    let (_dir, store, dataset) = setup();
    // `Yard` holds Gate itself and two features in `Yard / Tools`.
    assert_eq!(
        page(&store, dataset, |f| f.folder = Some("Yard".into())).len(),
        3
    );
    assert_eq!(
        page(&store, dataset, |f| f.folder = Some("Yard / Tools".into())).len(),
        2
    );
    assert_eq!(
        page(&store, dataset, |f| f.folder = Some("Fields".into())).len(),
        3
    );
    // A prefix that is not a folder must not match `Fields` or `Yard`.
    assert!(page(&store, dataset, |f| f.folder = Some("Fie".into())).is_empty());
}

#[test]
fn sorting_orders_by_the_column_that_was_asked_for() {
    let (_dir, store, dataset) = setup();
    let by_name = page(&store, dataset, |f| f.sort = ExplorerSort::Name);
    assert_eq!(
        by_name,
        vec![
            "100% cover".to_string(),
            "Drain".to_string(),
            "Far field".to_string(),
            "Gate".to_string(),
            "Shed A".to_string(),
            "Shed B".to_string(),
        ]
    );

    let by_area = page(&store, dataset, |f| {
        f.sort = ExplorerSort::Area;
        f.descending = true;
    });
    assert_eq!(by_area[0], "Far field");

    let by_length = page(&store, dataset, |f| {
        f.sort = ExplorerSort::Length;
        f.descending = true;
    });
    assert_eq!(by_length[0], "Drain");

    let reversed = page(&store, dataset, |f| {
        f.sort = ExplorerSort::Name;
        f.descending = true;
    });
    assert_eq!(reversed[0], "Shed B");
}

#[test]
fn rows_carry_what_the_table_and_the_inspector_need() {
    let (_dir, store, dataset) = setup();
    let mut filter = ExplorerFilter::new(dataset);
    filter.text = Some("far field".into());
    let row = &store.explorer_page(&filter).unwrap().rows[0];
    assert_eq!(row.folder.as_deref(), Some("Fields"));
    assert_eq!(row.geom_type.as_deref(), Some("Polygon"));
    // Half a 1° square near the equator is roughly 6,170 km².
    assert!(row.area_m2 > 6.0e9, "{}", row.area_m2);
    assert_eq!(row.length_m, 0.0);
    assert!(row.id > 0);
}

#[test]
fn filters_combine_and_never_cross_datasets() {
    let (dir, mut store, dataset) = setup();
    let other = import_into(&mut store, dir.path(), "other.kml", OTHER);

    let both = page(&store, dataset, |f| {
        f.text = Some("shed".into());
        f.geom_type = Some("Point".into());
        f.folder = Some("Yard / Tools".into());
    });
    assert_eq!(both.len(), 2);
    assert!(!both.iter().any(|n| n == "Shed Z"));

    // The other dataset has its own `Shed Z`, and only one feature in total.
    let theirs = store.explorer_page(&ExplorerFilter::new(other)).unwrap();
    assert_eq!(theirs.total, 1);
    assert_eq!(theirs.rows[0].name.as_deref(), Some("Shed Z"));
}

#[test]
fn facets_offer_only_what_the_dataset_has() {
    let (_dir, store, dataset) = setup();
    let facets = store.explorer_facets(dataset).unwrap();
    assert_eq!(facets.total, 6);
    assert_eq!(facets.folders, vec!["Fields", "Yard", "Yard / Tools"]);
    let point = facets
        .types
        .iter()
        .find(|(kind, _)| kind == "Point")
        .map(|(_, n)| *n);
    assert_eq!(point, Some(4));
    assert_eq!(facets.types.len(), 3);
}

#[test]
fn the_page_size_has_a_ceiling_whatever_the_caller_asks_for() {
    let (_dir, store, dataset) = setup();
    let mut filter = ExplorerFilter::new(dataset);
    filter.limit = usize::MAX;
    // Nothing to clamp here but the statement must still be valid SQL.
    assert_eq!(store.explorer_page(&filter).unwrap().rows.len(), 6);
}
