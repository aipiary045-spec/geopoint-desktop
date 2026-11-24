//! Measure streaming ingest cost and peak memory.
//!
//! Usage: bench_ingest <input.kmz> <scratch-dir> <out.db>

use std::path::Path;
use std::time::Instant;

use geopoint_core::ingest::ingest;
use geopoint_core::kmz::ArchiveLimits;
use geopoint_core::store::Store;

fn peak_rss_mb() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            let kb: u64 = rest.trim().trim_end_matches(" kB").trim().parse().ok()?;
            return Some(kb / 1024);
        }
    }
    None
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 4 {
        eprintln!("usage: bench_ingest <input.kmz> <scratch-dir> <out.db>");
        std::process::exit(2);
    }
    let input = Path::new(&args[1]);
    let scratch = Path::new(&args[2]);
    let db = Path::new(&args[3]);
    let _ = std::fs::remove_file(db);

    let source_bytes = std::fs::metadata(input).map(|m| m.len()).unwrap_or(0);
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
    let elapsed = t0.elapsed();

    let db_bytes = std::fs::metadata(db).map(|m| m.len()).unwrap_or(0);

    println!("archive_bytes    {source_bytes}");
    println!("kml_bytes        {}", report.kml_bytes);
    println!("features         {}", report.features);
    println!("folders          {}", report.folders);
    println!("styles           {}", report.styles);
    println!("ingest_ms        {}", elapsed.as_millis());
    println!("db_bytes         {db_bytes}");
    if let Some(rss) = peak_rss_mb() {
        println!("peak_rss_mb      {rss}");
    }
}
