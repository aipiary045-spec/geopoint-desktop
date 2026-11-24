//! Progress and cancellation from the streaming parser.

use geopoint_core::ingest::{ingest_with, IngestError, IngestObserver};
use geopoint_core::kmz::ArchiveLimits;
use geopoint_core::store::Store;

fn kml_with_placemarks(count: usize) -> String {
    let mut s = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2"><Document>"#,
    );
    for i in 0..count {
        let lon = (i as f64) * 0.001;
        s.push_str(&format!(
            r#"<Placemark id="p{i}"><name>Point {i}</name><Point><coordinates>{lon},0,0</coordinates></Point></Placemark>"#
        ));
    }
    s.push_str("</Document></kml>");
    s
}

#[derive(Default)]
struct Record {
    calls: Vec<(usize, u64, u64)>,
    cancel_at: Option<usize>,
}

impl IngestObserver for Record {
    fn progress(&mut self, features: usize, bytes: u64, total: u64) {
        self.calls.push((features, bytes, total));
        if self.cancel_at.is_some_and(|at| features >= at) {
            // The next cancellation check stops the parse.
            self.cancel_at = Some(0);
        }
    }

    fn cancelled(&mut self) -> bool {
        self.cancel_at == Some(0)
    }
}

fn ingest_into(dir: &std::path::Path, observer: &mut Record) -> (Store, Result<(), IngestError>) {
    let kml = dir.join("input.kml");
    std::fs::write(&kml, kml_with_placemarks(400)).unwrap();
    std::fs::create_dir_all(dir.join("scratch")).unwrap();
    let mut store = Store::open(&dir.join("lib.db")).unwrap();
    let result = ingest_with(
        &kml,
        &mut store,
        &dir.join("scratch"),
        "Progress",
        &ArchiveLimits::default(),
        observer,
    )
    .map(|_| ());
    (store, result)
}

#[test]
fn progress_reports_growing_feature_counts_and_ends_at_the_total() {
    let dir = tempfile::tempdir().unwrap();
    let mut observer = Record::default();
    let (_store, result) = ingest_into(dir.path(), &mut observer);
    result.unwrap();

    assert!(!observer.calls.is_empty());
    let (features, bytes, total) = *observer.calls.last().unwrap();
    assert_eq!(features, 400);
    assert_eq!(bytes, total);
    assert!(total > 0);
    let counts: Vec<usize> = observer.calls.iter().map(|c| c.0).collect();
    assert!(
        counts.windows(2).all(|w| w[0] <= w[1]),
        "counts went backwards: {counts:?}"
    );
    assert!(counts.len() >= 2, "no intermediate progress: {counts:?}");
}

#[test]
fn a_cancelled_ingest_rolls_everything_back() {
    let dir = tempfile::tempdir().unwrap();
    let mut observer = Record {
        cancel_at: Some(250),
        ..Default::default()
    };
    let (store, result) = ingest_into(dir.path(), &mut observer);
    match result {
        Err(IngestError::Cancelled) => {}
        other => panic!("expected cancellation, got {other:?}"),
    }
    assert!(
        store.list_datasets().unwrap().is_empty(),
        "dataset survived"
    );
    let scratch = dir.path().join("scratch");
    assert_eq!(
        std::fs::read_dir(&scratch).unwrap().count(),
        0,
        "decoded KML survived cancellation"
    );
}
