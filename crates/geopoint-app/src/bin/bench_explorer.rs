//! Measure the explorer's paged queries at 100 000 features: the number the
//! Phase 5 exit criterion was waiting for.
//!
//! The explorer shows one page of 100 rows at a time, so the question is not how
//! a 100 000-row DOM scrolls (it never exists) but how long a page takes to come
//! back from the index — especially at the far end, where a naive
//! `LIMIT/OFFSET` has to walk everything before it.
//!
//! Run with:
//!
//! ```text
//! cargo run --release -p geopoint-app --bin bench_explorer
//! ```

use std::time::{Duration, Instant};

use geopoint_app::Library;
use geopoint_core::store::{ExplorerFilter, ExplorerSort, Store};

const FEATURES: usize = 100_000;
const FOLDER_SIZE: usize = 1_000;
/// The window's page size; if this changes, the benchmark's numbers change with
/// it, which is why it is repeated here rather than imported from the front end.
const PAGE: usize = 100;
/// Runs per query: one page can be lucky, the median of five is the number.
const RUNS: usize = 5;

fn kml(features: usize) -> String {
    let mut text = String::with_capacity(features * 240);
    text.push_str(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <kml xmlns=\"http://www.opengis.net/kml/2.2\"><Document><name>100k field</name>",
    );
    for i in 0..features {
        if i % FOLDER_SIZE == 0 {
            if i > 0 {
                text.push_str("</Folder>");
            }
            text.push_str(&format!(
                "<Folder><name>Block {}</name>",
                i / FOLDER_SIZE + 1
            ));
        }
        let lon = -4.0 + (i % 800) as f64 * 0.01;
        let lat = -2.0 + (i / 800) as f64 * 0.01;
        text.push_str(&format!(
            "<Placemark id=\"f{i}\"><name>Feature {i}</name>\
             <description>Valve {i} on the gathering line</description>\
             <ExtendedData><Data name=\"ref\"><value>{i}</value></Data></ExtendedData>\
             <Point><coordinates>{lon:.4},{lat:.4},0</coordinates></Point></Placemark>"
        ));
    }
    text.push_str("</Folder></Document></kml>");
    text
}

fn filter(
    dataset: i64,
    sort: ExplorerSort,
    descending: bool,
    offset: usize,
    text: Option<&str>,
) -> ExplorerFilter {
    let mut filter = ExplorerFilter::new(dataset);
    filter.sort = sort;
    filter.descending = descending;
    filter.limit = PAGE;
    filter.offset = offset;
    filter.text = text.map(str::to_string);
    filter
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn measure(label: &str, mut run: impl FnMut() -> usize) {
    let mut times = Vec::with_capacity(RUNS);
    let mut rows = 0;
    for _ in 0..RUNS {
        let started = Instant::now();
        rows = run();
        times.push(started.elapsed());
    }
    times.sort();
    println!(
        "{label:<44} median {:>7.1} ms   best {:>7.1} ms   rows {rows}",
        ms(times[RUNS / 2]),
        ms(times[0]),
    );
}

fn main() {
    let root = std::env::temp_dir().join(format!("geopoint-explorer-bench-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let source = root.join("field.kml");
    let library_root = root.join("library");

    std::fs::write(&source, kml(FEATURES)).unwrap();
    let mut lib = Library::open(&library_root).unwrap();
    let imported = lib.import(&source, Some("100k field")).unwrap();
    assert_eq!(imported.features, FEATURES);
    println!("imported {} features\n", imported.features);

    let store = lib.store();
    let dataset = imported.dataset_id;

    // The default order, at the three places the user actually lands: the first
    // page, the middle and the last. The last is the one that would stall if
    // paging were naive.
    for (label, offset) in [
        ("page 1, name order (offset 0)", 0),
        ("middle page, name order (offset 50,000)", 50_000),
        ("last page, name order (offset 99,900)", FEATURES - PAGE),
    ] {
        measure(label, || {
            store
                .explorer_page(&filter(dataset, ExplorerSort::Name, false, offset, None))
                .unwrap()
                .rows
                .len()
        });
    }

    // The expensive order: area is a measured column, and every feature is a
    // point, so the tie-break against id does the work.
    measure("page 1, area order, descending", || {
        store
            .explorer_page(&filter(dataset, ExplorerSort::Area, true, 0, None))
            .unwrap()
            .rows
            .len()
    });

    // A filter that matches one row, then one that matches all of them: the
    // count query and the row query both have to run.
    measure("filter matching 1 row", || {
        store
            .explorer_page(&filter(
                dataset,
                ExplorerSort::Name,
                false,
                0,
                Some("99999"),
            ))
            .unwrap()
            .rows
            .len()
    });
    measure("filter matching every row", || {
        store
            .explorer_page(&filter(
                dataset,
                ExplorerSort::Name,
                false,
                0,
                Some("gathering"),
            ))
            .unwrap()
            .rows
            .len()
    });

    // The filter menus: one query per open, not per page.
    measure("facets (types and folders)", || {
        let facets = store.explorer_facets(dataset).unwrap();
        facets.types.len() + facets.folders.len()
    });

    // The bound the window pays for: one page of rows, whatever the dataset.
    let page = store
        .explorer_page(&filter(
            dataset,
            ExplorerSort::Name,
            false,
            FEATURES - PAGE,
            None,
        ))
        .unwrap();
    println!(
        "\ntotal {} · page offset {} · {} rows · 100 rows is {}% of the result set",
        page.total,
        page.offset,
        page.rows.len(),
        (PAGE as f64 / page.total as f64) * 100.0
    );

    // What the v6 migration pays on an existing 100k index: one pass over the
    // geometry table, no source file. Reopened from disk so the number includes
    // reading the cached rows back.
    drop(lib);
    let mut reopened = Store::open(&library_root.join("library.db")).unwrap();
    let started = Instant::now();
    reopened.remeasure_cached().unwrap();
    println!(
        "re-measure 100k cached areas (the v6 migration cost): {:.1} ms",
        ms(started.elapsed())
    );

    let _ = std::fs::remove_dir_all(&root);
}
