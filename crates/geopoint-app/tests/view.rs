//! Detail policy: farther out means less.

use geopoint_app::view::lod_for_zoom;

#[test]
fn each_zoom_band_is_at_least_as_detailed_as_the_one_before() {
    let bands = [0.0, 4.9, 5.0, 8.9, 9.0, 11.9, 12.0, 18.0];
    let mut previous = lod_for_zoom(bands[0]);
    for zoom in bands {
        let lod = lod_for_zoom(zoom);
        assert!(
            lod.feature_limit >= previous.feature_limit,
            "zoom {zoom} dropped the feature limit"
        );
        assert!(
            lod.max_vertices >= previous.max_vertices,
            "zoom {zoom} dropped the vertex cap"
        );
        previous = lod;
    }
}

#[test]
fn zoomed_out_is_coarse_and_zoomed_in_is_fine() {
    let far = lod_for_zoom(3.0);
    let near = lod_for_zoom(15.0);
    assert_eq!(far.feature_limit, 200);
    assert_eq!(far.max_vertices, 32);
    assert_eq!(near.feature_limit, 2_500);
    assert_eq!(near.max_vertices, 240);
}

#[test]
fn a_non_finite_zoom_falls_back_to_the_coarsest_band() {
    assert_eq!(lod_for_zoom(f64::NAN), lod_for_zoom(0.0));
    assert_eq!(lod_for_zoom(f64::INFINITY), lod_for_zoom(0.0));
}
