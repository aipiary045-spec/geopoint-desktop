//! Preferences survive restarts, and a damaged file never stops the app.

use geopoint_app::prefs::{self, AreaShape, Prefs, MAX_SAVED_AREAS};

#[test]
fn a_saved_area_round_trips_through_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut prefs = Prefs::default();
    prefs.session.dataset_id = Some(7);
    prefs.session.center = Some((-1.5, 53.4));
    prefs.session.zoom = Some(12.5);
    prefs.session.radius_m = Some(2_000.0);
    prefs.session.mode = Some("draw".to_string());
    prefs.session.ring = vec![(-1.5, 53.4), (-1.49, 53.4), (-1.49, 53.41)];
    prefs.session.clip = true;
    prefs.session.basemap = Some("offline".to_string());
    prefs.session.length_unit = Some("mi".to_string());
    prefs.session.area_unit = Some("acre".to_string());
    prefs.add_area(
        "  Yard  ",
        Some(7),
        Some("Sheds".to_string()),
        AreaShape::circle(-1.5, 53.4, 2_000.0),
    );

    prefs::save(dir.path(), &prefs).unwrap();
    let loaded = prefs::load(dir.path());

    assert_eq!(loaded, prefs);
    assert_eq!(loaded.saved_areas[0].name, "Yard", "name is trimmed");
    assert_eq!(loaded.saved_areas[0].shape.kind, "circle");
    assert!(!dir.path().join("prefs.part").exists());
}

#[test]
fn a_missing_file_is_defaults_not_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let loaded = prefs::load(dir.path());
    assert_eq!(loaded, Prefs::default());
    assert!(loaded.saved_areas.is_empty());
}

#[test]
fn a_damaged_file_falls_back_to_defaults() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(prefs::path(dir.path()), b"{ this is not json").unwrap();
    let loaded = prefs::load(dir.path());
    assert_eq!(loaded, Prefs::default());
}

#[test]
fn an_older_file_missing_new_fields_still_loads() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        prefs::path(dir.path()),
        br#"{"session":{"dataset_id":3,"clip":true}}"#,
    )
    .unwrap();
    let loaded = prefs::load(dir.path());
    assert_eq!(loaded.session.dataset_id, Some(3));
    assert!(loaded.session.clip);
    assert_eq!(loaded.session.radius_m, None);
    assert_eq!(loaded.session.length_unit, None);
    assert_eq!(loaded.session.area_unit, None);
    assert!(loaded.saved_areas.is_empty());
}

#[test]
fn unnamed_areas_get_a_readable_default() {
    let mut prefs = Prefs::default();
    let id = prefs.add_area("   ", None, None, AreaShape::circle(0.0, 0.0, 500.0));
    assert_eq!(prefs.saved_areas[0].name, "Area 1");
    assert!(!id.is_empty());
    assert_eq!(prefs.saved_areas[0].id, id);
}

#[test]
fn the_list_is_newest_first_and_capped() {
    let mut prefs = Prefs::default();
    for i in 0..(MAX_SAVED_AREAS + 5) {
        prefs.add_area(
            &format!("Area {i}"),
            None,
            None,
            AreaShape::circle(0.0, 0.0, 100.0),
        );
    }
    assert_eq!(prefs.saved_areas.len(), MAX_SAVED_AREAS);
    assert_eq!(
        prefs.saved_areas[0].name,
        format!("Area {}", MAX_SAVED_AREAS + 4),
        "newest first"
    );
}

#[test]
fn removing_takes_exactly_the_one_asked_for() {
    let mut prefs = Prefs::default();
    let keep = prefs.add_area("Keep", None, None, AreaShape::circle(0.0, 0.0, 100.0));
    let drop = prefs.add_area(
        "Drop",
        None,
        None,
        AreaShape::polygon(vec![(0.0, 0.0), (1.0, 0.0), (1.0, 1.0)]),
    );

    assert!(prefs.remove_area(&drop));
    assert_eq!(prefs.saved_areas.len(), 1);
    assert_eq!(prefs.saved_areas[0].id, keep);
    assert!(!prefs.remove_area(&drop), "removing twice is not an error");
}

#[test]
fn unicode_names_survive_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut prefs = Prefs::default();
    prefs.add_area(
        "Záhrada — 日本",
        Some(1),
        Some("Záhrada".to_string()),
        AreaShape::polygon(vec![(14.4, 50.1), (14.41, 50.1), (14.41, 50.11)]),
    );
    prefs::save(dir.path(), &prefs).unwrap();
    let loaded = prefs::load(dir.path());
    assert_eq!(loaded.saved_areas[0].name, "Záhrada — 日本");
    assert_eq!(loaded.saved_areas[0].shape.ring.len(), 3);
}
