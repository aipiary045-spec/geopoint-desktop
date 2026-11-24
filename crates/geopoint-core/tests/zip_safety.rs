//! Hostile-archive tests: the limits in `kmz::check_archive` must reject
//! archives that are crafted to exhaust memory, disk, or escape the dataset
//! root.

use std::fs::File;
use std::io::Write;
use std::path::Path;

use geopoint_core::kmz::{check_archive, ArchiveLimits, KmzError};
use zip::write::SimpleFileOptions;

fn finish(
    dir: &Path,
    name: &str,
    build: impl FnOnce(&mut zip::ZipWriter<File>),
) -> std::path::PathBuf {
    let path = dir.join(name);
    let mut zw = zip::ZipWriter::new(File::create(&path).unwrap());
    build(&mut zw);
    zw.finish().unwrap();
    path
}

fn check(path: &Path, limits: &ArchiveLimits) -> Result<(), KmzError> {
    let mut archive = zip::ZipArchive::new(File::open(path).unwrap()).unwrap();
    check_archive(&mut archive, limits)
}

#[test]
fn ordinary_archive_passes() {
    let dir = tempfile::tempdir().unwrap();
    let p = finish(dir.path(), "ok.kmz", |zw| {
        zw.start_file("doc.kml", SimpleFileOptions::default())
            .unwrap();
        zw.write_all(b"<kml/>").unwrap();
        zw.start_file("files/a.png", SimpleFileOptions::default())
            .unwrap();
        zw.write_all(b"\x89PNGdata").unwrap();
    });
    assert!(check(&p, &ArchiveLimits::default()).is_ok());
}

#[test]
fn too_many_entries_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let p = finish(dir.path(), "many.kmz", |zw| {
        for i in 0..5 {
            zw.start_file(format!("f{i}.txt"), SimpleFileOptions::default())
                .unwrap();
            zw.write_all(b"x").unwrap();
        }
    });
    let limits = ArchiveLimits {
        max_entries: 3,
        ..Default::default()
    };
    assert!(matches!(
        check(&p, &limits),
        Err(KmzError::TooManyEntries { count: 5, limit: 3 })
    ));
}

#[test]
fn compression_bomb_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let p = finish(dir.path(), "bomb.kmz", |zw| {
        zw.start_file("doc.kml", SimpleFileOptions::default())
            .unwrap();
        zw.write_all(b"<kml/>").unwrap();
        zw.start_file("zeros.bin", SimpleFileOptions::default())
            .unwrap();
        // 4 MiB of zeros compresses to a few KiB: ratio far above the limit.
        zw.write_all(&vec![0u8; 4 * 1024 * 1024]).unwrap();
    });
    match check(&p, &ArchiveLimits::default()) {
        Err(KmzError::CompressionRatioExceeded { name, ratio, .. }) => {
            assert_eq!(name, "zeros.bin");
            assert!(ratio > 200, "ratio was {ratio}");
        }
        other => panic!("expected ratio rejection, got {other:?}"),
    }
}

#[test]
fn per_entry_ceiling_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let p = finish(dir.path(), "big.kmz", |zw| {
        zw.start_file("doc.kml", SimpleFileOptions::default())
            .unwrap();
        zw.write_all(&vec![b'a'; 2 * 1024 * 1024]).unwrap();
    });
    let limits = ArchiveLimits {
        max_entry_bytes: 1024,
        // keep the ratio check out of the way for this assertion
        max_compression_ratio: u64::MAX,
        ..Default::default()
    };
    assert!(matches!(
        check(&p, &limits),
        Err(KmzError::EntryTooLarge { .. })
    ));
}

#[test]
fn symlink_entries_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let p = finish(dir.path(), "link.kmz", |zw| {
        zw.start_file("doc.kml", SimpleFileOptions::default())
            .unwrap();
        zw.write_all(b"<kml/>").unwrap();
        zw.add_symlink("evil", "/etc/passwd", SimpleFileOptions::default())
            .unwrap();
    });
    assert!(matches!(
        check(&p, &ArchiveLimits::default()),
        Err(KmzError::SymlinkEntry { .. })
    ));
}

#[test]
fn path_traversal_entries_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let p = finish(dir.path(), "slip.kmz", |zw| {
        zw.start_file("doc.kml", SimpleFileOptions::default())
            .unwrap();
        zw.write_all(b"<kml/>").unwrap();
        let trailing = SimpleFileOptions::default();
        zw.start_file("../../escape.txt", trailing).unwrap();
        zw.write_all(b"pwned").unwrap();
    });
    assert!(matches!(
        check(&p, &ArchiveLimits::default()),
        Err(KmzError::UnsafeEntryPath { .. })
    ));
}
