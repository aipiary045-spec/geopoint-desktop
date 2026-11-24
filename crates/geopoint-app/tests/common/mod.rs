//! Fixture helpers shared by integration tests that import a KMZ built in-test.
//!
//! Compiled into each test binary, and not every binary uses every helper.
#![allow(dead_code)]

use std::io::Write;
use std::path::Path;

pub fn make_kmz(path: &Path, kml: &str) {
    let mut zw = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let opts = zip::write::SimpleFileOptions::default();
    zw.start_file("doc.kml", opts).unwrap();
    zw.write_all(kml.as_bytes()).unwrap();
    zw.finish().unwrap();
}

pub fn read_kml(path: &Path) -> String {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let name = (0..zip.len())
        .map(|i| zip.by_index(i).unwrap().name().to_string())
        .find(|n| n.ends_with(".kml"))
        .unwrap();
    let mut kml = String::new();
    std::io::Read::read_to_string(&mut zip.by_name(&name).unwrap(), &mut kml).unwrap();
    kml
}
