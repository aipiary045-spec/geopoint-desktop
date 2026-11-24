//! Time a radius selection against an already-ingested database.
//!
//! Usage: bench_search <db> <lon> <lat> <radius_m>

use std::time::Instant;

use geopoint_core::search::{select_circle, select_polygon, Circle, Point};
use geopoint_core::store::Store;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 5 {
        eprintln!("usage: bench_search <db> <lon> <lat> <radius_m>");
        std::process::exit(2);
    }
    let store = Store::open(std::path::Path::new(&args[1])).expect("open db");
    let lon: f64 = args[2].parse().expect("lon");
    let lat: f64 = args[3].parse().expect("lat");
    let radius: f64 = args[4].parse().expect("radius");

    let t0 = Instant::now();
    let circle = select_circle(
        &store,
        1,
        &Circle {
            lon,
            lat,
            radius_m: radius,
        },
        1_000_000,
    )
    .expect("circle search");
    let circle_ms = t0.elapsed().as_millis();

    let d = radius / 111_320.0;
    let square = [
        Point {
            lon: lon - d,
            lat: lat - d,
        },
        Point {
            lon: lon + d,
            lat: lat - d,
        },
        Point {
            lon: lon + d,
            lat: lat + d,
        },
        Point {
            lon: lon - d,
            lat: lat + d,
        },
    ];
    let t1 = Instant::now();
    let poly = select_polygon(&store, 1, &square, 1_000_000).expect("polygon search");
    let poly_ms = t1.elapsed().as_millis();

    println!("circle_hits  {}", circle.len());
    println!("circle_ms    {circle_ms}");
    println!("polygon_hits {}", poly.len());
    println!("polygon_ms   {poly_ms}");
}
