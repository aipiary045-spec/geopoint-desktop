//! End-to-end: ingest, export a subset from SQLite, then validate by re-import.
//!
//! Usage: bench_export <input.kmz> <scratch-dir> <db> <out.kmz> [feature-limit]

use std::path::Path;
use std::time::Instant;

use geopoint_core::export::{export_dataset, DatasetExportOptions};
use geopoint_core::ingest::ingest;
use geopoint_core::kmz::ArchiveLimits;
use geopoint_core::store::Store;
use geopoint_core::validate::validate_dataset_export;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 5 {
        eprintln!("usage: bench_export <input.kmz> <scratch-dir> <db> <out.kmz> [limit]");
        std::process::exit(2);
    }
    let input = Path::new(&args[1]);
    let scratch = Path::new(&args[2]);
    let db = Path::new(&args[3]);
    let out = Path::new(&args[4]);
    let limit: Option<usize> = args.get(5).and_then(|s| s.parse().ok());
    let _ = std::fs::remove_file(db);
    let _ = std::fs::remove_file(out);

    let mut store = Store::open(db).expect("open store");
    let t0 = Instant::now();
    let report = ingest(
        input,
        &mut store,
        scratch,
        "bench",
        &ArchiveLimits::default(),
    )
    .expect("ingest");
    let ingest_ms = t0.elapsed().as_millis();

    let ids = limit.map(|n| {
        store
            .export_features(report.dataset_id, None)
            .expect("list")
            .into_iter()
            .take(n)
            .map(|f| f.id)
            .collect::<Vec<_>>()
    });
    let selected = ids.as_ref().map(|v| v.len()).unwrap_or(report.features);

    let t1 = Instant::now();
    let exported = export_dataset(
        &store,
        report.dataset_id,
        input,
        out,
        &DatasetExportOptions {
            feature_ids: ids.clone(),
            provenance: Some("GeoPoint benchmark export".into()),
            ..Default::default()
        },
    )
    .expect("export");
    let export_ms = t1.elapsed().as_millis();

    let t2 = Instant::now();
    let validation = validate_dataset_export(
        &store,
        report.dataset_id,
        out,
        &scratch.join("verify"),
        ids.as_deref(),
    )
    .expect("validate");
    let validate_ms = t2.elapsed().as_millis();

    println!("ingested_features  {}", report.features);
    println!("selected_features  {selected}");
    println!("ingest_ms          {ingest_ms}");
    println!("export_ms          {export_ms}");
    println!("validate_ms        {validate_ms}");
    println!("exported_folders   {}", exported.folders);
    println!("exported_styles    {}", exported.styles);
    println!("exported_resources {}", exported.resources.len());
    println!("warnings           {}", exported.warnings.len());
    for w in exported.warnings.iter().take(5) {
        println!("  warn {w}");
    }
    println!("output_bytes       {}", exported.output_bytes);
    println!("validated          {}", validation.ok);
    for m in validation.mismatches.iter().take(5) {
        println!("  mismatch {m}");
    }
}
