//! The disk preflight must refuse hopeless imports before any work happens,
//! and must not refuse ordinary ones.

use geopoint_app::{ensure_free_space, import_space_estimate, LibraryError};

#[test]
fn the_estimate_grows_with_the_source_and_keeps_a_reserve() {
    let small = import_space_estimate(0);
    assert!(small >= 256 * 1024 * 1024, "no fixed reserve: {small}");
    let big = import_space_estimate(500 * 1024 * 1024);
    assert!(
        big >= 3 * 1024 * 1024 * 1024,
        "500 MB archive under-reserved: {big}"
    );
    assert!(big > small);
    // Saturating, not wrapping: an absurd size must not become a tiny request.
    assert_eq!(import_space_estimate(u64::MAX), u64::MAX);
}

#[test]
fn a_roomy_volume_is_accepted() {
    let dir = tempfile::tempdir().unwrap();
    ensure_free_space(dir.path(), 1).unwrap();
}

#[test]
fn a_hopeless_request_names_both_sizes() {
    let dir = tempfile::tempdir().unwrap();
    let err = ensure_free_space(dir.path(), u64::MAX / 2).unwrap_err();
    let LibraryError::InsufficientSpace { needed_mb, free_mb } = err else {
        panic!("unexpected error: {err}");
    };
    assert!(needed_mb > free_mb, "{needed_mb} <= {free_mb}");
    assert!(
        err.to_string().contains("not enough free disk space"),
        "{err}"
    );
}
