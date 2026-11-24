//! Time a selection preview on a real index: selection, names, measurements.
//!
//! Usage: bench_preview <db> <lon> <lat> <radius_m>

use std::time::Instant;

use geopoint_core::search::{select_circle, Circle};
use geopoint_core::store::Store;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let db = &args[1];
    let lon: f64 = args[2].parse().unwrap();
    let lat: f64 = args[3].parse().unwrap();
    let radius: f64 = args[4].parse().unwrap();

    let t_open = Instant::now();
    let store = Store::open(std::path::Path::new(db)).expect("open");
    println!("open_ms    {:.1}", t_open.elapsed().as_secs_f64() * 1000.0);
    let dataset = store.list_datasets().expect("datasets")[0].0;

    let t0 = Instant::now();
    let ids = select_circle(
        &store,
        dataset,
        &Circle {
            lon,
            lat,
            radius_m: radius,
        },
        usize::MAX,
    )
    .expect("select");
    let select_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let t1 = Instant::now();
    let names = store.feature_names(dataset, &ids).expect("names");
    let names_ms = t1.elapsed().as_secs_f64() * 1000.0;

    let t2 = Instant::now();
    let totals = store.totals_for(&ids).expect("totals");
    let measure_ms = t2.elapsed().as_secs_f64() * 1000.0;

    println!("hits       {}", ids.len());
    println!("select_ms  {select_ms:.1}");
    println!("names_ms   {names_ms:.1}");
    println!("measure_ms {measure_ms:.1}");
    println!("total_ms   {:.1}", select_ms + names_ms + measure_ms);
    println!(
        "named      {}",
        names.iter().filter(|n| n.is_some()).count()
    );
    println!("area_km2   {:.1}", totals.area_m2 / 1e6);
    println!("length_km  {:.1}", totals.length_m / 1000.0);
}
