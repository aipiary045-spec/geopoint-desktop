//! Measure ingest cost for a given KMZ.
//!
//! Usage: bench_import <input.kmz> <scratch.db>

use std::path::Path;
use std::time::Instant;

use geopoint_core::kmz::read_kml;
use geopoint_core::store::Store;
use geopoint_core::tree::Document;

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
    if args.len() != 3 {
        eprintln!("usage: bench_import <input.kmz> <scratch.db>");
        std::process::exit(2);
    }
    let input = Path::new(&args[1]);
    let db = Path::new(&args[2]);
    let _ = std::fs::remove_file(db);

    let archive_bytes = std::fs::metadata(input).map(|m| m.len()).unwrap_or(0);

    let t0 = Instant::now();
    let kml = read_kml(input).expect("read kml");
    let t_read = t0.elapsed();

    let t1 = Instant::now();
    let doc = Document::parse(&kml).expect("parse");
    let t_parse = t1.elapsed();

    let t2 = Instant::now();
    let index = doc.index();
    let t_index = t2.elapsed();

    let t3 = Instant::now();
    let mut store = Store::open(db).expect("open store");
    let dataset_id = store.import_dataset("bench", &index, None).expect("import");
    let t_import = t3.elapsed();

    let db_bytes = std::fs::metadata(db).map(|m| m.len()).unwrap_or(0);
    let count = store.feature_count(dataset_id).unwrap_or(-1);

    println!("archive_bytes      {archive_bytes}");
    println!("kml_bytes          {}", kml.len());
    println!("nodes              {}", doc.nodes.len());
    println!("features           {count}");
    println!("folders            {}", index.folders.len());
    println!("read_kml_ms        {}", t_read.as_millis());
    println!("parse_ms           {}", t_parse.as_millis());
    println!("index_ms           {}", t_index.as_millis());
    println!("sqlite_import_ms   {}", t_import.as_millis());
    println!(
        "total_ms           {}",
        (t_read + t_parse + t_index + t_import).as_millis()
    );
    println!("db_bytes           {db_bytes}");
    if let Some(rss) = peak_rss_mb() {
        println!("peak_rss_mb        {rss}");
    }
}
