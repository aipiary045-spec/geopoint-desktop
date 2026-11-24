//! Time text search against an already-ingested database.
//!
//! Usage: bench_search_text <db> <dataset_id> <query> [runs]

use std::time::Instant;

use geopoint_core::store::Store;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 4 {
        eprintln!("usage: bench_search_text <db> <dataset_id> <query> [runs]");
        std::process::exit(2);
    }
    let store = Store::open(std::path::Path::new(&args[1])).expect("open db");
    let dataset: i64 = args[2].parse().expect("dataset id");
    let query = &args[3];
    let runs: usize = args.get(4).and_then(|r| r.parse().ok()).unwrap_or(20);

    let mut times = Vec::with_capacity(runs);
    let mut hits = 0;
    for _ in 0..runs {
        let t = Instant::now();
        hits = store
            .search_features(dataset, query, 20)
            .expect("search")
            .len();
        times.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let avg = times.iter().sum::<f64>() / times.len() as f64;
    println!("query      {query}");
    println!("hits       {hits}");
    println!("avg_ms     {avg:.2}");
    println!(
        "p95_ms     {:.2}",
        times[(times.len() * 95 / 100).min(times.len() - 1)]
    );
    println!("max_ms     {:.2}", times[times.len() - 1]);
}
