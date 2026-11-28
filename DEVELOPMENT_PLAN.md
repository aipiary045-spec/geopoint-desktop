# GeoPoint — Development Plan

**Status:** Phase 2 complete in the core; Phase 3 partial (map, shapes, selection); Phase 4 and 4B
partial; Phase 5 complete in the core (paged, measured explorer and WGS84 area within 0.1% of
GeographicLib); Phase 6 partial (exports are cancellable and report progress; the files have not been
opened in Excel, a GIS tool or a PDF reader); Phase 7 not started. The shell type-checks for Windows but has never opened a window, and a
browser demo mode now exercises the map, area preview and search from a small fictional dataset; the window's preview is the export-ready selection itself.
Nothing verified on Windows, in Google Earth, or with real KMZ files.
**Rule of engagement:** one phase at a time, each phase ends with evidence (tests run, numbers
measured, limitations written down), and no phase starts until the previous one's exit criteria are met.

---

## 0. Phase status

| Phase | Scope | Status |
|---|---|---|
| 0 | Architecture, stack evaluation, GDAL packaging risk, preservation strategy, documentation | **Complete** — this plan, `PROJECT_ARCHITECTURE.md`, `TECHNICAL_DECISIONS.md` (24 ADRs) |
| 1 | Tauri foundation, React shell, navigation, local database, storage root | **Built, never run** — six commands, a React shell, app-data storage root and Windows bundle config exist and type-check for Windows. The build VM has no WebKitGTK/GTK headers and the account is not root, so no window has been opened here. A browser demo mode covers the read path. |
| 2 | KMZ import, preservation, indexing, multiple datasets | **Complete in the core** — streaming ingest, schema v4 index (sibling order, document elements, cached measurements), ZIP safety limits, capability report. 100k features: 69 MB peak, 6.2 s (v3 measured 5.0 s before the measurement columns). 400k: 258 MB, 21 s before caching, not re-measured. No real KMZ has been tested. |
| 3 | Map, dataset layers, feature inspection | **Partial** — MapLibre basemap with an offline grid mode, `map_shapes` viewport query with zoom LOD and a truncation count, radius/drawn area selection, search fly-to, a click-through feature inspector and a browser demo dataset. No density grid or tile proxy. |
| 4 | Geographic search: GPS, address, radius, polygon, extraction | **Partial** — radius and polygon selection are exact and benchmarked (270 ms and 153 ms at 100k hits); a typed point now sets the radius centre from the Area panel (decimal, degrees-minutes, DMS, hemisphere letters before or after, either order), parsed by `src/coords.ts` with 27 vitest cases; address lookup is a single-shot Nominatim-compatible client (ADR-024) with ≥1 s spacing persisted across restarts, a 30-day disk cache in `cache/geocode.db`, ODbL attribution, a configurable endpoint and 18 tests behind a fake transport; device GPS not started |
| 4B | **KMZ subset export** — new standalone KMZ from a search result, validated by re-import | **Done for the core** — standalone KMZ written from the index with folders, sibling order, resources and unknown elements preserved, validated by re-import; optional clip-to-region with containment validation. Convex regions only. |
| 5 | Data Explorer, filtering, measurements | **Complete in the core** — area/length measurement is cached per feature and shown in the preview, explorer and inspector in the unit the reader picks (m, km, ft, mi / m², ha, ac, km², sq mi), remembered in `prefs.json`; the explorer pages through the index with text, type and folder filters, six orders and row→map; `ExportSelection` is the single result set + measurement summary the KMZ, CSV, HTML and workbook writers consume. The explorer is paged rather than virtualised, by decision: 100 rows a page keeps the DOM at ~600 elements for any dataset, and a page of 100k costs 64 / 141 / 195 ms at offsets 0 / 50,000 / 99,900 (median of five; 34 / 69 / 99 ms on a quieter session). Area now uses WGS84 radii of curvature: a 0.01° square matches GeographicLib to 0.00001% at the equator and at 60°N, and schema v6 recomputes the cached areas of existing indexes (≈0.6–0.7 s per 100k features). No window has opened |
| 6 | Tabular and document exports: CSV, XLSX, PDF | **Partial** — a quoted CSV table, a one-page HTML summary, a six-sheet XLSX workbook written from `ExportSelection`, and a PDF report with selection parameters, measurement summary, a wrapped multi-page feature table and fidelity notes, read back by `lopdf` in tests. Export jobs now report feature counts and can be cancelled (100k workbook: progress ends at 100,000/100,000; cancelling at 50,000 returns in 0.47 s and leaves no file; 2.01 s, 304 MB peak allocation, 324 MB process peak). The remaining criterion is opening the four formats in Excel, a GIS tool and a PDF reader — that needs a Windows machine |
| 7 | Windows installer, packaging, upgrade testing | **Not started** — NSIS/MSI are configured (`currentUser`, embedded WebView2 bootstrapper) but never built, run, installed or upgraded; that needs a Windows machine. `RELEASE.md` now drafts the installation notes, SmartScreen guidance, data locations, manual backup/restore, known limitations and clean-VM install/upgrade/uninstall checklists, and states which of those behaviours are not implemented |

---

## 0A. The one journey that matters

Everything else is in service of this sentence:

> Pick a location on the map or type its coordinates, choose an area, and get a new KMZ containing
> all the data the original held for that area — with everything else left out.

It is one call, `Library::export_area(dataset, area, mode, output, provenance)`, and it is covered
by `crates/geopoint-app/tests/area.rs`:

| Promise | Where it is kept | Test |
|---|---|---|
| Area from coordinates or a drawn ring | `area::Area::{Circle, Polygon}` | `a_radius_around_coordinates_exports_everything_inside`, `a_drawn_polygon_selects_the_same_way` |
| Only what is inside | selection runs before export; outside features never reach the writer | both above, plus `assert!(!kml.contains("Far field"))` |
| Everything the original held for those features | names, descriptions/CDATA, `styleUrl`, `ExtendedData`, style definitions, ancestor and nested folders, folder metadata, `files/icon.png` | same test, one assertion per category |
| A file Google Earth can open | written as a standalone `.kmz` with `doc.kml` and resources at their original paths | `has_entry(&out, "files/icon.png")` |
| Proof it is intact | re-imported and diffed before the summary returns | `summary.validation_ok` |
| Nothing left to guess | `NothingSelected` when the area is empty; `clipped_away` and warnings when clipping removes geometry | `an_area_with_nothing_in_it_says_so` |
| Know before writing | `preview_area` returns the exact count plus up to five names and an unnamed count, writing no file | `a_preview_counts_the_area_and_names_a_few_features`, `a_preview_caps_the_sample_and_counts_unnamed_features` |
| Know how much land and road | `preview_area().totals` gives polygon area (holes subtracted), line length and geometry counts, read from measurements cached at import | `a_preview_reports_land_area_and_road_length`, `cached_totals_match_the_geometry` |
| Know what you got | `ExportSummary::totals` is measured on the re-imported file, so it describes the export, not the selection | same test compares preview totals with export totals |
| Pick the centre by typing it | `parseCoordinates` returns the same `lon`/`lat` pair a map click sets, so the field and the map share one centre | `src/coords.test.ts`, 27 cases; the field itself has never been used, because no window has opened here |

**The one decision the user must make:** features that *cross* the boundary. `ExportMode::WholeFeatures`
(default) keeps them complete, so the file can contain geometry slightly outside the area — no data is
lost. `ExportMode::ClipToArea` cuts them to the boundary, so the file is strictly the area, at the cost
of losing the outside parts. Neither is silently chosen; the mode is an explicit argument.

**What this journey still lacks:** device GPS, and any use of the window. The map, the coordinate
field, the address field, the "features in this area" preview with totals, the saved areas and the
export buttons all exist and type-check, but no window has opened on this machine, so none of them has
been used by a person. The data path itself is done and tested. Address lookup has been exercised
through its real transport once (one live request, see the progress log) but never from the UI.

---

## 1. Environment decisions before Phase 1 starts

Phase 0 ran on a Linux VM with no Rust, no GDAL and no Windows SDK. **Phase 1 needs a real Windows
machine.** Required, and to be confirmed by the developer/owner before any code is written:

* Windows 10 21H2+ or Windows 11 x64.
* Visual Studio 2022 Build Tools with "Desktop development with C++" (MSVC linker + C compiler for
  bundled SQLite).
* Rust stable ≥ 1.90 (Tauri 2.12 MSRV), `x86_64-pc-windows-msvc` target.
* Node 22 LTS or newer, and a package manager (npm or pnpm — pick one and keep the lockfile).
* WebView2 runtime (present by default on supported Windows versions).
* At least 20 GB free disk for build artefacts and the large-fixture tests.

If development must continue in a Linux container, the app can be *developed* there (Rust compiles,
tests run head-less, front end builds) but **cannot be verified end to end** — the installer and
WebView2 behaviour are Windows facts. That limitation must be reported, never glossed.

---

## 2. Phase 1 — Foundation

**Goal:** a running Tauri app with the seven-screen shell, a real database, a configurable storage
root, and the CI checks that keep later phases honest.

### Work

1. Scaffold: `src-tauri` (Rust, workspace with `core` crate + Tauri app crate), `src` (React 18 + TS +
   Vite), `maplibre-gl`, router, a small state layer. No UI framework beyond Tailwind and a few
   unstyled accessible primitives — keep the dependency count low.
2. Storage root resolution: default `%APPDATA%\GeoPoint`, overridable in Settings, created with a
   writability probe, path recorded in `config.json`.
3. Database: `rusqlite` (bundled), migration runner with `user_version`, WAL, `busy_timeout`, one
   writer thread, reader pool. Create the Phase 0 schema (dataset, selection, jobs, logs) and prove
   `rtree` is available with a test that creates a virtual table and queries it.
4. IPC skeleton: typed commands, error type (`thiserror`) with stable codes mapped to UI messages, job
   registry with cancellation tokens, throttled progress events, one working demo job (e.g. a
   cancellable filesystem scan) to prove the plumbing.
5. App shell: sidebar navigation for Dashboard, Map Explorer, KMZ Library, Geographic Search, Data
   Explorer, Export Center, Settings; empty states that explain what to do next; a status bar showing
   job activity and storage footprint.
6. Logging: rotating file log under `logs/`, level configurable, no data contents in logs by default.
7. CI on the Windows runner: `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test`,
   `cargo deny check` (licences + advisories), front-end typecheck, lint, build, and a Tauri debug
   build. Generate `THIRD_PARTY_NOTICES.md` (ADR-017).

### Exit criteria

* `npm run tauri dev` launches on Windows 10 and Windows 11, all seven routes render, no console errors.
* A test proves the storage root is created, is relocatable, and that the app reports a clear error for
  a read-only or full target.
* A test proves `rtree` queries work and that migrations apply from empty and re-apply idempotently.
* A cancellable job runs, reports progress, and stops within 250 ms of cancellation.
* `cargo deny` passes and the notices file is generated.
* Installer not required yet, but `tauri build --debug` succeeds.

### Risks specific to this phase

WebView2 feature variance (verify MapLibre renders on Win10 21H2 with GPU disabled); Tailwind/TS
config churn (freeze tooling versions in the lockfiles).

---

## 3. Phase 2 — KMZ management (the critical phase)

**Goal:** import KMZ/KML safely, preserve everything, index what we can, report what we cannot, support
several datasets. This phase decides whether the product keeps its main promise.

### Work

1. **Archive layer** (ADR-003): streaming SHA-256 copy into `originals/`, atomic rename, read-only,
   dedup by hash, integrity verification command.
2. **Safe ZIP reader**: entry count/ratio/total caps enforced on decompressed bytes, `enclosed_name`
   checks, symlink/encryption rejection, path-depth caps, per-entry error isolation. Unit tests built
   around malicious fixtures (bomb, slip, symlink, encrypted, 100k empty entries).
3. **Streaming KML parser** (ADR-002/004): `quick-xml` event loop, DTD rejection, namespace handling,
   encoding detection and conversion, CDATA, `gx:` extensions, multiple `.kml` entries, node tree with
   byte offsets, payload blobs for `<coordinates>`, per-element error isolation, cancellation checks.
4. **Models and index**: `feature`, `folder`, `geometry` (WKB), `attribute`, `resource`, `undecoded`,
   R\*Tree population, bbox/centroid computation from actual geometry.
5. **Import job**: staged import with checkpoint, progress with phase/ETA, cancel + rollback, resume
   after crash, import report generation and display.
6. **KMZ Library UI**: dataset list, footprint, status, counts by geometry type, per-dataset import and
   fidelity report, re-index, remove (with a clear statement that removing the index keeps the archive
   until the user opts to delete it), integrity verify.
7. **Round-trip harness**: re-emit a dataset from its raw slices and compare structure against the
   original (element names, ordering, attributes, text, ids) — the test that proves preservation.
8. **Fixture generators**: synthetic KMZ builders producing nested folders (12 levels), mixed
   geometries, `ExtendedData` + `SchemaData` + `<Schema>`, inline styles and `StyleMap`, icons,
   `TimeStamp`/`TimeSpan`, `gx:Track`, unknown namespaced elements, CDATA descriptions, UTF-16 variant,
   and deliberately malformed variants. Sizes 1 MB / 10 MB / 100 MB / 250 MB / 500 MB generated on
   demand, **not committed** (keep the repository and checkpoints small).

### Exit criteria

* All malicious fixtures are rejected with a specific, user-readable reason; nothing is written outside
  the dataset root; no partial archive is left behind.
* The round-trip harness passes on every fixture, including unknown elements and 12-level nesting.
* A dataset can be deleted and fully re-indexed from `originals/` with identical query results
  (row counts, hashes of ordered feature ids, geometry WKB hashes).
* An interrupted import leaves no visible dataset; re-running it succeeds.
* The document-assembly writer (pruned folder projection, style/schema closure, namespace closure,
  resource copy) exists as a library with unit tests, because the round-trip harness consumes it. It
  is *not* yet wired to a search result set — that is Phase 4B.
* Measured numbers reported for 100 / 250 / 500 MB fixtures on real hardware: import wall time, peak
  RSS, `library.db` growth, archive size, decoded XML size, features/second. **These are reported as
  measurements, not targets.**

### Performance targets (to be validated or revised with the measurements above)

| Fixture | Target import time | Target peak RSS |
|---|---|---|
| 100 MB | ≤ 90 s | ≤ 600 MB |
| 250 MB | ≤ 4 min | ≤ 900 MB |
| 500 MB | ≤ 10 min | ≤ 1.5 GB |

If the 500 MB target is missed, the response is a documented design revision (offer
"preservation-first" mode: archive + lazily indexed features), not a quietly relaxed target. A 500 MB
KMZ can contain hundreds of millions of coordinate pairs; the honest promise is bounded memory,
cancellation and a progress number, not instant import.

### Data-integrity gate (blocks Phase 3)

No dataset may reach `ready` unless: archive hash verified, decoded XML fully consumed without a
fatal parse error, every element accounted for as either modelled or recorded in `undecoded`, and the
round-trip harness green for that dataset's structure.

---

## 4. Phase 3 — Mapping

**Goal:** explore data on an interactive map without loading it into the browser.

### Work

1. MapLibre integration with the basemap registry and the Rust tile proxy (ADR-010): OSM default with
   attribution and identifying User-Agent, disk cache, user-configured satellite URL, local
   MBTiles/PMTiles option, offline behaviour that degrades to a blank-but-labelled canvas.
2. `query_viewport` command: bbox + zoom + dataset filter + optional LOD, hard caps on features and
   payload, cursor pagination; WKB → GeoJSON in Rust.
3. Layers: points, lines, polygon fills/outlines, selection highlight, using `promoteId` and a small
   fixed layer count.
4. Density grid for low zooms, with a "zoom in to see features" affordance instead of a frozen map.
5. Feature inspector: click → full record from SQLite including attributes, folder path, times, raw XML
   slice; highlight; "zoom to feature"; copy coordinates.
6. Dataset layer control: per-dataset visibility, ordering, opacity, colour by geometry type; multiple
   datasets visible at once.

### Exit criteria

* Panning/zooming a 500 MB dataset stays interactive; p95 viewport command ≤150 ms; browser heap stays
  flat over a 5-minute pan session (measured, not assumed).
* No command returns unbounded data: caps are enforced and the UI states when it is showing a subset.
* Basemap attribution is always visible; disabling network leaves the app fully usable.
* Offline tile source renders correctly from a local file.

---

## 5. Phase 4 — Geographic search and extraction

**Goal:** select an area by GPS, address, radius or drawn polygon, and extract intersecting features.

### Work

1. Selection tools: click-to-centre, lat/lon entry with validation and multiple formats (decimal,
   DMS), radius presets (1/5/10/15/25/50/100 mi) plus custom value and unit, polygon draw/edit
   (add/move/delete vertices, close, undo), save/reopen/rename/delete selections.
2. Address search: Nominatim client per ADR-011 (single-shot, rate limiter, cache, attribution,
   configurable provider, coordinate fallback). **Built 2026-11-26** as ADR-024: `geocode.rs` in the
   app layer, transport injected, ≥1 s spacing persisted in `cache/geocode.db`, 30-day cache, ODbL
   attribution in the reply, endpoint from `prefs.json` → `geocode_endpoint`, failure text that sends
   the user to the coordinate field. Not done: reverse geocoding, Photon's response shape, and a
   Settings field for the endpoint.
3. Search execution: the two-stage pipeline of ADR-006, antimeridian handling, `inside`/`crosses`/
   `touches` classification, geodesic distances, cross-dataset search.
4. Results: whole original geometry by default (ADR-008), optional "portion inside" toggle, map
   highlight of results, counts by dataset and geometry type, result persistence as a saved selection
   result set.
5. Extraction: materialise a result set that later phases (Data Explorer, Export Center) consume
   without re-running the query.

### Exit criteria

* A hand-computed test set (points just inside/outside the radius, a line crossing it, a polygon
  containing the centre, a polygon entirely outside, a feature at the antimeridian) returns exactly
  the expected classifications.
* Distances match an independent geodesic calculation within 0.5 m at 100 km.
* A partially intersecting polygon is returned whole by default and the clipped variant is only
  produced when requested.
* Searching two datasets at once labels results by dataset.

---

## 5A. Phase 4B — KMZ subset export (primary feature)

**Goal:** turn a search result into a standalone, Google-Earth-openable KMZ that preserves the
original data, with an opt-in clipping mode and mandatory post-export validation. Full specification:
`KMZ_SUBSET_EXPORT.md`.

### Work

1. Result-set object: immutable feature-id set + dataset ids + geometry mode, produced by Phase 4 and
   consumed by the writer and the Export Center. Never re-runs the query.
2. Writer core (started in Phase 2 for the round-trip harness): pruned folder projection, raw-slice
   emission, style/schema closure, namespace closure, deterministic output.
3. Resource closure and path preservation: classify every href, copy from the read-only original,
   relocate only unsafe paths, hash and record; per-file and total caps.
4. Container writer: `doc.kml` first, Deflate/Stored, no absolute paths, UTF-8, size guards, atomic
   `.part` → rename write.
5. Clip mode: LAEA clip, degenerate-part removal, 7-decimal output, altitude interpolation, optional
   `GeoPoint:Clipped` tag, original-vs-clipped measurement reporting.
6. Standalone policy: `NetworkLink` drop/inline, `file:///` and `http(s)` classification, overlay and
   `Model` resource copying.
7. UI: the export dialog of §2.1, native save dialog, remembered directory, progress, cancel, result
   summary, report view, "Open folder" and "Open in Google Earth" actions.
8. Self-validation: container check → real re-import into a scratch dataset → structural diff →
   classification report → cleanup.
9. Google Earth Pro compatibility checklist (`KMZ_SUBSET_EXPORT.md` §11) executed and recorded.

### Exit criteria

* Every row of the §13 test matrix passes, including 12-level nesting, style closure, unknown
  namespaces, description-embedded balloon images, and both whole and clipped modes.
* Whole-geometry exports are proven byte-identical in coordinate text to the source.
* Exports open in Google Earth Pro with correct folders, icons, balloons, `ExtendedData` and complete
  crossing polygons; the checklist is recorded with any failure listed as a limitation.
* An export copied to a different directory, with networking disabled for local resources, still
  renders.
* Cancelling leaves no `.part` file and an unchanged destination; the original archive hash is
  unchanged before and after.
* Measured export times for 10k and 100k features, reported honestly.

---

## 6. Phase 5 — Data Explorer and measurements

**Goal:** search, sort, filter and inspect results; compute and display all requested measurements.

### Work

1. Results grid: virtualised, server-paginated (`LIMIT/OFFSET` or keyset), columns for name,
   description, dataset, folder path, geometry type, distance, area/length, time, and dynamic attribute
   columns discovered from the result set.
2. Filtering: text (name/description), attribute key/value filters, geometry type, folder subtree,
   distance range, has-time; sortable by every displayed numeric/text column.
3. Row → map highlight, map → row sync, multi-select with aggregate statistics.
4. Measurements panel per ADR / architecture §7.6: distance between two points, centre-to-feature
   distance, polygon acreage, square miles, perimeter, union vs sum of selected areas, area inside the
   boundary. Unit switcher: mi, ft, km, m, acres, sq mi, ha.
5. Explicit labels for straight-line vs (not available) road distance, and a note on geodesic method.
6. Export-ready state: the current result set + measurement summary is a first-class object the
   Export Center can consume.

### Exit criteria

* Grid handles 100k result rows with virtualised scrolling and no layout stalls (measured).
  **Closed 2026-11-26 by paging instead of virtualising**, with the DOM bounded at 100 rows and
  first/middle/last pages measured at 64 / 141 / 195 ms (34 / 69 / 99 ms on a quieter session).
* Every filter and sort combination is parameterised SQL (no string-built SQL) and covered by tests.
* Area of a known parcel compared against an authoritative value within 0.1% (documented source).
  **Met 2026-11-26:** a 0.01° square matches GeographicLib 2.1 to 0.00001% at the equator and at
  60°N, after `ring_area` moved to WGS84 radii of curvature; tests assert 0.1%.
* Unit conversions round-trip correctly and are covered by table-driven tests.

---

## 7. Phase 6 — Tabular and document exports

**Goal:** CSV, XLSX and PDF exports that preserve what they can and report what they cannot. (KMZ
subset export moved to Phase 4B: it is a primary output, and its fidelity requirements are stricter
than any tabular format can meet.)

### Work

1. Export job framework: cancellable, progress, sidecar fidelity report, output naming, collision
   handling, "open containing folder" action.
2. CSV: streamed, UTF-8 with BOM option for Excel, WKT geometry, lon/lat, folder path, measurements.
3. XLSX (`rust_xlsxwriter`): sheets for features, attributes, folders, selection metadata, measurement
   summary, import/export reports; typed cells, frozen headers, autofilter, sensible widths.
4. Reuse the Phase 4B export job framework (progress, cancel, atomic write, fidelity report, reported
   classifications) so all formats behave identically.
5. PDF (`printpdf`): report with selection parameters, measurement summary, feature table (chunked),
   map snapshot rendered from the current view, and the fidelity report. **Phase 6 starts with a
   half-day spike** proving tables, page breaks and an embedded image before the layout is committed.
6. Fidelity reporting per format and per export, shown in the UI and stored beside the file.

### Exit criteria

* All four formats open correctly in their target applications (Excel, GIS tool, PDF reader) — verified
  by inspection, and where possible re-imported into GeoPoint. **Open:** no file has been opened in
  Excel, Google Earth or a PDF reader; this needs a Windows machine.
* A 100k-feature export completes without OOM and reports progress; cancellation leaves no partial file
  presented as complete. **Met 2026-11-26:** progress ends at 100,000/100,000, the workbook peaks at
  304 MB allocated / 324 MB RSS, and cancelling halfway returns in 0.47 s with no file left.
* Every export states what it omitted.

---

## 8. Phase 7 — Release

**Goal:** a signed-or-documented Windows installer that installs, upgrades and uninstalls cleanly.

### Work

1. NSIS `-setup.exe` with `currentUser` install, `embedBootstrapper` WebView2 mode, `bundleVCRuntime`,
   icons, version metadata, licence/attribution page (ADR-016).
2. Data-directory separation verified: install, uninstall and reinstall never touch user data.
3. Upgrade test: install v1, import a dataset, install v2 over it, verify data intact and migration
   applied once with a pre-migration backup. Downgrade refused.
4. Dependency audit for the shipped binary: no missing DLLs on a clean Windows VM (test on a machine
   without Rust/VS/Node).
5. First-run experience: storage root creation, basemap consent, brief tour of import → search →
   export.
6. Documentation: install notes, SmartScreen/Smart App Control guidance, backup/restore, data
   locations, known limitations.
7. Optional (CI): MSI artefact, portable ZIP, checksums.

### Exit criteria

* Clean-VM install on Windows 10 22H2 and Windows 11 succeeds; app launches and imports a fixture.
* Uninstall leaves user data unless explicitly chosen; reinstall reconnects to it.
* No SmartScreen-triggered *failure* (a warning is documented; a block on Smart App Control is
  documented as a known limitation).
* Installer size, launch time and idle memory measured and reported.

---

## 9. Test strategy

### Layers

* **Unit (Rust).** Parser events per KML construct; ZIP limit enforcement; coordinate parsing and
  lon/lat ordering; geodesic distance/area against known values; projection round-trips; SQL builders;
  export cell formatting; cancellation checks.
* **Property/fuzz.** The KML parser is the highest-risk surface: `cargo-fuzz` targets for the XML
  reader and the ZIP entry reader, asserting no panic and bounded memory. Also a round-trip property:
  parse → emit → parse is structurally stable.
* **Integration (Rust).** Import fixtures into a temp store; assert counts, hashes, `undecoded`
  contents; delete index and rebuild; interrupt and resume; export and re-import.
* **Front end.** Vitest for pure logic and formatting (units, measurement display); no heavy DOM
  testing. Manual/scripted verification on Windows for WebView2-specific behaviour.
* **Manual GIS validation.** Compare a handful of real datasets in GeoPoint against QGIS/Google Earth:
  feature counts, bounds, a few areas and distances. This is the only way to catch "we parsed it
  differently from everyone else" errors.

### Fixtures

Generated on demand by a script (committed) into an ignored directory (not committed), covering:
clean minimal, nested-depth, mixed geometry, extended data/schema, styles/stylemap, times/gx:track,
resources/icons, unknown namespaces, UTF-16, malformed coordinates, truncated XML, zip bomb, zip slip,
symlink entries, encrypted entries, empty placemarks, antimeridian-crossing polygon, polar area, and
the size ladder 1/10/100/250/500 MB. Real user data is used for the final acceptance pass only, in a
local store outside the repository.

### What will never be claimed without evidence

Import throughput, memory ceilings, viewport latency, installer size, clean-VM behaviour, and "works
on Windows 10" are all reported only with the run that produced the number, on named hardware and OS
build.

---

## 10. Definition of done (every phase)

1. Code merged with tests that cover the new behaviour, including its failure paths.
2. `cargo fmt`, `clippy -D warnings`, `cargo test`, `cargo deny`, front-end typecheck and lint pass.
3. The phase's own exit criteria demonstrated, with the commands and outputs recorded.
4. Documentation updated: architecture or decisions changed, plus the user-facing help text.
5. A short honest report: what was built, what was measured, what was not verified, what changed in the
   plan, and the next phase's first step.
6. No user data modified or deleted by the work itself; any migration has a tested backup path.

---

## 11. Sequencing dependencies

```
Phase 1 (shell + db + jobs)
   └─ Phase 2 (archive, parser, index)  ← critical path, decides the product
        ├─ Phase 3 (map, viewport queries)
        │     └─ Phase 4 (search + extraction)
        │           ├─ Phase 4B (KMZ subset export)  ← primary purpose, do not defer
        │           └─ Phase 5 (explorer + measurements)
        │                 └─ Phase 6 (tabular + PDF)  ─┐
        └──────────────────────────────────────────────┴─ Phase 7 (installer, release)
```

Phase 2 must not start before the Phase 1 job/cancellation plumbing exists (an uncancellable importer
is worse than none). Phase 3 must not start before `query_viewport` exists, or the map will grow a
"load everything" code path that later has to be removed. Phase 4B must not start before the writer
core and the round-trip harness from Phase 2 are green — exporting a structure we cannot yet verify
would be guessing, not engineering.

---

## 12. Immediate next steps (start of Phase 1)

1. Confirm the Windows development machine and toolchain (§1) — this is a hard prerequisite, not a
   formality, because nothing in Phase 0 could be verified on Windows.
2. Scaffold the Tauri workspace and Vite front end; get an empty window with the seven routes.
3. Implement storage root resolution + `config.json` + logging.
4. Implement the migration runner and the Phase 0 schema; add the `rtree` availability test.
5. Implement the job registry, cancellation and throttled progress with a demo job.
6. Turn on CI (`cargo deny`, clippy, tests, typecheck) so every later phase inherits the checks.
7. Report back with the first measurements: debug build size, cold start time, idle memory.

---

## 13. Progress log

### 2026-11-24 — Phase 2 spike (partial; Linux; no UI)

**Built** in `crates/geopoint-core` (Tauri-free, so it can be tested head-lessly):

* `kmz.rs` — KMZ reader that selects the document the way Google Earth does (first `.kml` entry),
  accepts a bare `.kml`, enforces a size ceiling and rejects `DOCTYPE` before any content is trusted.
* `tree.rs` — lossless node tree over `quick-xml`, with exact byte spans per element, namespace
  declarations, attribute order, CDATA text decoding, folder/feature index, `ExtendedData` and
  `SchemaData` extraction, polygon rings, `gx:Track`, time primitives, bounds.
* `export.rs` — subset KMZ writer: pruned folder projection, ancestor retention, folder metadata kept,
  `styleUrl`/`schemaUrl` transitive closure, namespace closure, resource closure with path
  preservation and relocation of unsafe paths, `doc.kml` written first, atomic `.part` → rename,
  source hash asserted unchanged, warnings for non-portable constructs.
* `validate.rs` — re-parses the export and diffs it against the source selection (name, description,
  address, geometry type, coordinate text, polygon rings, attributes, folder path, style, times, id).

**Verified** — `cargo test`: 21 tests pass (9 unit, 12 integration); `cargo clippy --all-targets -- -D
warnings` clean; `cargo fmt --check` clean. Covered: all-features and single-feature exports, 3-level
folder nesting with folder descriptions, style + `StyleMap` + `Schema` closure, byte-identical
resources, preserved relative paths, unknown namespace prefixes declared on the output root,
byte-identical coordinates, `NetworkLink`/overlay omission with warnings, clean validation round trip,
validation catching a tampered export, original file unchanged, no `.part` left behind, empty
selection rejected.

**Defects the tests caught** (both would have shipped silently): parent links were never written, so
ancestor retention produced empty documents; and `schemaUrl` is an *attribute* on `<SchemaData>`, not
an element, so the schema was never re-emitted.

**Not done in the spike, still required for Phase 2:** SQLite index and R\*Tree (spike uses in-memory
structures); true streaming ingest (the spike loads the decoded document into memory behind an 8 GiB
ceiling); ZIP safety limits (entry counts, ratios, symlinks, path traversal) beyond the size guard;
resource relocation edge cases including ZIP64; the import report UI; the large-fixture ladder
(100/250/500 MB).

**Not verified anywhere yet:** Google Earth Pro rendering, Windows build, WebGL map behaviour.

### 2026-11-24 (later) — ZIP safety, SQLite index, first real measurements

**Added**

* `kmz.rs` — `ArchiveLimits` + `check_archive`: entry-count cap, per-entry ceiling, total-expansion cap,
  compression-ratio cap with a grace window for small files, `enclosed_name` path-traversal rejection,
  symlink rejection. Checked before any entry is read; the KML read path also caps the bytes it
  actually consumes.
* `store.rs` — SQLite index via `rusqlite` with `bundled` SQLite (no external DLL): dataset, folder,
  feature, geometry, attribute tables plus an `rtree` bbox table; bbox prefilter query, attribute
  lookup, schema version. Verified that the bundled build has R\*Tree working (the query returns
  correct overlaps; this was checked by test, not assumed).
* `gen_fixture` and `bench_import` binaries for scaling work.

**Tests:** 32 pass (14 unit, 12 subset export, 6 hostile-archive). `clippy -D warnings` clean,
`cargo fmt --check` clean.

**First measurements** (this Linux VM: 2 vCPU, 3 GB RAM, release build; 100 000 synthetic features,
nested folders, polygon with a hole, `ExtendedData`, style, icon):

| Metric | Value |
|---|---|
| KMZ archive | 3.08 MB |
| Decoded KML | 65.46 MB (21× — synthetic text, real files with imagery compress less) |
| Nodes in tree | 1 402 209 |
| `read_kml` | 147 ms |
| `Document::parse` | 1 022 ms |
| feature index | 757 ms |
| SQLite import | 3 718 ms |
| **total ingest** | **5 645 ms** |
| `library.db` | 54.7 MB (≈547 B/feature) |
| **peak RSS** | **726 MB** |

**What this proves, and what it rules out.** Peak RSS is ≈11× the decoded document size, because the
node tree holds three `String`s per element and the document is held whole in memory. Linear
extrapolation: a 500 MB KMZ at this ratio (≈10 GB of KML) would need on the order of 100 GB of RAM,
and even at a realistic 5× ratio it would need several GB. **The current in-memory design cannot meet
the 500 MB requirement.** That is a measured fact, not a worry, and it makes the next step
non-optional rather than discretionary.

### 2026-11-24 (later still) — streaming ingest replaces the node tree for imports

`ingest.rs` maps the extracted `doc.kml`, walks it once with the same limits and DTD rejection, and
writes each placemark — together with its original markup — straight into SQLite. No node per
element is kept, so memory no longer scales with element count. The tree parser remains as the
reference implementation used by subset export and by the parity test.

**Tests:** 38 pass (14 unit, 12 subset export, 6 hostile archive, 6 streaming). `clippy -D warnings`
and `fmt --check` clean.

| Fixture | Path | Peak RSS | Ingest time | `library.db` |
|---|---|---|---|---|
| 100k features (65 MB KML) | tree (previous) | 726 MB | 5.09 s | 54.7 MB |
| 100k features (65 MB KML) | **streaming** | **69 MB** | 5.08 s | 121.7 MB |
| 400k features (263 MB KML) | **streaming** | **258 MB** | 21.0 s | 487.6 MB |

**Interpretation.** Peak memory is now ≈ the mapped file plus a small constant (69 MB at 65 MB KML,
258 MB at 263 MB KML), i.e. O(document size) rather than O(element count). That is a 10.5×
reduction at 100k features with no speed cost. The database roughly doubles because each feature's
original `<Placemark>` markup is stored — that is the price of lossless re-export, and it is a
deliberate trade, not an accident. Throughput is ~19 µs/feature and linear.

**Caveat on the RSS numbers:** they include the memory-mapped pages that were touched. Those pages
are file-backed and reclaimable, so real pressure is lower than the figure suggests; the figure is
reported as measured rather than adjusted.

### 2026-11-24 (end of day) — the writer now reads from SQLite

Ingest captures folder start tags, folder-level metadata (name, description, visibility, Region, …)
and the document's namespace declarations, so the index is a faithful source rather than a summary.
`export_dataset` rebuilds the KMZ from it: stored per-feature markup emitted verbatim, the folder
tree rebuilt and pruned to the ancestors of the selection, styles and schemas re-emitted whole,
namespace declarations restored, referenced resources copied at their original paths, `doc.kml`
first, `.part` → rename, and the source hash asserted unchanged afterwards.
`validate_dataset_export` re-imports the output through the same streaming ingester and compares
counts, names, geometry types, folder paths, attributes and stored markup.

**Tests:** 43 pass (14 unit, 3 database export, 8 streaming ingest, 12 subset export, 6 hostile
archive). `clippy -D warnings` and `fmt --check` clean.

| Run (100k features) | Result |
|---|---|
| export 500 selected features | 13–77 ms across runs, 6 folders kept, 16.7 KB, validated |
| export all 100,000 | 1.11 s, 1,100 folders, 3,081,886 B, validated |
| original archive | 3,082,120 B |

Round-trip size is within 234 bytes of the original archive, and re-import matches on every compared
property — the strongest evidence so far that the lossless claim actually holds.

### 2026-11-24 (schema v3) — sibling order and document-level elements

Both gaps above are closed. The index now records each container child's position: folders and
features carry a `position` column, folder metadata lives in `folder_item(folder_id, position, xml)`,
and document-level elements (`GroundOverlay`, `ScreenOverlay`, `NetworkLink`, `LookAt`, vendor
elements) live in `document_item(dataset_id, position, xml)`. Export merges the three streams per
container, so folders, placemarks and metadata come back interleaved exactly as in the source, and
elements GeoPoint does not understand are carried across as opaque markup. Validation now also
compares the document-level sequence and each folder's metadata sequence (ADR-023).

**Tests:** 43 pass, clippy and fmt clean. Re-measured on the 100k fixture: export of the whole
dataset 1.08 s, 1,100 folders, output 3,081,886 B and byte-identical to the earlier run; subset of
500 features 15 ms with 6 folders kept (the selection's ancestors only); validation of both passes.

A benchmark caught a real bug here: features were briefly sorted by `position`, which is
per-container, so a limited export picked one feature from each of 500 folders instead of 500
consecutive features. `position` now orders siblings within a container only; document order comes
from insertion order.

**Remaining gap.**

1. Resources are path-preserving only; relocation is not implemented, and a missing resource is a
   warning rather than an error.

Self-closing elements are captured too: the ingester handles empty XML events, so `<Style id="x"/>`
and `<Placemark/>` survive import and export.

**Next (in order)**

1. Capture document-level elements and sibling order, then require both export paths to agree on a
   fixture corpus.
2. The Tauri shell and the seven screens, then wiring a search result set to the writer (Phase 4B).
3. Real KMZ files remain the missing input: compression ratios, unusual dialects and Google Earth
   behaviour are all still unverified.

**Still unverified everywhere:** Google Earth Pro rendering, Windows/MSVC build, real-world KMZ
compression ratios (no real files available yet), and the 250/500 MB sizes — the ladder is blocked on
both the memory work and real fixtures.

### 2026-11-24 (selection) — radius and polygon search

`search.rs` answers the two selection gestures the product is built around. Both start with the
R\*Tree bounding-box prefilter and then run an exact geometry test per candidate, because a bbox hit
is not an intersection: a polygon corner can sit in the box and still miss the circle.

Semantics are "any overlap", matching the export rule of keeping whole geometries:

- a point counts when it lies inside the region;
- a line counts when any vertex is inside, or any segment crosses the boundary, so a line whose
  endpoints are both outside is still selected when it clips the area;
- a polygon counts when its edges cross the region, when the region lies inside its outline, and
  **not** when the region sits entirely inside one of its holes;
- a feature with no geometry is never selected — a bbox alone is not evidence of coverage.

**Measured on the 100k fixture (schema v3 database):**

| Gesture | Hits | Before batching | Batched |
|---|---|---|---|
| 2 km radius | 34,828 | 536 ms | **270 ms** |
| 20 km radius | 100,000 | 1.33 s | **581 ms** |
| polygon ≈ 4×4 km | 23,000 | 344 ms | **153 ms** |
| polygon ≈ 40×40 km | 100,000 | 1.26 s | **516 ms** |

Geometry for bbox candidates is now read in chunks of 400 ids per statement instead of one query
per feature; hit counts are identical, so this was pure overhead. The remaining cost is the
geometry test itself. The exactness tests (bbox-only feature, hole interior, crossing line, partial
polygon) are what protect the "never discard or invent a feature" promise.

**Tests:** 50 pass (14 unit, 7 selection, 3 database export, 8 streaming ingest, 12 subset export,
6 hostile archive). clippy and fmt clean.

### 2026-11-24 (application layer) — the library the shell will call

`crates/geopoint-app` holds every call the desktop shell needs, with no GUI dependency, so it can be
tested here. `Library` owns a root directory: `library.db`, `originals/`, `scratch/`, `exports/`.

- **Import** hashes the source, copies it to `originals/<sha256>.<ext>` through a `.part` file and a
  rename, then indexes the copy — never the user's file — and re-checks the stored hash afterwards.
  Re-importing identical bytes returns the existing dataset (`deduplicated: true`) without copying or
  re-indexing it.
- **Search** exposes the radius and polygon selections from `search.rs`.
- **Export** always reads the stored original, then re-imports the result and reports the validation
  outcome alongside the export.
- A `.kmz` whose bytes are not a ZIP is rejected with an explicit message instead of being parsed as
  XML.

**Tests:** 57 pass (50 core, 7 library). clippy and fmt clean.

**Not built here:** the Tauri shell. This VM has no WebKitGTK or GTK development headers and the
account is not root, so a Tauri build cannot be compiled or verified at all. Scaffolding it now would
add an unbuildable crate to the workspace, so the shell lands when it can be built; the application
layer is designed to keep that shell thin.

### 2026-11-24 (capability report) — what GeoPoint preserves but does not understand

The brief requires unsupported elements to be identified, not merely kept. Ingest now counts every
element outside the modelled subset, with the qname as written, and records the counts in
`unsupported_element(dataset_id, qname, count)`. Descendants of an unmodelled element are attributed
to it rather than reported separately, so `GroundOverlay` does not also produce `LatLonBox`, `north`
and `south`. The report reaches the application layer as `ImportSummary::unsupported` and
`DatasetInfo::unsupported`.

The list is curated: it covers the KML structures GeoPoint parses plus style internals and geometry
hints it deliberately carries. A name in the report means "preserved byte for byte, but GeoPoint
cannot display, filter or edit it", which is the honest framing.

**Tests:** 58 pass (14 unit, 9 streaming ingest, 7 selection, 3 database export, 12 subset export,
6 hostile archive, 7 library).

### 2026-11-24 (clipping) — Phase 4B's optional cut-to-area mode

Clipping is opt-in: `DatasetExportOptions::clip` defaults to `None`, so the normal export still
carries whole geometries. When set, each placemark's geometry is rewritten in place and everything
else in that placemark — name, description, `ExtendedData`, styles — is left byte for byte as it was.

* Lines are cut to the inside runs; a line that leaves and re-enters becomes a `MultiGeometry` of
  `LineString`s.
* Polygons are clipped with Sutherland–Hodgman, keeping holes that intersect the region.
* Points outside the region are dropped, and a feature whose geometry all falls outside is omitted
  and counted (`ExportReport::clipped_away`) instead of becoming an empty Placemark.
* `Model` and `gx:Track` are kept whole and counted in a warning: cutting them would mean inventing
  geometry.
* The region must be convex. A circle is polygonised to a 96-gon; a hand-drawn concave ring is
  refused with an error rather than clipped incorrectly.

A clipped export cannot be checked feature-for-feature, so `validate_clipped_export` re-imports the
file and verifies that **every coordinate lies inside the region** (1e-7° tolerance for nine-decimal
rounding) and that it still contains features.

Known limitations: clipped geometry loses altitude and per-geometry hints (`altitudeMode`,
`extrude`, `tessellate`) because it is regenerated; only convex regions are supported.

### 2026-11-24 (primary journey) — area export as one call

`Library::export_area` now encodes the app's purpose: area in, standalone KMZ out, validated. It wraps
selection (circle or drawn ring), the whole/clip choice and export-with-validation, and returns the
selected count alongside the export summary.

The new test suite asserts the preservation promise category by category — name, CDATA description,
`styleUrl`, `ExtendedData`, style definition, ancestor folder, nested folder, folder description and the
`files/icon.png` resource — and asserts that a feature outside the area does not appear at all.

### 2026-11-24 (selection preview) — what an area would export, before it exports

`Library::preview_area(dataset, area)` returns `AreaPreview { count, sample, unnamed }`: the exact
number of features the area selects, up to five names sorted for stable display, and how many of the
selected features have no name. It writes nothing.

Two deliberate choices: an empty area is `count: 0`, not an error, because the user is normally still
dragging; and the preview reads names through `Store::feature_names`, a name-only query, rather than
`export_features`, which would load every `raw_xml` in a wide area just to label five rows.

**Tests:** 86 pass (8 area, 8 library, 11 clipping, 18 selection/geometry, plus the core suites).

### 2026-11-24 (measurements) — area and length in the preview

`AreaPreview::totals` now carries `Totals { area_m2, length_m, polygons, lines, points }`, measured from
the indexed geometry rather than the raw markup, so a wide area does not re-read XML to produce numbers.

* **Length** is the sum of haversine segments on the WGS84 sphere.
* **Area** is a local equirectangular projection centred on each ring's mean latitude, with `inner`
  rings subtracted. At city and regional scales this is well under 0.1% off; it is not a geodetic
  computation and should not be quoted as one for very large or polar rings.
  **Superseded 2026-11-26:** the sphere radius was replaced by WGS84 radii of curvature, which moved
  this square from 1,236,431 m² to the geodesic 1,230,907 m²; the numbers below are the old ones.
* Polygon outlines are **not** added to `length_m` — that would double-count a parcel's boundary as road.
* Points count towards `points` and contribute no length or area.

**Tests:** 98 pass. The measurement suite pins a 0.01° square at the equator to 1.237 km² (0.5%), a
0.01° line to 1113.2 m (0.5%), checks area scaling by cos(latitude) at 60°, and checks hole subtraction
against independently computed ring areas. (The area pin was corrected in v6 to 1.2309 km², the
GeographicLib value, at 0.1%.)

### 2026-11-24 (preview cost + export totals)

**Preview cost on the 100k fixture** (`bench_preview`, 100k polygons, one dataset):

| Area | Hits | Selection | Names | Measure | Total |
|---|---|---|---|---|---|
| 2 km radius | 34,828 | 254 ms | 56 ms | 101 ms | **411 ms** |
| 20 km radius | 100,000 | 677 ms | 196 ms | 317 ms | **1.19 s** |

The first 2 km run took 675 ms and the warm run 411 ms, so the table above is warm-cache. Selection
still dominates; measurement is about a quarter of a wide preview. Caching per-feature totals at import
would remove it, and is worth doing only if a real dataset shows the drag feeling slow — no measurement
says it is yet.

**Export now reports what it wrote.** `ExportSummary::totals` comes from `ValidationReport::totals`,
which is measured on the **re-imported output**, not on the selection. That matters for clipping: a
clipped export reports the land and road inside the boundary, which is not the same as what was
selected. The tree-based `validate_subset` has no index, so its totals are `None`.

### 2026-11-24 (schema v4) — measurements cached at import

`feature` now carries `area_m2`, `length_m`, `has_polygon`, `has_line`, `has_point`, filled during the
insert itself from the parts already in hand. Previews read them with one SQL sum instead of parsing
geometry, and the values are checked against a geometry measurement in
`crates/geopoint-core/tests/measurements.rs`.

**What it cost and what it bought (100k fixture):**

| | Before | After |
|---|---|---|
| Import | 5.0 s / 69 MB | **6.2 s / 69 MB** (+24%) |
| Preview 2 km (34,828 hits) | 411 ms | **348 ms** |
| Preview 20 km (100,000 hits) | 1.19 s | **860 ms** |
| Opening a v3 index | — | **1.53 s once**, then 3.7 ms |
| Import with measurement skipped (lazy prototype) | — | 6.78 s, no faster |

**Correction after testing my own explanation.** I first blamed the +24% on re-parsing coordinates.
A lazy variant (measure on first preview, flagged per row) was built and measured: lazy import was
**6.78 s** against **6.75 s** inline, i.e. the measurement computation costs nothing. The overhead is
the five wider columns and their writes, which lazy mode still pays. Lazy mode was therefore removed
rather than kept as dead complexity, and the ~1.2 s difference from the older 5.0 s baseline comes from
other ingest work since then (capability reporting, extra columns), not from measuring.

The practical reading: caching costs about 1 s per 100k features at import and saves 60-330 ms on every
wide preview, which is the right trade for an interactive map but should be revisited if imports of
500 MB files feel slow.

**Migration:** opening a v3 index adds the columns and fills them from the indexed geometry, so nobody
re-imports to get the feature. `a_pre_v4_index_is_migrated_and_measured_on_open` proves it by dropping
the columns, setting `user_version` to 3 and reopening.

### 2026-11-24 (resources) — hrefs now point at what the export actually contains

Export kept every resource at its original archive path, but wrote hrefs through unchanged, so an href
like `files\icon.png`, `files/my%20space.png` or `./files/icon.png` was copied to `files/...` while the
markup still asked for something else. Hrefs are now resolved the way a reader resolves them
(backslashes, percent escapes, `.` and inner `..`), copied to the real entry, and **rewritten in the
output**; the report marks them `rewritten`.

`crates/geopoint-core/tests/resources.rs` covers each shape, checks the copied entries exist, checks
that an href needing no change is left byte-identical, and checks that a `..` escape or a missing entry
is reported with its href untouched. A third test re-imports the rewritten export and validates it.

Still missing from the resource design in `KMZ_SUBSET_EXPORT.md` §6.2: relocation of absolute/escaping
paths, hash-prefixed renames for illegal or colliding names, duplicate-entry handling, and size caps.

### 2026-11-24 (shell) — a window, a map, and a bounded viewport query

The core could import, preview and export, but nothing showed it. This entry adds the desktop shell:
`src-tauri/` (Tauri 2, its own Cargo workspace so the core never needs GUI system libraries) and
`src/` (React 18 + TypeScript + Vite + MapLibre GL). Five commands sit on top of `geopoint-app`:
`import_kmz`, `list_datasets`, `preview_area`, `export_area`, `map_points`. The window has a dataset
list, longitude/latitude fields, a radius slider, a click-to-centre map, the live preview (count, land
area, road length, a name sample) and one export button with an opt-in "cut geometry" switch.

The map needed an answer the index did not yet give. `Store::map_points(dataset_id, bbox, limit)` uses
the existing `feature_bbox` R*Tree to return **feature centres** — not geometry — capped at 3 000 per
viewport, joined only against `feature`. That keeps the promise in `PROJECT_ARCHITECTURE.md` §8 that the
web view never receives a dataset; full geometry with a zoom-dependent LOD is still the next step, so
the map currently shows where features are, not what they look like.

Verification, and what it does not cover:

* `npm run build` (tsc + vite) passes; the bundle is 1.2 MB, dominated by MapLibre.
* `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings` pass, including
  three new tests in `crates/geopoint-core/tests/map_points.rs` (viewport filter, cap, empty viewport).
* The shell was **type-checked**, not run: this VM has no WebKitGTK, so `cargo check` was aimed at
  `x86_64-pc-windows-gnu` using zig as the C compiler for bundled SQLite and a stub `windres` (link
  not needed by `check`). That proves the commands and config type-check against Tauri 2's Windows
  crates; it is **not** a Windows build, an installer, or a Google Earth test. Those need the user's
  laptop: `npm install`, then `npm run tauri dev` for the app and `npm run tauri build` for MSI/NSIS.
* The basemap is OpenStreetMap raster tiles, so the map needs a connection; layers, selection and export
  work offline, but the empty background does not. A tile cache through `geopoint://` (§9) is still open.

Known gaps this entry leaves: polygon drawing in the UI (the backend accepts `Area::Polygon` already),
per-dataset zoom memory, drawing lines and polygons rather than centres, CSV/XLSX export, and the
capability report is only surfaced as a count in the dataset row.

### 2026-11-24 (shapes) — the map draws geometry, and the area can be drawn

Two gaps closed. `Store::map_shapes` reads the indexed coordinate text, turns `outer`/`inner` roles into
polygon rings and every other role into a point (one coordinate) or a path, striding long parts down to
a vertex cap while keeping the last point and re-closing rings. The shell converts each part to GeoJSON
(`Feature` per part, so MapLibre filters by geometry type instead of parsing a GeometryCollection) and
the map now has fill, line and point layers over one source. A hole with no outer ring is drawn as a
path rather than dropped.

The area picker gained a **Draw area** mode: click to add corners, undo the last one, clear, and the
preview/export use `Area::Polygon` — the core already supported it. Radius mode is unchanged. Cutting a
drawn area to the boundary still requires a convex ring; the panel says so when the clip switch is on,
and the core refuses concave rings with a message instead of guessing.

Verification: `cargo test --workspace` 109 passed (3 new in `crates/geopoint-core/tests/map_shapes.rs`:
every geometry kind survives, long paths are strided with their end intact, viewport and feature caps
apply); clippy `-D warnings` and `fmt --check` clean; `npm run build` passes; the shell type-checks for
`x86_64-pc-windows-gnu`. **Still not run in a window** — the map layers, the draw tool and the export
button remain unclicked here.

Limits worth naming: 800 features × 160 vertices is a fixed cap, so a dense dataset at low zoom shows a
coarse approximation with no warning that it was truncated; there is no geometry LOD by zoom, no
threshold message, and polygon selection lives only in the UI state (it is not saved per dataset).

### 2026-11-24 (lod) — the map now admits what it is not showing

The fixed 800 × 160 cap from the previous entry could present a partial picture as a complete one.
`Store::map_shapes` now returns `MapShapes { shapes, matched }`, where `matched` is a `COUNT(*)` over the
same bbox query — counted, not fetched — and `truncated()` is simply `matched > shapes.len()`. The
viewport answer carries that count to the UI, which draws an amber "Showing 600 of 12 431 features in
view — zoom in for the rest." note over the map whenever it applies.

Detail now follows zoom instead of a constant: `lod_for_zoom` (in `geopoint-app::view`) picks 200/32 at
zoom < 5, 600/64 below 9, 1 200/120 below 12, and 2 500/240 above. The shell asks
`map_shapes_at_zoom`, so the policy has one home and is unit-tested rather than duplicated in the UI.

Verification: `cargo test --workspace` **113 passed** (new: a cap reports `matched` 4 with 2 returned and
`truncated()` true; zoom bands are monotonic; far/near expectations; NaN and infinity fall back to the
coarsest band); clippy `-D warnings` and `fmt --check` clean; `npm run build` passes; shell type-checks
for `x86_64-pc-windows-gnu`. The banner has **not been seen rendered** — no window here.

Honest edges: `matched` counts bbox overlaps, so it can exceed what is actually on screen near the edge
of the viewport; it counts features with geometry, not features or parts drawn; the note says "features
in view" which is slightly generous. There is still no way to page past the cap, and no density grid at
continent scale, so zooming out to a whole country shows a sample plus the warning.

### 2026-11-24 (search) — find a place by name, then put the area around it

The map could show where things are but not answer "where is Marston Vale?". The index gained an FTS5
table (`feature_fts`, external content over `feature.name`/`feature.description`, schema **v5**), a
one-statement build at the end of import, and `Store::search_features`, which returns name, folder path
and centroid, best match first, with every token treated as a prefix. The UI has a "Find a place" box
with a 200 ms debounce; clicking a hit switches to radius mode, re-centres the circle on it and flies
there at zoom 14.

Query safety: tokens are quoted, tokens shorter than two characters are dropped, at most eight are used
and `*` is stripped — so `"`, `*`, `AND`, `NEAR(` and `a -b` are treated as text rather than FTS syntax.
An empty query returns nothing instead of the whole dataset. Opening a v4 library runs
`INSERT INTO feature_fts(feature_fts) VALUES('rebuild')`, so nobody re-imports to gain search.

**Measured on the 100k fixture** (`/tmp/f100k.kmz`, names "Feature N"):

| Step | Before | After |
| --- | --- | --- |
| import | 6.2–6.8 s | **6.63 s** (6 627 ms), 71 MB peak, 147.6 MB db |
| search "feat" (matches all 100k, top 20) | — | 131 ms avg, 150 ms p95 |
| search "marston" (no matches) | — | 0.14 ms avg |

The first attempt inserted one FTS row per feature during streaming ingest and cost **9.18 s** (+2.4 s).
Replacing it with a single `INSERT ... SELECT` per dataset brought import back into its old band; the
FTS index adds **0.6 MB** to a 147 MB database. A pathological query that matches every feature is the
slow case at ~130 ms because `bm25` ranks all of them; typical selective queries are sub-millisecond.

Verification: `cargo test --workspace` **120 passed**, including 7 new in
`crates/geopoint-core/tests/text_search.rs` (prefix while typing, case-insensitivity, description hits,
punctuation/operator input, folder + coordinates on hits, limit and per-dataset isolation, v4 rebuild on
open); clippy `-D warnings` and `fmt --check` clean; `npm run build` passes; shell type-checks for
`x86_64-pc-windows-gnu`. The search box and the fly-to behaviour have **not been run** — no window here.

Edges: prefix matching means a query matches words starting with it, not inside them; results are
features only, not folder names; there is no hit highlighting on the map yet, and no keyboard
navigation of the result list. Deleting a dataset would leave FTS rows behind, because the external
content table has no delete trigger yet.

### 2026-11-24 (browser demo) — the map can be tried without Windows

The window still cannot open in this VM, so the front end gained a **demo mode** for the read path.
When `__TAURI_INTERNALS__` is absent, `src/api.ts` routes `list_datasets`, `map_shapes`,
`preview_area` and `search_features` to `src/demo.ts`, which answers from a 22-feature fictional
dataset around Sheffield (5 folders: villages, summits, paths, areas, heritage) using the same DTOs the
Tauri commands return. Selection, measurement, search and map filtering are re-implemented there in
TypeScript (circle containment for points, bbox overlap for geometry, spherical ring area, haversine
line length). Import and export stay guarded, because they need the Rust core.

Two defects the live browser run caught:

* The map was a **44 px sliver**: the panel is a fixed 340 px and the cloud browser viewport is 384 px
  wide, which also made `fitBounds` collapse (padding larger than the container). Below 760 px the
  layout now stacks the map above a scrolling panel, and `.map` has a minimum height.
* The amber selection outline **never drew on first paint**: the area effect ran before MapLibre's
  `load` created its sources, and `setSource` silently found nothing. A `mapReady` flag now gates that
  effect, so the outline appears with the first frame.

Verified in the cloud browser at 384×745 against the dev server: page and modules load, OSM tiles
return 200, 22-feature dataset lists, preview reads 15 features / 2.47 km² / 20.6 km for the default
2 km radius, search "moor" returns 5 hits across names, descriptions and folders, clicking
"Fern Moor Gate" flies to it and the preview drops to 8, and three map clicks in draw mode produce a
polygon with a 3-feature / 57.98 ha preview. Not verified: anything in the Tauri window, Google Earth,
Windows, or real KMZ data.

### 2026-11-24 (drawing) — trace the area, move a corner, count what really touches

Area drawing was corner-by-corner only. The draw tool now takes two gestures on the same button: a
**drag traces** the outline, sampling a point every 6 screen pixels and capping the ring at 2 000 points;
a press that never moves still adds a **single corner**. A press on an existing corner handle picks that
corner up and **moves it**; handles are a MapLibre circle layer hit-tested with `queryRenderedFeatures`,
so the hit test is on screen rather than in geometry. A traced ring gets about two dozen handles
(`stride = ceil(n / 24)`, each carrying its real vertex index), because one handle per point collapsed
into a chain of overlapping rings, and the outline is solid rather than dashed because MapLibre draws a
dash per segment, which turned a dense ring into chevrons. Panning is disabled while the draw tool is active
(dragging would fight the trace); wheel zoom and the arrow keys still work. Drawing moved from `click`
to `mousedown`/`mousemove`/`mouseup` because MapLibre only suppresses a click after its own pan
handlers have run, and those are off here.

The browser demo's preview counted any feature whose bounding box met the area's bounding box. The core
never did that: `search.rs` uses the R\*Tree box only as a prefilter, then runs segment/ring
intersection, point-to-segment distance for circles, and an area-inside-polygon containment check.
`src/demo.ts` now mirrors those rules, so a circle sitting in the corner of a line's bbox counts
nothing, a line crossing the area counts, and an area wholly inside a polygon counts.

Verified in the cloud browser: dragging a loop produced 80 corners and a 16-feature preview; sweeping
for the pointer cursor found a corner handle, and dragging it left the corner count at 80 while the
preview changed 16 → 18 (corner moved, no corner added); a plain click then produced 81. Demo math was
also checked directly against crafted cases: bbox-only circle → 0, circle on a line → 3, circle inside
the reservoir polygon → 1, empty area → 0, small polygon in the same gap → 0, polygon around
Millbrook → 4. Not re-run: the Rust workspace (no Rust changed), the Tauri window, Windows, real KMZ.

### 2026-11-24 (tracks) — `gx:Track` is geometry, not decoration

A GPS track keeps its positions in `gx:coord` children, not `<coordinates>`, so the index had no
location for it: the placemark was preserved verbatim and listed in the capability report, but it could
not be selected, measured, drawn, or included in an area export. That was the one part of the
"features come from your file" claim that did not hold.

Both index paths now read `gx:coord` (streaming ingest and the node tree). Each `<gx:Track>` becomes one
path part, so a `gx:MultiTrack` keeps its legs separate instead of gaining a phantom segment between
them; bounds are computed from those positions; import measures the track length; the map draws it as a
line; and area selection tests its segments, so an area that crosses the line between two track points
selects it. The markup is untouched: export still emits the original `<gx:Track>` with its `<when>`
times, and the re-import validation compares the same slices.

Verified with `cargo test --workspace`: **128 tests pass** (was 120), including 6 new in
`crates/geopoint-core/tests/track_features.rs` (bbox and length from a track, selection by a circle that
crosses between points, exclusion when the area is elsewhere, drawn as a line, MultiTrack legs not fused
— the fused case would be ~157 km instead of ~222 m, markup kept verbatim) and 2 new in
`crates/geopoint-app/tests/tracks.rs` (preview reports 1 feature and the whole ~1.33 km length for a
50 m circle, export validates and keeps `<gx:Track>`/`<when>`, nothing from outside the area). clippy
`-D warnings` and `fmt --check` clean. Not verified: Windows, a real KMZ, Google Earth.

Remaining gap at that point: `<Model>` and image overlays had no locatable geometry, so an area query
could not select them. `Model` was addressed in the next entry; overlays still cannot be selected.

### 2026-11-24 (models) — a model has a location, and the geometry writer stopped being copied

Reviewing the track change found one real defect and one duplicated idea:

* **Defect:** the two insert paths (`import_dataset` and `insert_feature_row`) numbered polygon ring
  parts differently, so for a placemark holding both paths and rings the `part` sequence could
  interleave them. Nothing in the fixtures did that, which is exactly why it survived.
* **Duplication:** geometry insertion, part ordering and the role/order rules for measurement were
  written twice. There is now one `geometry_parts()` iterator — coords text and paths as `path`, rings
  as `outer` then `inner` — consumed by both `insert_geometry_parts()` and the measurement pass, so the
  two cannot drift. The new test fixtures were also copied per file; they now live in
  `tests/common/mod.rs` for core and app.

`Model` support: a 3D model's position lives in `<Model><Location><longitude>/<latitude>`, so it is now
read as a one-point path. That gives the placemark a bbox, makes it selectable by any area containing
that point, draws it as a point and counts it as a point in the preview. The capture is guarded by a
`model_open` flag, so `<LookAt>`/`<Camera>` longitude and latitude are never mistaken for a location.
A `Model` without a `<Location>` still has no location: inventing one would be worse than reporting it,
and it remains in the capability list.

Verified: `cargo test --workspace` **134 passed** (was 128) — 5 new core tests in
`crates/geopoint-core/tests/model_features.rs` (indexed and selected, drawn as a point, markup verbatim,
a viewpoint is not a location, a model without a location stays unlocatable) and 1 new app test in
`crates/geopoint-app/tests/models.rs` (preview 1, export validates, `<Model>`/`<Location>` kept,
outside feature excluded). clippy `-D warnings` and `fmt --check` clean. Not verified: Windows, a real
KMZ, Google Earth.

### 2026-11-24 (ground overlays) — an overlay footprint is selectable

A `GroundOverlay` kept its footprint in `LatLonBox`/`LatLonQuad`, so it was preserved as a document
blob and could never be part of an area query. It is now indexed as a feature whose geometry is that
footprint, which means selection, preview, measurement, the map and both export paths work with no
special cases, and the original markup (including `<Icon>`, and the image itself) is still re-emitted
verbatim.

* `LatLonBox` becomes a closed outer ring; `LatLonQuad` is closed from its four corners.
* `rotation` turns the box clockwise about its centre in a local metric frame (longitude scaled by
  cos latitude), so the indexed footprint follows the rotated image rather than its unrotated bounds.
* A box with `east < west` wraps the antimeridian. The index is planar, so it becomes *two* outer
  rings. Overlay rings are therefore never holes, and exact selection now groups rows into polygons
  per outer ring, so a point inside either box counts while a genuine `innerBoundaryIs` still
  subtracts.
* `GroundOverlay`, `LatLonBox`, `LatLonQuad`, `north`/`south`/`east`/`west`, `rotation`, `drawOrder`
  and `altitude` are modelled, so such files no longer report them as preserved-but-unmodelled.
  `ScreenOverlay` and `PhotoOverlay` remain unmodelled document items.
* A box missing any edge, or a quad with fewer than four corners, stays unlocatable rather than
  producing a guessed footprint.
* Clipped export cannot rewrite a footprint, so an overlay is kept whole with a warning, like models
  and tracks.

Behaviour change worth naming: `GroundOverlay` now counts as a feature. "Feature" here means an item
in the document with a region an area can contain; the existing fixtures were updated to assert the
new counts rather than the change being hidden.

Verified: `cargo test --workspace` **143 passed** (was 134) — 7 core tests in
`crates/geopoint-core/tests/ground_overlay.rs` (box selection and area, closed polygon on the map,
quad, rotation, antimeridian both sides and not the rest of the world, incomplete box unlocatable,
markup verbatim) and 2 app tests in `crates/geopoint-app/tests/overlays.rs` (preview and validated
export keeping `<LatLonBox>`/`<Icon>`, and an outside overlay staying out). clippy `-D warnings` and
`fmt --check` clean. Not verified: Windows, Google Earth, a real KMZ.

### 2026-11-24 (disk lifecycle) — nothing is left behind, and datasets can be removed

First slice of the ship checklist: the disk-honesty items. These were the ways the app quietly cost
users gigabytes.

* **The decoded KML is deleted.** `ingest` now returns an `ExtractedKml` guard that removes the
  temporary copy when it drops — after the memory map is released, which matters on Windows where an
  open file cannot be deleted. A bare `.kml` is marked permanent and never touched. A failed decode
  removes its partial file too.
* **Scratch is disposable.** `Library` clears `scratch/` on open (crash leftovers), after a successful
  import, and after export validation — including when validation fails, since the verification index
  can be as large as the export.
* **Datasets can be deleted.** `Store::delete_dataset` clears every derived table explicitly: the R*Tree
  rows, geometry, attributes, folder items, document items, styles, unsupported counts, features and
  folders, then rebuilds FTS5 (external-content entries would otherwise survive and be matched through a
  reused rowid on the next import). `foreign_keys` is off for this connection, so no cascade was
  protecting anything.
* **The stored original is a separate decision.** `Library::delete_dataset(id, delete_original)` keeps
  the archive by default; deleting it is allowed only when no dataset still refers to those bytes.
  `VACUUM` runs best-effort afterwards so the file actually shrinks.
* **Storage is reported honestly.** `Library::storage()` returns index bytes (database + WAL + shared
  memory), originals bytes and dataset count; each dataset carries its archive size. The panel shows both,
  and a "×" button removes a dataset with two confirmations: remove from the library, then optionally
  delete the stored original.

Tests: `cargo test --workspace` **152 passed** (was 143). Three core tests in
`crates/geopoint-core/tests/delete_dataset.rs` (all derived rows gone, other dataset untouched, no
duplicate search hit after re-import with a reused rowid, missing dataset reported) and six app tests in
`crates/geopoint-app/tests/deletion.rs` (scratch empty after import, storage sizes, delete keeping the
original and re-importing from it, delete with the original, unknown id, bare KML source untouched).
`npm run build`, clippy `-D warnings` and `fmt --check` pass.

Not verified here: `src-tauri` was not compiled (no GTK on this VM) and the new panel controls were not
looked at in a browser or the desktop window. The async/progress work, tile-source decision, signing and
Windows CI from the checklist are still open.

### 2026-11-24 (fail early, fail visibly) — disk preflight and crash reports

Two more checklist P0s: imports that cannot fit now fail in the first second, and a crash leaves
evidence instead of the window simply disappearing.

* **Disk preflight before import.** `import_space_estimate(source_bytes)` reserves six times the archive
  plus 256 MB — decoded KML, the index, and the second index validation writes. `ensure_free_space`
  checks the volume holding the library and returns `InsufficientSpace` with both sizes before a byte is
  copied or decoded. The check runs after de-duplication, so re-importing known bytes is never blocked.
  It is intentionally conservative: refusing a large import on a nearly full disk is recoverable, a
  half-written index is not.
* **Crash reports.** `geopoint_app::crash::install_panic_hook(<app data>/logs)` writes
  `crash-<nanos>-<n>.txt` with version, time, message, source location and a forced backtrace, then calls
  the previous hook so console output is unchanged. Writes use `create_new`, so two panics cannot
  overwrite each other, and a failed write never masks the original panic. The shell installs it at
  startup and ignores installation failure rather than refusing to launch.

Tests: `cargo test --workspace` **158 passed** (was 152) — three preflight tests (estimate floor and
saturation, roomy volume accepted, hopeless request reports both sizes) and three crash tests (report
contents, two reports kept separately, a real caught panic produces a report and the previous hook is
restored). Clippy `-D warnings` and `fmt --check` pass. `fs4` was added as the only new dependency, for
cross-platform free-space reporting.

Not verified here: `src-tauri` remains uncompiled on this VM (no GTK), so the one-line hook
installation is unbuilt; the free-space figure is the library volume only, so a custom export path on a
different disk is still unchecked. The UI was not exercised.

### 2026-11-24 (long operations) — the window stays alive, progress is visible, import can be cancelled

The last Phase 1 P0: a 500 MB import used to run on the main thread with no feedback and no way out.

* **Every library command is async.** `import_kmz`, `export_area`, `list_datasets`, `preview_area`,
  `map_shapes`, `search_features`, `delete_dataset` and `storage_stats` all run on the blocking pool via
  `spawn_blocking`. A long import holds the library lock; the formerly synchronous queries would have
  waited on it from the main thread and frozen the window. The map is also made non-interactive while
  busy, so panning cannot queue a pile of queries behind the lock.
* **The parser reports progress.** `geopoint_core::ingest::IngestObserver` receives the running feature
  count and byte offset every 250 features, and a final update at the end. It can also cancel; the parser
  checks every 1024 XML events and the caller rolls the partial dataset back, so a cancelled import
  leaves no rows.
* **Import progress has real phases and bytes.** `Library::import_with` reports reading (hash, with
  progress), copying (1 MB chunks, cancellable), indexing (features + parser offset), and verifying (the
  stored copy's hash). A cancel during copying deletes the `.part` file after closing its handle — on
  Windows the file cannot be removed while open. The shell emits `import-progress` events and exposes
  `cancel_operation`.
* **Export reports phases without pretending to know the percentage.**
  `export_area_progress` emits selecting → writing → validating → done, so the long validation re-import
  reads as progress rather than a hang. Export is not cancellable mid-write.
* **The UI shows it.** A determinate bar with phase text ("12,400 features indexed · 240.1 MB of 500 MB
  read"), an indeterminate bar for phases without a byte total, a Cancel button during import, and a
  disabled-state map while an operation runs.

Tests: `cargo test --workspace` **163 passed** (was 158). Core: progress counts grow and end at the
total; a mid-parse cancellation returns `Cancelled`, rolls the dataset back and leaves no decoded KML.
App: import phase order plus exact feature count; a pre-cancelled import leaves no dataset, original or
scratch; export emits selecting/writing/validating/done and writes the file. `npm run build`, clippy
`-D warnings`, `fmt --check` and the Windows-target shell check all pass.

Verification note: the Tauri shell can now be type-checked on this Linux VM with
`cargo check --target x86_64-pc-windows-gnu`, using zig's C compiler/linker through
`~/.local/bin/x86_64-w64-mingw32-{gcc,ar}` and a stub `windres` (resources are only needed at link
time). This proves the commands compile for Windows; it does not run or link the app.

Not verified here: no Windows run, so the event plumbing and progress bar have never been seen live; the
500 MB timing and responsiveness numbers are still unmeasured; cancellation is not available during
export or during validation.

### 2026-11-24 (progress units, then a simplification pass) — indexing counts decoded KML

* **The bug.** The parser reports its byte offset in the *decoded* KML, but the import callback was
  labelling that as progress through the *compressed* archive. The percentage reached 100% long before
  indexing finished and the UI could say "600 MB of 420 MB read". The observer now passes its own
  `total_bytes` through, so both numbers are decoded-KML bytes; reading/copying/verifying keep using the
  archive size. The app test pins `indexing_total == KML.len()` and `done <= total`, which fails on the
  old behaviour.
* **Simplifications from re-reading the change.**
  - `ExportProgress` was a one-field wrapper: callbacks now take `ExportPhase` directly.
  - `ExportPhase::Done` was emitted immediately before the busy state cleared; removed.
  - Two event channels (`import-progress`, `export-progress`) and two listeners became one `progress`
    channel and one listener, since only one long operation can run at a time.
  - The `op` field added for that channel was never read; removed.
  - `copy_in_with` took `Option<&AtomicBool>` although both callers always cancel; it now takes the flag.
  - Verification no longer emits a progress event per hash chunk: it is a quick second pass, so one
    "checking the stored copy" update replaced a stream that made the bar restart from zero.
  - The UI computes the percentage once per render instead of twice with a fallback object, and the
    subscription effect is a single promise with no manual disposed flag.

Checks: `cargo test --workspace` **163 passed**, `npm run build`, clippy `-D warnings`, `fmt --check`
and the Windows-target shell check all pass. Still not viewed in a running window.

### 2026-11-24 (Windows build) — a portable Windows exe now exists

The goal is a working Windows build before any further polish. This adds `scripts/build-windows.sh`,
which cross-builds `x86_64-pc-windows-gnu` from Linux without root and packages
`artifacts/GeoPoint-windows-x64.zip` (`GeoPoint.exe`, `WebView2Loader.dll`, `START-HERE.txt`).

* Toolchain: Ubuntu's packaging is extracted with `dpkg-deb` into `~/.local/cross` (mingw-w64 GCC 13
  posix, binutils, headers); no root needed. The script recreates this when missing.
* Two cross-build gaps are handled in the script: `webview2-com-sys` only ships MSVC import libraries,
  so a GNU import lib is generated from the loader DLL's five exports with `dlltool`; and BFD ld
  auto-exports every symbol for `-shared`, overflowing the ordinal field on the Rust cdylib, so shared
  links pass `--exclude-all-symbols` (that DLL is never shipped).
* The release exe (5.9 MB) is a 64-bit **GUI** PE with an `.rsrc` section; its imports are Windows system
  DLLs plus the bundled `WebView2Loader.dll`. Frontend assets are embedded from `dist/`.
* Still unproven: the exe has **never been executed** — this VM has no Windows and no Wine. Installer
  and MSI/NSIS bundling, code signing, WebView2 absence, and real-KMZ behaviour all wait on a Windows
  run. Crash reports go to `%APPDATA%\\com.geopoint.desktop\\logs`.

### 2026-11-24 (shell, second pass) — inspect, remember, work offline, report

Six gaps between "the core works" and "this feels finished", all in the shell:

* **Feature inspector.** `Store::feature_detail` answers one placemark in a single round trip: name,
  folder path, geometry type, centroid and bbox, `TimeStamp`, cached area and length, `ExtendedData`
  as ordered key/value pairs, and the stored `<Placemark>` markup capped at 20 KB in SQL (a
  `MultiGeometry` with 100k coordinates is not worth sending over IPC). The window shows it as a
  card over the map on a click, with "zoom to" and "centre area here". Clicking empty map still moves
  the area centre; drawing keeps its own gesture.
* **Persistence.** `prefs.json` beside the library keeps the session (dataset, centre, zoom, radius,
  mode, drawn ring, clip, base map) and up to 200 named areas. It is a file, not index rows, because
  a saved area is the user's work while the index is derived; a missing or damaged file loads as
  defaults instead of failing the start. Saved areas reopen with their dataset and shape.
* **Show me the file.** `reveal_file` selects the export in Explorer and `open_file` hands it to
  whatever `.kmz` is associated with (Google Earth, when installed). A missing file is an error, not
  a silent no-op. The first version went through `cmd /C start` and passed `/select,<path>` as a
  `Command` argument; both were wrong for real paths. `cmd` re-parses `&`, `%` and `^`, and Rust's
  argument quoting follows the CRT rules, which `explorer.exe` does not use — so `C:\a & b\x.kmz`
  could fail and a path with a space got quotes as literal characters. Opening now calls
  `ShellExecuteW` directly (`windows-sys`, Windows-only dependency), so no shell parses anything;
  revealing spawns Explorer with one verbatim, quoted argument via `raw_arg`. The quoting is built in
  `geopoint_app::windows` and unit-tested against `&`, `,`, `%`, spaces and unicode; the Syscall
  itself cannot be exercised here.
* **Offline base map.** The style now carries a generated 10° graticule and a background layer.
  Switching base map toggles layer visibility only, so the data, the drawn area and the selection
  survive the switch. No tiles are requested in offline mode.
* **One window, movable library.** A second launch takes an advisory lock on `instance.lock` and
  shows "GeoPoint is already running" instead of opening a duplicate window; the OS drops the lock
  when the process ends, so a crash cannot leave a stale one. Settings can point the library at
  another folder — it applies on the next start, and says so rather than pretending it moved. The
  NSIS/MSI bundle is configured for `currentUser` installs with an embedded WebView2 bootstrapper;
  **no installer has been built, run or upgraded**, which needs Windows.
* **CSV and a summary.** "Save CSV" writes the area's features with folder, type, lon/lat, measured
  area and length, description and `key=value` attributes: always-quoted RFC 4180 fields, CRLF, UTF-8
  BOM for Excel, atomic write. "Save summary" writes one printable HTML page with the area definition,
  counts by geometry type, land and road totals, and the busiest folders — every value HTML-escaped,
  with a footer that says the measurements are not geodetic.

**Checks:** `cargo test --workspace` **183 passed** (20 new: 4 inspector, 4 report writers, 8
preferences, 4 unit tests for CSV/HTML escaping and the date conversion); `cargo clippy --workspace
--all-targets -- -D warnings` and `cargo fmt --check` clean; `npm run build` (tsc + vite) clean; the
shell type-checks for `x86_64-pc-windows-gnu`; `scripts/build-windows.sh` produces a fresh 2.88 MB
portable zip.

**Not verified:** nothing here has been seen in a window. The inspector, the saved-area list, the
offline grid, the single-instance dialog, Explorer integration and the installer are all unexercised
on Windows; the browser demo covers the map, preview and search only.

### 2026-11-24 (CI) — the release is built on Windows, not cross-compiled

`scripts/build-windows.sh` proved the code links for `x86_64-pc-windows-gnu`; it never proved
the exe runs, because this VM has no Windows. `.github/workflows/windows-build.yml` closes that gap:
pushing a `v*` tag builds on `windows-latest` with the stable MSVC toolchain, packages
`GeoPoint.exe` + `packaging/START-HERE.txt` (+ `WebView2Loader.dll` when the runner has one) into
`GeoPoint-windows-x64.zip`, and attaches it to the release for that tag.

* The first step fails the build when the tag and `package.json` disagree, so a release cannot claim
  a version the exe does not carry.
* `packaging/START-HERE.txt` is now the single copy of the run instructions; the Linux script copies
  the same file instead of generating its own.
* It builds the front end before cargo (Vite output is embedded at compile time) and uses a plain
  `cargo build --release`, not `tauri build`, so the artefact stays a portable folder with no
  installer. It has to pass `--features custom-protocol` as well (see 2026-11-26); without that
  feature the front end is not embedded at all.
* Not done there: `cargo test`, clippy, or an installer. The workflow proves the exe compiles and
  links on Windows; only a run proves it starts.

### 2026-11-24 (diagnostics) — a first-run check that can be sent back

The release can now be downloaded, but nothing has ever run it, and a windowed
build that fails on a stranger's PC says nothing: a missing WebView2 runtime, a
library folder blocked by antivirus or OneDrive, a full disk and an old crash all
look the same from here. `crates/geopoint-app/src/sysinfo.rs` checks those four
things and writes one plain-text page that can be pasted into a message.

* **WebView2**: the three Edge-updater registry keys (32-bit view, native view,
  per user) are read with `reg.exe`, falling back to the newest
  `Microsoft\EdgeWebView\Application\<version>` that has `msedgewebview2.exe`
  (fixed-version deployments are not registered). The parsing is a pure function
  with tests, and a `reg.exe` that cannot run reports "unknown", not "missing".
* **Windows edition and build** come from `CurrentVersion`; `ProductName` still
  says "Windows 10" on Windows 11, so the build number decides.
* **Both folders** are proved writable by writing, syncing, reading back and
  deleting a probe file — the failure mode controlled-folder-access produces.
* **Free space** (free and total, via `fs4`) is graded against what a 500 MB KMZ
  needs to decode and validate, not against an arbitrary threshold.
* **Crash reports** are enumerated from `<app data>/logs`, and the newest is
  copied into the report so a panic needs no second file.
* The report names the folders, the counts, every check and — deliberately —
  what it cannot see: import speed, Google Earth acceptance, anything about the
  KMZ itself. It is written next to the library, falls back to the temp folder
  when the library is the broken thing, and is atomic.
* The shell adds `diagnostics`, `save_diagnostics` and `open_folder`
  (`data`, `logs`, `library` — named, never a caller-supplied path);
  `ShellExecuteW` moved into one `shell_open` helper shared with `open_file`.
  Library counts are read with `try_lock`, so opening the panel during a 500 MB
  import reports "counts unavailable" instead of freezing the window.
* The sidebar gains a **First-run check** section: one coloured row per check,
  the report behind a disclosure, **Save report file**, **Copy**, and buttons
  that open the data folder and the crash logs.

**Checks:** `cargo test --workspace` **201 passed** at the time of that pass (12 new, all in `sysinfo`:
UTC date conversion, count grouping, byte units, free-space levels, registry parsing, write
probe, blocked folder, locked library, crash summary, report contents and the
fallback folder); `cargo clippy --workspace --all-targets -- -D warnings` and
`cargo fmt --check` clean; `npm run build` (tsc + vite) clean;
`cargo check --target x86_64-pc-windows-gnu` clean for `geopoint-app` **and**
`src-tauri`, which is what compiles the registry and Program Files probes and
the new commands. Version bumped to 0.1.2 in all five places.

**Follow-up (same release):** two gaps the panel itself exposed.

* **`UBR` is a `REG_DWORD`, not a string.** The first pass read it with the
  string parser, so the build line silently stopped at "build 26100" and lost the
  revision. `parse_reg_dword` turns `reg`'s hex form (`0x4a3f`) into a number,
  refuses a `REG_SZ` of the same name, and the report now says
  `build 26100.19041`. The three readings share one `reg_query`, so there is
  still exactly one subprocess per value.
* **A breadcrumb before the window exists.** `crates/geopoint-app/src/startup.rs`
  appends one timestamped line per stage — `start`, `exe`, `data-dir`, `lock`,
  `library`, `state`, `ready`, `exit` — to `logs/startup.log`, appending each
  line and rotating the file at 256 KB. The shell opens it *before*
  `tauri::Builder`, from the same folder rule Tauri uses (`data_dir_for` on the
  bundle identifier), installs the panic hook that early as well, and retargets
  the log if Tauri resolves a different folder. `RunEvent::Ready` is the line
  that proves the event loop started; a failure to `build` the app is recorded
  instead of panicking into a window that never appears. Those are the cases a
  crash report cannot cover, because nothing panicked.
* The diagnostics report carries the last attempt (that launch only, not months
  of successful starts, capped at 40 lines) and a **Last start** check that warns
  when the last launch stopped before `ready`. One file is still enough to send.
* Checks: **214 passed** (13 new: 9 for the startup log, 2 for the clock split
  out of `sysinfo`, 3 for the DWORD parser, the build string and the report
  section — one existing clock test moved), clippy and fmt clean, and both
  crates still type-check for `x86_64-pc-windows-gnu`, which is what compiles
  the DWORD probe and the new `run()`.

**Offline by default.** The map opened on OpenStreetMap tiles, so a first launch
depended on the network. The offline grid is the default now, and the OSM layer
is `visibility: none` in the style itself, so MapLibre requests no tile until
**Street map** is picked. Nothing else needs a connection: the front end is
bundled (no CDN, no remote fonts) and no Rust crate opens a socket. `npm run
build` is clean, and the built bundle's only remote URL is the opt-in tile
template.

**Not verified:** the panel has never been rendered, because the browser demo
hides it and this VM has no Windows; `reg.exe` output is tested against samples,
not against a real machine; the write probe has not met antivirus; and the
report has not been sent by anyone yet.

### 2026-11-26 (release build) — the window opened on a dev-server URL

The first person to run a release saw Chrome's "Hmmm... can't reach this page —
localhost refused to connect" inside the GeoPoint window: the exe was asking for
`http://localhost:1420`, the Vite address that exists only under `tauri dev`.

Cause: Tauri decides at compile time whether to embed `frontendDist` from a **crate
feature**, `custom-protocol` — `tauri-macros` writes `dev: cfg!(not(feature =
"custom-protocol"))`, and in dev mode with a `devUrl` in the config the embedded asset
set is empty, so the window loads that URL instead. `tauri build` passes the feature; a
plain `cargo build --release`, as the workflow and `scripts/build-windows.sh` used, does
not. Debug builds are unaffected, which is why nothing showed this until a release ran.

* `src-tauri/Cargo.toml` declares `custom-protocol = ["tauri/custom-protocol"]`, the
  feature the Tauri template ships for exactly this reason; the workflow and the cross
  script now pass `--features custom-protocol`.
* `src-tauri/src/lib.rs` refuses to compile a release without it (`compile_error!`), so a
  misconfigured build fails in CI instead of shipping an exe whose window is a browser
  error page.

**Not verified:** the fix rests on the Tauri source and on the compiler, not on a run —
the first launch of the v0.1.3 exe is the check.

### 2026-11-26 (installer) — a setup.exe for someone else's computer

The portable zip works only on a machine that already has the Windows package it
draws its window with. `GeoPoint.exe` imports nothing but Windows system DLLs and
the UCRT (checked against the v0.1.3 binary: no `vcruntime140.dll`, so no Visual C++
Redistributable), but it still needs the **Microsoft Edge WebView2 runtime** — built
into Windows 11, usually present on an updated Windows 10, absent on one that was
never updated. There the window stays blank. `START-HERE.txt` asked the recipient to
install it by hand, which is exactly the step that gets skipped.

`tauri.conf.json` already carried `bundle.windows.webviewInstallMode:
{ type: "embedBootstrapper" }`, but nothing ever ran a bundler — the workflow built
the exe with a plain `cargo build` and zipped the folder, so no installer existed.

* `.github/workflows/windows-build.yml` now runs `npx tauri build --bundles nsis
  --features custom-protocol`, which compiles tsc + vite through
  `beforeBuildCommand`, embeds the front end, and produces
  `bundle/nsis/GeoPoint_<version>_x64-setup.exe`. The `embedBootstrapper` mode makes
  that installer carry Microsoft's ~1.8 MB WebView2 bootstrapper and run it only
  when the runtime is missing. `installMode: currentUser` keeps it admin-free.
* Both artifacts upload to the same release: the installer as
  `GeoPoint-windows-x64-setup.exe` (fixed name, stable link) next to the portable
  zip. The portable folder is now copied out of the same `tauri build` output, so
  the two packages are the same binary instead of two separate compiles.
* The workflow gained a `workflow_dispatch` input `tag`: it checks out that tag,
  repeats the version check against it, and attaches to that release by
  `tag_name`. That is how v0.1.3 got an installer without moving a published tag
  or inventing a 0.1.4 for a packaging-only change. A tag push still builds and
  releases itself.

**Not verified:** neither the installer nor the rebuilt exe has been run. `makensis`
and the WebView2 bootstrapper are downloaded by the Tauri bundler at build time, so
the first CI run of this is also the first proof the bundling path works here.
### 2026-11-26 (data explorer) — the index can be browsed, filtered and sorted

Phase 5's first half is the table the rest of the phase builds on: a bottom drawer
over the map, fed by one SQL page at a time.

* **One statement per page.** `Store::explorer_page` builds its WHERE clause from
  fixed fragments and bound values only; text, geometry type and folder arrive as
  `?N` parameters, so nothing typed into a filter becomes SQL. The total and the
  rows share that clause, so "1–22 of 22" cannot describe a different selection
  than the rows beneath it. `LIMIT` has a 500-row ceiling whatever is asked for,
  and `f.id` breaks ties so paging can neither repeat nor skip a row.
* **Text is literal and narrows.** Every word must appear in the name,
  description or folder path. `%`, `_` and `\` are escaped with `ESCAPE '\'`, so
  a placemark called `100% cover` is found by `%` instead of `%` matching every
  feature in the dataset.
* **Folders mean subtrees.** Choosing `Yard` also finds `Yard / Tools`, because
  the filter matches the path itself or `path / %`.
* **Six orders** — document, name, folder, type, area, length — each ascending
  or descending, all read from measurements cached at import.
* **Filters are discovered, not guessed.** `explorer_facets` returns every
  geometry type with its count and every folder path the dataset actually has,
  so no dropdown can offer a value that returns nothing.
* **A row is a place.** Click or Enter opens the same `feature_detail` the map
  click uses, then flies the map to the feature.
* The browser demo answers the same request from its sample dataset, so the
  drawer can be tried without Windows; the demo's land and length figures now
  come from the same two helpers as its inspector, so the two cannot disagree.

**Checks:** `cargo test --workspace` **224 passed** (10 new, all in
`crates/geopoint-core/tests/explorer.rs`: total versus page size including past
the end, text across name/description/folder, `%` and `_` as literals, geometry
type, folder subtree, every order with a descending case, row contents including
area against a known 1° triangle, filters combined across two datasets, facets,
and the page ceiling); `cargo fmt --check` and
`cargo clippy --workspace --all-targets -- -D warnings` clean; `npm run build`
(tsc + vite) clean. **Not verified:** the drawer has only been rendered in the
browser demo — no Tauri window exists here — and no real KMZ has been paged
through, so 100k-row scrolling and query timing are still unmeasured.

### 2026-11-26 (area preservation) — paths travel with the chunk

The app's purpose is handing another company one chunk of a field, so the failure
that matters is a pipeline route or a polygon missing from the file, not a
missing icon. This pass audited that promise instead of assuming it.

* **A `MultiGeometry` of lines was invisible to area selection.** Import kept its
  bounding box but stored no geometry rows for its parts, so a multi-part route
  crossing the middle of the area was never selected, never drawn and measured
  zero length — while the original file and a whole-dataset export still held
  it. `finalise` now files those parts as paths. This was the one silent loss
  found; it is exactly the shape a dissolved pipeline layer takes.
* **A feature with no location cannot be chosen by geography.** Notes, links,
  unreadable geometry and an incomplete overlay have no box, so an area export
  cannot contain them. `Store::unplaced_feature_count` + a warning in
  `export_dataset` now say how many were left behind, and the last-export panel
  shows warnings (they were computed and then never displayed). A whole-dataset
  export still carries those features, markup intact.
* **A second outline in one `MultiGeometry` was read as a hole.** The index kept
  polygon rings as a list and derived each role from its position, so two lease
  blocks in one placemark became one block with a hole where the second block
  was: drawn wrong, and its land area subtracted instead of added. Rings now
  carry the role they had in the source (`outer`/`inner`), through both the
  streaming import and the node tree, so each outline starts its own polygon and
  only a real `innerBoundaryIs` is a hole.
* **Both readers now walk the same parts.** The node tree only collected rings
  from a `Polygon` sitting directly under a placemark, so the tree-based export
  and its validation saw no outlines for a `MultiGeometry` of polygons — and no
  legs for one of lines — while the streaming import did. The tree now walks the
  container: polygon outlines keep their roles, line and point parts become
  paths, and a test compares the two readers part for part.
* **Preservation is tested, not asserted.** `crates/geopoint-app/tests/preservation.rs`
  builds a chunk containing a route that crosses with both endpoints outside the
  area, two `MultiGeometry` legs, a `gx:Track`, a polygon with a hole, SchemaData,
  line and icon styles, an icon and a `ScreenOverlay` image. It exports the
  area, re-imports the result through the same reader and compares every
  placemark byte for byte; totals must still count one polygon, one point and at least three paths. Another exports the whole dataset and proves the
no-location note survives there; a fourth builds one placemark with two lease
blocks, the second holed, and checks the preview measures both blocks less the
hole (about 2.03 km², not a negative figure), that the map draws two polygons
with the hole on the second, and that the exported markup is unchanged.
  `crates/geopoint-core/tests/tree_parity.rs` parses one `MultiGeometry` of two
  polygons (second holed) and one of two lines through the node tree and asserts
  the same `(role, coordinates)` parts the streaming import writes to the index.

**Checks:** `cargo test --workspace` **230 passed** (6 new: four area-export
tests in `preservation.rs`, two parity tests in `tree_parity.rs`; one existing
assertion in `library.rs` now expects the unplaced-overlay warning instead of no
warnings); `cargo fmt --check` and
`cargo clippy --workspace --all-targets -- -D warnings` clean; `npm run build`
(tsc + vite) clean.

**Not verified:** no real KMZ, no Windows window and no Google Earth here, so the
byte-for-byte comparison is between two GeoPoint imports of synthetic files; the
warnings panel is rendered by the window but has only been build-checked here,
because the browser demo has no export result. The role change has no schema
version of its own: indexes built before it keep their old geometry rows until
the dataset is re-imported, so a library created earlier would need the KMZ
imported again to gain the corrected multi-polygon outlines.

### 2026-11-26 (units) — a measurement reads in the unit the reader works in

A chunk of field data is handed to a pipeline contractor who talks in acres and
miles, while the index stores square metres and metres because that is what the
measurement code produces and what survives a change of display. Until now the
display was fixed: area printed m² under 10 000, hectares up to a square
kilometre, km² above; length printed m or km. Nobody could ask for the units the
other side uses, and the preview, the explorer and the inspector each formatted
their own numbers.

* **One table, one conversion.** `src/units.ts` is now the only place a stored
  value becomes a displayed one, and the only place a unit becomes SI again.
  Length: m, km, ft, mi. Area: m², ha, acres, km², sq mi. The factors are the
  definitions rather than approximations (0.3048 m per foot, 1609.344 m per
  mile, 4046.8564224 m² per acre), which is what makes the round trip exact
  instead of lucky.
* **m² and km² stayed in the list** on top of the seven units the plan named.
  Dropping them would print a 500 m² yard as "0.05 ha" and a 4 000 km² lease as
  "1,545.00 sq mi"; every requested unit is still selectable.
* **Saved with the rest of the session.** `length_unit` and `area_unit` join
  `basemap` in `prefs.json`; a value the current table does not know (an older
  file, a hand-edited one) falls back to the metric defaults rather than making
  the app fail to start.
* **Tests get a front-end layer.** The plan's test strategy asks for "Vitest for
  pure logic and formatting (units, measurement display)", and there was no such
  layer: every test so far was Rust. `src/units.test.ts` is table-driven —
  each unit round-trips SI → unit → SI and unit → SI → unit across seven
  magnitudes, the defining equalities are asserted exactly (5 280 ft in a mile,
  640 acres in a square mile, 100 ha in a km²), and the printed strings are
  pinned per unit, including the dash for zero.

**Checks:** `npx vitest run` **41 passed**; `cargo test --workspace` **230
passed** (the prefs round-trip test now carries both unit fields, and the
"older file" test asserts they load as `None`); `cargo fmt --all --check` and
`cargo clippy --workspace --all-targets -- -D warnings` clean; `npm run build`
(tsc + vite) clean. The Linux CI job now runs `npm test` beside the build, so
this layer is enforced on every push.

**Not verified:** the picker has only been built and type-checked here — no
window has been opened on this VM, so nobody has seen the two menus or watched
a number change when one is picked. Nothing about the conversions depends on the
window, but the control's placement in the sidebar is unreviewed. **Phase 5 is
still not finished:** its sixth work item, the export-ready result object (the
current result set plus its measurement summary as one object the Export Center
consumes), remains unstarted, so Phase 6 cannot assume it exists.

### 2026-11-26 (export-ready selection) — one selection, every writer

Phase 5's last work item. Until now every writer answered "what is in this area?"
for itself: the map preview selected and measured, the KMZ export selected again,
`export_area_csv` selected a third time, and each recomputed totals. Two calls
seconds apart could therefore disagree, and there was nothing for an Export Center
to hold between the user choosing an area and the files being written.

* **One object.** `crates/geopoint-app/src/selection.rs` defines `ExportSelection`:
  the dataset and its name, the area, the selected feature ids in document order,
  the measurement summary (`Totals`), a sorted sample of up to five names, the
  unnamed count, and `unplaced` — features in the dataset with no location, which
  an area can never select. `Library::prepare_export` builds it and writes nothing.
* **One selection path.** `preview_area` now returns the object's own count,
  sample, unnamed count and totals rather than repeating the queries. The KMZ
  journey selects through the object too, so `AreaExport::selected` is the number
  the preview showed, not a second count that happens to match. `export_area_csv`
  and `export_area_summary` build the object and hand it to the new
  `export_selection_csv` / `export_selection_summary`, which write from its ids and
  report its totals instead of re-measuring.
* **Reports say what an area cannot hold.** The HTML summary gained a
  "Left out (no location)" row from `unplaced`, so the tabular companion repeats
  the warning the KMZ export already gives rather than implying every feature in
  the dataset was selectable.
* **A seam for Phase 6.** The desktop shell exposes `prepare_export` and
  `src/api.ts` the matching `ExportSelection` type and `prepareExport` call. The
  feature ids stay in Rust; the window receives the dataset, count, sample,
  unnamed/unplaced counts and totals. Phase 6's Export Center is its first caller;
  the CSV and HTML writers are already consumers inside the app layer.
* **Tested as one thing.** `crates/geopoint-app/tests/selection.rs` (3 tests)
  asserts the object's fields against a fixture with a polygon, a line, a named
  point, an unnamed point, an out-of-area parcel and a note with no geometry; that
  preparing writes no file; that the CSV has exactly one row per selected feature;
  that the HTML summary reports the object's totals; and that the KMZ exported from
  the same area holds the same feature count with area and length within 0.5%.
  A second test pins an empty area as an empty selection rather than an error, and
  a third keeps the area-based entry points working through the object.

**Checks:** `cargo test --workspace` **233 passed** (3 new, all in
`tests/selection.rs`); `cargo fmt --all --check` and
`cargo clippy --workspace --all-targets -- -D warnings` clean; `npx vitest run`
**41 passed**; `npm run build` (tsc + vite) clean. **Not verified:** the shell
cannot be compiled on this VM (no GTK/glib headers), so the new `prepare_export`
command is only parsed and rustfmt-checked here — the Windows CI job compiles it
on every push to `main`. No window has been opened, so nothing shows the object
yet; the Export Center that consumes it is Phase 6. Still no real KMZ. **Phase 5
remains partial** on one exit criterion: the explorer pages the index 100 rows at
a time but does not virtualise, so 100k-row scrolling has not been measured.

### 2026-11-26 (XLSX) — the selection as a workbook, from the same object

Phase 6 starts with the format a reviewer actually asks for. The CSV is one flat
table and the HTML summary is one page; neither can be sorted by folder, filtered
by geometry type, or carry the selection's own metadata. The workbook is written
from `ExportSelection`, so it cannot describe a different set from the KMZ that
ships with it.

* **Six sheets, one object.** `crates/geopoint-app/src/xlsx.rs` writes
  `Features` (name, folder, type, centre, area, length, description — frozen
  header, autofilter, typed numbers), `Attributes` (one row per `ExtendedData`
  pair, so a placemark with ten keys is ten rows rather than ten near-empty
  columns), `Folders` (counts, most crowded first, with features outside a folder
  grouped as "Top level"), `Selection` (dataset, feature count, the area itself,
  the export mode, unnamed and unplaced counts, where the numbers came from and
  when), `Measurements` (polygon area, line length, and polygon/line/point
  counts, each with its unit), and `Notes`.
* **The notes are the fidelity report.** They state that coordinates are feature
  centres and the KMZ holds the geometry; that area and length are local
  approximations, not geodetic results; how many features have no location and so
  cannot be selected by any area; which elements were preserved but not modelled
  (from the import's own unsupported list); and that a workbook is a table, not
  the data. Phase 6's "every export states what it omitted" starts here rather
  than in a conversation.
* **SI only, deliberately.** The index stores square metres and metres and the
  window has the unit table; duplicating hectare/acre/square-mile factors in Rust
  would create a second source of truth. The workbook writes SI and says so, and
  the window can still print the same figures in the reader's units.
* **Atomic like the others.** The workbook is built in memory and written through
  `write_atomic`, so a failed write leaves no half file that looks complete.
* **The preview is now the selection.** The window's "In this area" panel calls
  `prepare_export` and shows the returned object instead of a separate preview
  command, so the command Phase 5 added is no longer dead code. The now-unused
  `preview_area` command, its DTO, `AreaPreview` and the front-end `Preview` type
  are gone; the browser demo answers `prepare_export` from its sample dataset.
  Every test that used `preview_area` now uses `prepare_export`.
* **A Save workbook… button** in the last-export panel, next to CSV and summary.

**Checks:** `cargo test --workspace` **236 passed** (3 new in
`crates/geopoint-app/tests/xlsx.rs`, which opens each written file with calamine
and asserts sheet names and order, the frozen-header table's shape, typed area
and length, attribute pairs, folder counts, selection metadata, measurement
values to 1e-6, notes text, the empty-selection workbook, and that no `.part`
file is left); `cargo fmt --all --check` and
`cargo clippy --workspace --all-targets -- -D warnings` clean; `npx vitest run`
**41 passed**; `npm run build` (tsc + vite) clean. Rust dependencies added:
`rust_xlsxwriter 0.104` (runtime) and `calamine 0.38` (dev, to read the files
back).

**Not verified:** the shell cannot be compiled on this VM (no GTK/glib), so
`export_area_xlsx` is only parsed here until the Windows CI job compiles it. No
Excel, LibreOffice or Windows machine has opened the workbook — calamine proves
the cells and types, not that Excel renders them the way a person expects. No
window has been opened, so the button and the reworked preview are unrendered.
No real KMZ. **Phase 6 is still open** on PDF, on cancellable export jobs, and on
checking the files in their real applications.

### 2026-11-26 (PDF spike, 100k workbook) — what printpdf can and cannot do yet

The plan asks for a half-day `printpdf` spike before the PDF report's layout is
committed, and for a measured 100k-feature export before the no-OOM criterion is
called met. Both ran.

**The spike.** `crates/geopoint-app/tests/pdf_spike.rs` builds the report the KMZ
export will need — A4, repeated header, a ruled three-column feature table, an
embedded image, a footer with the page number — and then reads the bytes back
with `lopdf` and checks the structure. `printpdf 0.13` and `lopdf 0.47` are
**dev-dependencies**: nothing is linked into the app until a report is actually
commissioned.

* **Tables work, but they are geometry.** `printpdf`'s low-level `Op` API has no
  table, no cell, no column widths and no automatic pagination: a table is
  `DrawLine` rules plus `ShowText` at computed positions. The spike paginates 70
  rows itself (26 + 26 + 18), repeats the header on each page, and closes the
  rules on the short last page. `printpdf` also has an HTML layout feature, but
  its own README calls it evolving; for a report whose numbers must sit under
  fixed headings, manual placement is the predictable choice.
* **Page breaks are pages.** A break is a new `PdfPage`; the spike's own row
  arithmetic decides where. The checks confirm the labels move (Feature 0 only on
  page 1, Feature 26 on page 2, Feature 52 on page 3) and that the third page
  carries fewer rows.
* **Images work without a codec or a file.** A 32 × 8 RGB gradient is generated
  in code, registered with `add_image`, and placed with `XObjectTransform`; setting
  `dpi` to 13.55 scales 32 px to 60 mm. No image crate, no PNG, no path. One
  gotcha: the writer lists the image in **every** page's resource dictionary, so
  "placed once" has to be asserted from page content (`Do`), not resources.
* **Text is literal.** Builtin Helvetica writes `(Feature 0) Tj`, so the cell
  strings are extractable from the content stream; that is how the checks prove
  the table's contents, not just its lines. A real report still has to choose
  column widths by hand, because nothing measures text for it.
* **Checks:** `cargo test -p geopoint-app --test pdf_spike` — 2 tests. They
  reload the file, assert 3 pages; at least three text shows per row and at least
  one stroked rule per row on each page; the label boundaries above; exactly one
  image XObject of 32 × 8 DeviceRGB in page one's resources and `Do` only in page
  one's content; and that an empty selection still produces one readable page.

**The measurement.** `crates/geopoint-app/src/bin/bench_xlsx.rs` runs in release:
build a 100 000-point KML with 100 folders and one `ExtendedData` pair per
feature, import it through the real path, select everything, write the workbook.
A counting global allocator records peak bytes per phase, because process RSS
alone cannot say which phase spent them.

| Phase | Time | Peak allocation above the phase's start |
|---|---|---|
| Build and write the 100k KML (24.0 MB) | 0.07 s | 45.8 MB |
| Import into the index | 2.45 s | 1.0 MB |
| Select and measure the area | 0.38 s | 42.9 MB |
| **Write the XLSX workbook** | **1.18 s** | **304.3 MB** |

The workbook is 5.9 MB with 100 000 feature rows, 100 000 attribute rows, 100
folder rows and six sheets. Process peak RSS across all phases: **328.4 MB** on a
4-core, 7.9 GB Linux VM. So the "100k features without OOM" criterion has a
number: under a third of a gigabyte, dominated by `rust_xlsxwriter` holding the
sheet in memory before the atomic write. The allocator counter sees only Rust
allocations — SQLite allocates through libc — which is why RSS is reported beside
it as the independent check.

**Not verified:** no PDF reader (Acrobat, Evince, a browser) and no Excel or
LibreOffice has opened either file, so layout is proven structurally, not
visually; the spike's table is a fixture, not the real report. The benchmark is
one run, all features are points (so its area and length totals are zero), and it
stops at 100k: 400k is unmeasured and Windows is unmeasured. **What the spike
settles:** manual table geometry and page arithmetic are workable and testable,
and images embed without an image codec. **What it leaves open:** the report's
column widths and word wrapping, a map snapshot (the spike's image is generated,
not rendered), and where the PDF button lives in the window.

### 2026-11-26 (PDF report) — the selection as a document

The spike answered its three questions, so the report is now real:
`crates/geopoint-app/src/pdf.rs` writes the selection with `printpdf`, which
moves from a dev-dependency to a shipped one. Every page is built from the same
`ExportSelection` the KMZ, CSV, workbook and summary use.

* **What is on the page.** A masthead (title, dataset, UTC timestamp, rule), then
  `Selection` — dataset, feature count, the area itself, export mode, features
  left out for having no location, features with no name, and when it was
  written — then `Measurements` — polygon area with holes subtracted, line
  length, and polygon/line/point counts, each in SI — then the feature table.
* **The table wraps and breaks.** Names wrap at 44 characters on word boundaries
  (a longer word is cut, not allowed into the next column) and stop at three
  lines with an ellipsis. Row heights follow the number of lines, numbers are
  right-aligned and thousands-grouped, and the header band repeats on every page.
  Page breaks are the module's own arithmetic against a 26 mm bottom limit, so a
  page never ends in the middle of a wrapped row. Every page carries
  `Page n of m`.
* **The notes are the fidelity report.** After the table: coordinates are feature
  centres and the KMZ holds the geometry; area and length are local
  approximations, not geodetic; units are m² and m and the window can show
  hectares, acres, square miles, feet or miles; how many features have no
  location; which elements were preserved but not modelled; and that this report
  is a summary while the workbook has per-feature and per-attribute rows and the
  KMZ is the data. The notes move to a page of their own when they do not fit.
* **No map snapshot.** Rendering the current view needs the window; a report
  written from the index must be reproducible without one. The document says so
  in "Geometry" rather than showing an empty frame.
* **A printpdf detail worth knowing.** It writes plain text as a literal
  `(...)` string but switches the whole string to hex `<...>` when it contains a
  parenthesis, a superscript or a middle dot. The file is correct either way; the
  tests decode both forms, which is what makes assertions about "m²" and
  "feature(s)" possible at all.
* **In the window.** A `Save PDF report…` button beside CSV, workbook and summary,
  backed by the `export_area_pdf` command; the status line reports pages and
  features.

**Tests.** `crates/geopoint-app/tests/pdf_report.rs` (4) imports a fixture of 60
features with long names, one attribute each, an out-of-area parcel and a note,
then reads the PDF back with `lopdf`: at least three pages; every one of the 60
names present exactly once; the first feature on page 1 and the last feature not
on page 1; a wrapped fragment present on separate lines; the selection's area
text and "Whole features"; all six notes; `Page n of m` on every page; an empty
selection producing one page that says "No features in this selection." and still
carries the notes; the area entry point producing the same report; and the
printed totals matching the object. Five unit tests in `pdf.rs` pin wrapping
(spaces, over-long words, the three-line cap, empty text) and thousands grouping.

**Checks:** `cargo test --workspace` **247 passed** (4 report tests and 5 unit
tests new); `cargo fmt --all --check` and
`cargo clippy --workspace --all-targets -- -D warnings` clean; `npx vitest run`
**41 passed**; `npm run build` (tsc + vite) clean.

**Not verified:** no PDF reader has opened the file — every check is structural
and textual through `lopdf`, so the visual spacing, the hand-chosen column widths
and the character-based wrap are unconfirmed by eye. No window has opened, so the
button is unrendered. No real KMZ. The report still has no map snapshot, and
`printpdf` now ships in the app, so its effect on installer size and start-up time
is unmeasured. **Phase 6 remains open** on cancellable export jobs and on opening
each format in its real application.

### 2026-11-26 (explorer at 100k) — paged by decision, and measured

**Decision: the explorer stays paged, not virtualised.** The grid is a real
`<table>` inside `.explorer-scroll` (`overflow: auto`, sticky header) with no
scroll handler at all, and a page is 100 rows whatever the dataset: about 610
elements (100 rows × 5 cells, plus the header and container) and roughly 2,500 px
tall at the 12 px table font. Scrolling moves pixels of a DOM that does not
change; there is no render path on scroll to stall.

Virtualising would replace that with a height-estimating window over rows whose
names wrap to different heights, break the browser's own find and the plain-table
reading order, and change nothing about what actually costs time at 100k — the
index query. The decision is written beside `EXPLORE_PAGE` in `src/App.tsx` so
the next reader does not "fix" it, and the cost is pinned by a benchmark.

**What a page costs** (`bench_explorer`, release, 100k points in 100 folders,
median and best of five):

| Query | Median | Best | Rows |
|---|---|---|---|
| First page, name order (offset 0) | 34.2 ms | 33.4 ms | 100 |
| Middle page, name order (offset 50,000) | 69.2 ms | 69.0 ms | 100 |
| Last page, name order (offset 99,900) | 98.8 ms | 98.4 ms | 100 |
| First page, area order, descending | 33.8 ms | 33.6 ms | 100 |
| Filter matching one row | 50.7 ms | 50.4 ms | 1 |
| Filter matching every row | 49.6 ms | 49.5 ms | 100 |
| Facets (types and folders) | 28.4 ms | 27.9 ms | 101 |

The growth from 34 ms to 99 ms is `LIMIT/OFFSET` walking the prefix; 100 ms is
acceptable for a page turn and a reminder that keyset paging is the next step if
the last pages ever feel slow. The page is 100 rows, 0.1% of the result set.

**Re-measured after the v6 area change:** 64 / 141 / 195 ms for the same three
pages (median of five), with best times 53 / 109 / 130 ms. The VM itself moved by
that much between sessions — the query did not change — so read the pair as the
range to expect, not either number alone.

**What was not measured:** frame times during a scroll. There is no window here
and the browser demo has 21 features, so no scroll was watched. What the numbers
above establish is that a page turn is one query of 34–99 ms and one render of a
fixed 100 rows; the claim that scrolling cannot stall rests on the DOM cap and the
absence of a scroll listener, not on a frame trace. A Windows run should confirm
the page turn feels immediate and the sticky header stays put.

**The other exit criterion is not met.** The plan asks for a known parcel's area
within 0.1% of an authoritative value. GeographicLib 2.1 (Karney, WGS84
`PolygonArea`) gives **1,230,907.2 m²** for the 0.01° square with its south-west
corner at the equator; `ring_area` returns **1,236,431 m²**, which is **+0.45%**,
and the existing test's 0.5% tolerance is what hides it. The spherical radius and
the mean-latitude projection are the cause. Two ways to close it: use WGS84
ellipsoidal radii of curvature in the same local projection (a small change,
~0.001% for parcel-sized rings, but it changes every stored and exported area), or
compute geodesic polygon area properly (a dependency and the same re-measure).
Both change what a number means, so this is recorded as open rather than quietly
redefined.

**Checks:** `cargo run --release -p geopoint-app --bin bench_explorer` produced the
table above (import 100,000 features, then five runs per query);
`cargo test --workspace` 247 passed; `cargo fmt --all --check` and
`cargo clippy --workspace --all-targets -- -D warnings` clean. No front-end logic
changed, so the 41 vitest tests and the Vite build stand from the previous commit.

### 2026-11-26 (WGS84 area) — the parcel criterion, and what happens to stored numbers

`ring_area` now projects each ring onto a local plane whose axes are the WGS84
meridional and prime-vertical radii of curvature at the ring's mean latitude,
instead of one sphere radius:

```
M = a(1−e²) / (1−e² sin²φ)^{3/2}      along the meridian
N = a / √(1−e² sin²φ)                 across it
a = 6,378,137 m, e² = 0.0066943799901413
```

| Ring | GeographicLib 2.1 | Sphere radius | Now | Now vs reference |
|---|---|---|---|---|
| 0.01° square, south-west corner at 0° | 1,230,907.2 m² | 1,236,431 m² (+0.449%) | 1,230,907.2 m² | < 0.00001% |
| the same square at 60°N | 621,587.2 m² | 618,123.8 m² (−0.557%) | 621,587.2 m² | < 0.00001% |

The reference is GeographicLib 2.1's WGS84 `PolygonArea` over the four corners;
the app's figure now agrees to the square metre. Tests assert 0.1%, and a second
test pins the 60°N square, because a mean-latitude projection is where a sphere
and an ellipsoid differ most.

**Existing databases are not left quoting the old numbers.** `feature.area_m2` is
a cached sum, written at import, so a v5 index would have kept its 0.45%-high
areas forever. `SCHEMA_VERSION` is now 6, and opening any index older than that
runs `remeasure_cached`: every feature's area, length and geometry flags are
recomputed from the `geometry` table already in the index, in 400-row
  transactions. No source file is read and no re-import is needed. The version is
written only after the pass succeeds, so an interrupted migration runs again on
the next open rather than leaving half the index on the old formula.

* **Cost**, measured on a 100k-feature index with `bench_explorer`: 560 / 657 / 697 ms
  across three runs, i.e. roughly 0.6–0.7 s once, at open. It scales with
  feature count, so a 400k index should be about 2.5 s; that is an estimate, not
  a measurement.
* **What changes:** the areas, and only the areas — lengths and flags come out
  identical because their formulas did not change. Explorer sorting by area,
  previews, the inspector, `ExportSelection` totals, CSV/XLSX/PDF figures all
  read the recomputed column, so they agree with each other after the upgrade.
* **What does not change:** files already exported keep the numbers they were
  written with (they are static), and the imported originals in `originals/` are
  never touched. A dataset that is re-imported later is measured with the new
  formula from the start.
* **Downgrade:** the columns and their meaning are unchanged, so an older build
  opening a v6 index shows the new (correct) areas; it just does not recompute
  anything itself.
* A pre-v4 index takes the same path: the columns are added and then filled by
  the same pass, replacing the narrower "fill missing" behaviour.

**Notes updated** wherever a figure is explained: the PDF masthead line and its
"Measurements" fidelity note, the workbook's notes sheet and the HTML summary
footer now say area uses WGS84 radii of curvature and is "within a tenth of a
percent … but not a geodetic result", instead of claiming a local equirectangular
projection.

**Tests:** `cargo test --workspace` **249 passed** — the two new measurement tests
(equator and 60°N against the GeographicLib values) and
`a_v5_index_recomputes_areas_cached_with_a_sphere_radius`, which writes a v5-high
area into an index, marks it v5, reopens it and asserts both that the value was
replaced and that it now matches the reference. The PDF prose assertion compares
whitespace-collapsed text, because the longer note wraps across lines.

**Checks:** 249 tests, `cargo fmt --all --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, and the 100k benchmark above. The front end was not
touched, so vitest and the Vite build were not re-run.

**Not verified:** no window, so the recomputed columns have not been seen in the
explorer or inspector; the 0.6–0.7 s migration cost is from one 100k index on this
VM, not from a real user library; and the area is still a local projection — the
tests pin small rings, not a 100 km or polar polygon, where it remains an
approximation.

### 2026-11-26 (cancellable exports) — one progress bar, one Cancel

Exports now have the same shape as import: a callback carrying counts and an
`AtomicBool` that a second command can set.

* `ExportProgress { phase, done, total }` mirrors `ImportProgress`; the phases
  already existed for the KMZ.
* Every writer has a `_with` form — CSV, XLSX, PDF, the HTML summary, the area
  KMZ (`export_area_cancellable`) and the dataset export
  (`export_with_clip_cancellable`, over the core's `export_dataset_with`). The old
  names delegate with a flag nobody sets, so existing callers and tests did not
  change.
* **Where cancellation bites:** every 256 rows while a tabular file is built,
  every 400 features while a KMZ's markup is loaded, and once more before any
  file is written. Each writer builds its bytes in memory and then does one
  atomic rename, so a cancelled job creates no file, leaves no `.part`, and does
  not touch an earlier export.
* **The window:** the four export commands and the KMZ command register their
  flag in the same slot `cancel_operation` reads and emit the same `progress`
  event, so one bar and one Cancel button serve both jobs. The label reads
  "Writing 50,000 of 100,000 features…".

**Numbers** (`bench_xlsx`, 100k features, release):

| | |
|---|---|
| Workbook written | 2.01 s, 5.9 MB, 304.3 MB peak allocation, 324.0 MB process RSS |
| Progress | ended at 100,000 of 100,000 |
| Cancelled at 50,000 | returned in 0.47 s, no file left |
| Import, same run | 5.42 s (this VM ran ~2× slower than the session that measured 2.45 s) |

**Tests:** `crates/geopoint-app/tests/export_cancel.rs` (7): progress is monotonic,
ends at the total, and the CSV has 601 lines; CSV, XLSX and PDF cancelled
mid-build return `LibraryError::Cancelled` and leave neither file nor `.part`; the
KMZ stops between 400-feature load chunks; an earlier file survives a cancelled
export byte for byte; a flag already set writes nothing. `cargo test --workspace`
**256 passed**.

**Not cancellable, deliberately or not:** the row query (`report_rows`), the
selection, and the KMZ validation re-import each run to completion. The first two
are single queries measured in fractions of a second at 100k; validation is why a
cancel arriving after the file is written is ignored — reporting a complete file
as cancelled would be a lie, and truncating it would be worse.

**Not verified:** no window, so the shared bar and the Cancel button have not been
clicked; no file has been opened in Excel, Google Earth or a PDF reader, so the
formats' inspection criterion stays open; the 100k cancel figures are from the
synthetic workbook, not a real KMZ.

### 2026-11-26 (release runbook) — Phase 7's paper half

`RELEASE.md` now holds the parts of Phase 7 that do not need Windows: install
notes, SmartScreen guidance, data locations, manual backup/restore, known
limitations, and clean-VM checklists for install, upgrade and uninstall. **No
installer was built and nothing in the checklists has been run.**

**What was taken from the code rather than assumed:**

* The data root is `%APPDATA%\com.geopoint.desktop` — `startup::data_dir_for`
  joins `APPDATA` and the bundle identifier — and it holds `library.db` (plus WAL
  and SHM), `originals\<sha256>.kmz`, `exports\`, `scratch\`, `logs\` with
  `startup.log` and crash reports, `prefs.json` and `instance.lock`.
* `library.db` is derived and rebuildable from `originals\`; `originals\` is the
  source of truth and content-addressed, so a re-import after losing the index
  deduplicates rather than duplicates.
* Installer configuration is NSIS + MSI, `currentUser`, `embedBootstrapper`,
  unsigned, with no `licenseFile` or publisher metadata set.
* Upgrading re-measures an existing index once on first open (schema 6), about
  0.6–0.7 s per 100k features.

**What the document refuses to promise, because the code does not do it:**

* There is no backup feature, no `.geopointbackup`, no pre-migration snapshot and
  no in-app restore. Backup is a manual folder copy; the doc gives the procedure,
  the partial-loss table and the "quit first" rule for SQLite's WAL.
* **Downgrade is not refused.** An older build re-stamps the schema and carries
  on; the doc says so and treats downgrade as unsupported.
* The richer storage layout in `PROJECT_ARCHITECTURE.md` §13 (`config.json`,
  `datasets\`, `selections\`, `backups\`, `cache\tiles\`, relocatable root) does
  not exist in the code; the doc describes what ships and flags the drift.
* No licence page appears in the installer until `licenseFile` is set.

**Checklists:** A (install, 11 steps, including opening every export in Excel,
Google Earth and a PDF reader — which is also Phase 6's open criterion), B
(upgrade v1→v2 with originals hashed before and after, migration observed once,
downgrade recorded), C (uninstall leaving user data intact and a reinstall
reconnecting). A measurement table records installer size, cold/warm launch, idle
memory and import time; every cell currently reads "not measured".

**Checks:** documentation only; no source file changed, so no test run was
needed. Phase 7 stays **not started**: its exit criteria all require a built
installer on a clean VM, and this environment has no Windows.

### 2026-11-26 (coordinates) — a point can be typed, not only clicked

The Area panel now has a coordinate field above the longitude/latitude boxes:
paste `41.8781, -87.6298`, `41°52'41.2"N 87°37'47.3"W`, `41 52 41.2 N 87 37 47.3 W`,
`N41.8781 W87.6298`, `87.6298W 41.8781N` or `51°30.5'N 0°7.5'W`, press Enter, and
the map flies there and the radius centre moves. The parse lives in
`src/coords.ts` with no new dependency, so the browser demo has it too; the
placeholder shows the current centre in decimal degrees, so the accepted form is
visible without opening a manual.

**One centre, not two.** The field calls the same `setCenter` a map click calls,
so the preview count, the radius ring, the saved area and the export all describe
the point that was typed. The parser returns only `{ lat, lon }`; nothing
coordinate-like is stored twice.

**What it refuses instead of guessing** — each message names the number and the
limit: unreadable characters, one coordinate, three numbers, more than two
coordinates, minutes or seconds at 60 or more, latitude past ±90, longitude past
±180, a sign that contradicts a hemisphere letter (`-41.8781 N`), two latitudes
or two longitudes, and fractional degrees followed by minutes.

**Order:** bare numbers are latitude first, longitude second, the order map links
use. A hemisphere letter overrides position, so `87.6298W 41.8781N` is read
longitude first; the letters decide, not the order.

**Checks:** `npx vitest run src/coords.test.ts` — 27 passed (decimal with comma
and with space, hemisphere before and after, letters deciding order, DMS with and
without symbols, DM, southern/western signs, unicode primes, tabs and newlines,
poles and antimeridian, both round-trips through `formatCoordinates` and
`formatDms`, and 13 refusals). `npm run build` (type-check + bundle) passes;
`npx vitest run` — 68 passed in two files. No Rust file changed, so the cargo
suite was not re-run.

**Not done:** device GPS is still absent, so Phase 4 stays partial; the field has
never been typed into a real window, and the map fly-to that follows a parse is
unverified visually.

### 2026-11-26 (address lookup) — ADR-024, a client behind a checked transport

Phase 4's address gesture is built as ADR-024 records it. The decision was weighed against the two
offline options first, because "no network" is this app's default posture: a self-hosted Nominatim or
Photon planet is 90–100+ GB plus a database and daily re-imports; a bundled `cities500` gazetteer is
5–12 MB but answers towns, not the street address the journey starts from. Both were rejected for v1,
and the Nominatim client was chosen with the policy's constraints implemented in the client itself.

**What the client does.** `crates/geopoint-app/src/geocode.rs`:

* one request per explicit action, never on keystroke — the policy forbids autocomplete;
* `spacing_wait` is a pure function and the last request time is persisted in the cache database, so
  a restart does not reset the 1 s gap;
* answers cached in `<app-data>/cache/geocode.db` (SQLite, WAL) for 30 days, capped at 2,000 entries,
  keyed by provider + normalised query + limit, so two providers never mix;
* `User-Agent: GeoPoint/0.1.3 (+repo URL)`, ODbL attribution in the reply, `limit` clamped to 1..=10;
* 429 becomes "try again in N seconds" from `Retry-After`, a network failure tells the user to type
  coordinates, and a place with unusable coordinates is dropped rather than plotted;
* only the last-request timestamp is stored — not a log of queries, which would be a diary of where
  the user looked. ADR-011 asked for a "persistent request log"; that part is deliberately not built.
* the transport is behind `GeocodeTransport`: `ureq` in the app crate, a fake in tests. That is why
  the spacing, cache, URL, parsing and error mapping are all covered without a network.

**In the window.** The Area panel gains "Search an address" above the coordinate field: a button or
Enter searches once, the results list shows each place with its Nominatim type, clicking one sets the
same `setCenter` a map click sets, and the attribution line sits under the list. Errors and "no place
found" use the existing `.coord-error` line.

**Checks.** `cargo test -p geopoint-app --test geocode` — **18 passed** (cache hit and normalised key,
TTL expiry, request URL and UA, percent-encoded unicode query, 429 with and without `Retry-After`,
refusal not cached, transport failure, unreadable body, dropped places, bbox reordering, limit clamp,
empty query, two searches spaced by the clock, the pure spacing rule, damaged cache row, provider
keying, endpoint scheme, attribution/UA defaults). `cargo test --workspace` **274 passed** (was 256);
`cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings` clean;
`npm run build` (tsc + vite) clean and `npx vitest run` **68 passed**.

**One live request.** Through the real `ureq` transport, from this Linux VM, `Brandenburg Gate, Berlin`
returned **one** place — "Brandenburger Tor, 1, Pariser Platz, …, Berlin, 10117, Deutschland" at
52.5162699 / 13.3777034, type `gate`, with a bbox — in 0.18 s, and the request was not refused, so the
User-Agent and URL shape are accepted by the public service. CI makes no network call: the test suite
is entirely fake-transport.

**Not verified.** No window, so the field, the results list, the busy/disabled states and the
attribution line have never been rendered or clicked; `src-tauri` was not compiled here (no GTK on
this VM, no root), so the new `search_address` command is type-checked only by inspection, exactly
like every other shell command in this project; one query from one host is not evidence about
rate-limit behaviour under load; there is no reverse geocoding, no Photon shape, and no Settings field
for the endpoint (it is `prefs.json` → `geocode_endpoint` for now). The per-application 1 req/s ceiling
means a widely distributed build has to point at its own instance.

**Next.** Device GPS, which needs a permission path and a Windows run to verify; then Phase 6's open
criterion — opening the four export formats in their real applications — which still needs Windows.

### 2026-11-26 (interface pass) — the action above the fold, and a map that reads as a map

An interface review with the app actually rendered (dev server in Chromium at 1440×900, 1366×768 and
760×900) found two problems that no test was going to catch.

**Measured before.** At a 768 px-tall window the panel held **1,662 px** of content, and the one
action the product exists for — `Export area as KMZ…` — sat about 1,500 px down, below the demo
notice, the dataset search, the area fields, the saved areas, the explorer blurb, the base map, the
units and the diagnostics. The offline base map drew a **fixed 10° graticule**, so at the parcel zoom
every export happens at it drew nothing at all and the canvas read as an empty void.

**What changed.**

* **One export readout, pinned to the panel's bottom edge.** Count, land, road, geometry counts, the
  sample names, the clip toggle and the Export button in one opaque bar (`position: sticky; bottom:
  0`), so the number and its action stay in view while the map is dragged. Panel content is now
  **1,213 px**; at 1366×768 and 1440×900 the bar does not cover the radius control (measured overlap
  −13 px and −145 px) and the Export button is inside the viewport.
* **Order follows the job.** Datasets → Area → export feedback → dataset search → saved areas →
  explorer; the configuration sections (base map, units, storage, first-run check) move behind one
  `Setup` disclosure, and the longitude/latitude inputs behind an `Exact centre` summary that already
  reads their values out.
* **Map chrome, the signature.** An adaptive graticule (30° down to 0.001°, from the visible bounds),
  a scale bar computed from the map's own projection, and the pointer's coordinates in a bottom-left
  readout. All three answer "where am I and how big is this?", and all three are written through refs
  plus `requestAnimationFrame`: a pointer moving across the map must not re-render 1,900 lines of JSX
  at 60 Hz.
* **Type and colour.** Section headings move from 11 px tracked capitals to 12 px sentence case with a
  hairline rule between groups; body 13.5 px, hints 12 px, tabular numerals wherever a number can
  change, the radius label carries its unit, and longitude/latitude are labelled in degrees. Teal is
  now the app acting, amber is the area being chosen; the demo banner left the panel for the map and
  lost its teal tint, and every interactive control gained one `:focus-visible` ring.

**Verified in the browser** (the authenticated dev-server preview, Chromium through Playwright):
`npx tsc --noEmit` clean, `npm run build` clean, `npx vitest run` **68 passed**, no console errors;
the graticule, scale bar (`500 m` / `1 km` at the demo zooms), cursor readout (`53.399949,
−1.491867`), the pinned bar and the narrow layout all rendered and were measured as above.

**Not verified.** No Tauri window (this VM has no GTK and the account is not root), so this is
Chromium's rendering of the WebView's target, not WebView2's; keyboard traversal and the focus ring
were not exercised; hover coordinates and the scale bar have no automated test, so a regression there
would be caught only by looking again. The street basemap still requests OSM tiles directly from the
WebView — ADR-010 wants the `geopoint://tile` proxy, which does not exist yet — so a browser preview
with street tiles selected is not how the shipped app is meant to fetch them.

### 2026-11-26 (interface pass 2) — keyboard, table, and the small frictions

Second pass over the same rendering, aimed at the interactions a repeated job runs into rather than at
layout.

* **Radius presets.** Four chips — 250 m, 1 km, 5 km, 25 km — labelled through `formatLength`, so they
  read `0.25 / 1.00 / 5.00 / 25.00 km` in kilometres and follow the reader when they switch to miles or
  feet. The active size is marked with `aria-pressed`, and the row fits one line at the panel's width.
* **Status is a toast, not a paragraph.** Messages move over the map (`role="status"`, dismiss button,
  9-second auto-clear) instead of occupying a line in the panel and pushing the controls down. The
  panel line was also being overwritten by the next action, which is how a failure could disappear
  unread.
* **Sortable explorer headers.** Name, Folder, Type, Land and Length are buttons with `aria-sort` and
  an arrow; clicking the active column flips direction. They share one `sortBy` with the existing
  picker, so the two cannot disagree, and "Document order" stays reachable through the picker.
* **Escape closes what covers the map** — the inspector first, then the explorer.
* **Copy coordinates** in the inspector, with the refusal case (no clipboard permission) reported as a
  toast rather than a silent no-op.
* **The chrome maths moved into `src/mapwidgets.ts`** (`graticuleStep`, `scaleBar`, `metresBetween`)
  with 10 vitest cases, because a scale bar that lies is worse than no scale bar and nothing else
  would have caught it.

**Verified in Chromium:** clicking `10.00 km` set the radius field to 10000 and re-measured the area
(22 features, 267.01 ha); a feature click opened the inspector; Copy produced the toast “Coordinates
copied.”; the toast disappeared after 9.2 s and by its close button; Escape removed the inspector; the
Land header took `aria-sort="ascending"` and the table kept its 22 rows; the chips render in one row
and the toast does not overlap the map notes at 1440×900. `npx tsc --noEmit` and `npm run build` clean,
`npx vitest run` **78 passed** (was 68).

**Not verified:** no WebView2 window; screen-reader announcements (`role="status"`, `aria-sort`,
`aria-pressed`) are set but were not heard; keyboard-only traversal of the whole panel is untested.

### 2026-11-26 (interface pass 3) — the map without a mouse, messages that outlive the toast

* **Radius presets follow the unit.** `radiusPresets(unit)` in `units.ts` returns four round sizes
  *in the unit being read* — 250 m / 1 / 5 / 25 km, ¼ / 1 / 5 / 25 mi, 1 000 / 5 000 / 10 000 / 25 000 ft
  — converted exactly, because rounding to whole metres breaks the promise: 1 000 ft is 304.8 m, and
  305 m prints back as “1,001 ft”. The numeric radius field now takes a fractional radius (`step="any"`)
  and shows one decimal, since a mile is 1,609.344 m.
* **The map is a keyboard surface.** The canvas has a tabindex, an accessible name (“Use the arrow keys
  to pan and plus or minus to zoom”), a `:focus-visible` ring, and the Area hint says so.
* **Messages outlive their toast.** The last twenty are kept for the session (newest first, repeats
  collapsed) in a new Setup → Messages section with timestamps and Clear, so a failure is still readable
  after the nine-second toast has gone.
* **`prefers-reduced-motion`** turns transitions off.

**Verified in Chromium at 1440×900:** the chips relabel on a unit change (km → mi → km) and clicking
“1.00 mi” sets a radius of 1609.344, shown as 1609.3; with the canvas focused, `=` zooms and the scale
bar follows 1 km → 500 m → 200 m and back, and ArrowRight changes the rendered canvas (pan works); Copy in
the inspector raises “Coordinates copied.” and Setup → Messages then shows “06:05 PM Coordinates copied.”
on one line. `npx tsc --noEmit` and `npm run build` clean, `npx vitest run` **82 passed** (four new cases
for the presets).

**Not verified:** no WebView2 window; the toast sits over the inspector at very narrow widths (the 384 px
fallback, not the desktop window); arrow-key panning was confirmed by the canvas pixels changing, not by
reading the camera, because the panel's centre readout reflects the chosen centre rather than the live
map; screen-reader announcements were not heard.

### 2026-11-26 (interface pass 3 fix) — the slider can hold the number the chip promised

* **The radius slider was a 100 m grid.** `step={100}` on a 100–50,000 m range meant a preset could
  set 1,609.344 m but the thumb's nearest legal value was 1,600: the control disagreed with the readout,
  and any movement snapped the radius to the grid and released the chip that had set it. The range input
  now carries exact metres (`step="any"`, rounded to a tenth of a metre on drag), so 250 m and
  1,609.344 m sit on their own values and the chip stays pressed.
* **`step="any"` changes the arrow-key step** to about (max−min)/100 ≈ 499 m, so `nudgeRadius`
  intercepts the four arrows and keeps the familiar 100 m nudge; Home, End, PageUp and PageDown keep the
  browser's own behaviour.

**Verified in Chromium at 1440×900:** Length set to miles and the “1.00 mi” chip clicked leaves the range
input at `1609.344`, the chip `aria-pressed="true"` and the readout “1.00 mi”; ArrowRight then gives
`1709.344`, no pressed chip and “1.06 mi”, so the keyboard nudge is 100 m rather than the step-"any" jump;
switching to metres and clicking “250 m” gives `250` with its chip still pressed. `npx tsc --noEmit` and
`npm run build` clean, `npx vitest run` **82 passed** (unchanged; the slider is markup, and the preset
arithmetic it reads is already covered).

**Not verified:** no WebView2 window, so the same control was not exercised in the shipped shell.

### 2026-11-26 (release) — v0.1.4 on `main`, built on GitHub's Windows runner

* **`main` is v0.1.4** (`26c3386`, two commits on `4e72efe`): the address lookup, the interface
  passes and the radius-slider fix, then the version bump and the release notes. This session's VM
  had no GitHub credential, so the push used a temporary write deploy key made through the connected
  GitHub app and deleted immediately afterwards; nothing was force-pushed, and the tree is the same
  one the local checks passed on.
* **The tag build is the Windows build.** `windows-build.yml` ran on `windows-latest` from `v0.1.4`
  (Actions run 45911547169): `npm ci`, then `npx tauri build --bundles nsis --features
  custom-protocol` — 18 minutes cold — then the portable folder. It attached
  `GeoPoint-windows-x64-setup.exe` (6,867,262 bytes, sha256 `801e9756…`) and
  `GeoPoint-windows-x64.zip` (6,637,976 bytes, sha256 `15d2a50c…`) to the v0.1.4 pre-release, and the
  tag/version check passed (`v0.1.4` = `package.json` 0.1.4).
* **The release is a pre-release and unsigned**, as before. The two assets are larger than v0.1.3's
  (4.6 MB → 6.9 MB installer) because `ureq` and its TLS stack are now linked in for address search.

**Not verified:** neither v0.1.4 artifact has been launched on Windows, so first-run behaviour and the
new address field in the shipped WebView2 are unobserved. Signing and timing against real 100–500 MB
KMZ files remain open, as in v0.1.3.

### 2026-11-27 (fix) — v0.1.4 rejected the area the window sent, so nothing could be saved

* **The first real run found the bug the tests could not.** Saving or exporting in the v0.1.4 shell
  failed with `invalid args 'area' for command 'export_area': missing field 'radius_m'`. `AreaDto`
  carried `rename_all = "camelCase"`, which renames the enum's *variants* only; the circle's field was
  still `radius_m` on the wire, while `src/api.ts` `AreaSpec` sends `radiusM`. Every command taking an
  area was affected — `prepare_export` (the preview), `areas_add` and all five writers.
* **`rename_all_fields = "camelCase"`** carries the convention into the fields, which is what
  `ExplorerQueryDto` already does with its struct-level `rename_all` (`dataset_id` → `datasetId`). The
  TypeScript type is unchanged; the wire now matches it.
* **Two unit tests pin the payload** (`circle_arrives_with_the_camel_case_radius`,
  `polygon_arrives_as_lon_lat_pairs`): the window's circle and ring JSON must deserialize. The browser
  demo never crosses this boundary, which is why no front-end test could have caught it.
* **Version 0.1.5**, so the fix can ship: the same tag-driven Windows workflow builds it.

**Verified:** a standalone crate with the same serde (1.0.229) reproduces `AreaDto` exactly — the
camelCase circle parses with `radius_m = 1609.344`, the ring parses as three points, and the old
snake_case key is now rejected; `npx tsc --noEmit` and `npm run build` clean, `npx vitest run`
**82 passed**.

**Not verified locally:** the shell still cannot be compiled here (no GTK/WebKit headers), so the Rust
change is checked by the Windows CI job (`cargo check --all-targets`, which compiles the new tests) and
by the tag build. The fix itself has not been exercised by saving a KMZ in the app — that needs Windows.

### 2026-11-27 (tests) — the `AreaDto` tests are now run, not just compiled

* **Compiling a test is not running it.** The `Checks` workflow's `shell` job ran
  `cargo check --manifest-path src-tauri/Cargo.toml --all-targets`, which does build `#[cfg(test)]`
  code, but no job ever executed the shell's test binary — so the two payload tests added with the
  v0.1.5 fix would have stayed green no matter which key names the enum asked for.
* **The `shell` job now runs `cargo test --manifest-path src-tauri/Cargo.toml --lib`** between the two
  `cargo check` steps. It runs in that job rather than the Linux `checks` job because the shell crate
  needs WebKit/GTK headers on Linux and WebView2 on Windows; the Windows runner is already there and
  it is the toolchain the shipped exe uses. `--lib` keeps it to the library target, so only the
  crate's own unit tests run — no GUI, no window, no `generate_context!` runtime.
**Ran on the push (`1d8bf97`, Actions run 45921306585):** the `checks` job passed, and in the
`shell` job the new step "Test the shell's payload contracts" ran from 01:15:46 to 01:20:29 UTC and
**passed**, followed by the release `cargo check` (69 s) and a green job. The test step adds about
4.5 minutes to the Windows job — the link plus a cold dev-profile build of the Tauri dependency graph,
which `cargo check` never needed.

**Not verified:** the step's log was not read to the end (the job log is ~1 MB and the download only
returns its head), so "2 passed" is inferred from the step's exit status, not seen. What is pinned is
that a failing assertion, a panicking `expect`, or a non-compiling test now turns the push red instead
of staying invisible. A tag build still runs `npx tauri build` alone, so tagging a commit whose tests
never ran remains possible; running them there as well is an open item, not part of this change.

### 2026-11-27 (drawing) — the map pans while the draw tool is active

* **Draw mode owned the left button.** A drag traced and `dragPan` was disabled, so choosing
  **Draw area** made the map impossible to move except with the wheel and the arrow keys. The tool now
  shares the button: a plain drag pans, a click leaves a corner, **Shift+drag** traces, and a press on
  a corner handle still moves it. `boxZoom` is off because MapLibre's box zoom already claimed
  Shift+drag; nothing used it (ADR-025).
* **The click is checked against the press.** `isClick` (4 px slop, `src/mapwidgets.ts`) stops a pan
  or a handle drag from leaving a corner where it ended. A handle drag and a trace disable `dragPan`
  for their own duration, and a window `mouseup` gives it back, so a release outside the window cannot
  leave the map stuck.
* The hint under the mode switch now says which gesture does what.

**Verified in the cloud browser** (384×745, dev server, offline grid): after selecting **Draw area**, a
left drag of 120×50 px moved the coordinate under a fixed screen point from 53.399225, -1.500500 to
53.387668, -1.547017 and left the corner count at 0, so the drag panned and placed nothing; three
clicks then read 1, 2 and 3 corners; dragging the first corner handle 30 px left the count at 3 while
the outline moved; Shift+drag read 11 corners with the scale bar still at 2 km, so no box zoom ran;
and a further drag with those 11 corners in place moved the coordinate under the same screen point to
53.398763, -1.503601 without changing the count. No console errors (only WebGL `ReadPixels`
performance warnings from the automation). `npm run build` clean, `npx vitest run` **85 passed**
(3 new `isClick` cases).

**Not verified:** the Tauri window (it cannot be built here), a real mouse on Windows, touch input, and
whether Shift is discoverable without reading the hint. Separately observed: the `.map-note`
"Offline grid" paragraph covers a 288×51 px strip at the map's top-left and swallows clicks there —
pre-existing, not caused by this change.

### 2026-11-27 (trackpad) — arm the pen from the panel, and make the corner handles hittable

* **Shift+drag was a laptop-hostile gesture.** Holding a modifier while tap-dragging on a trackpad is
  the awkward part of the previous change, so tracing is now armed: a **Trace with drag** button in the
  draw panel turns the next drag into a traced outline, then the button clears itself and dragging pans
  again, so the mode can never be left unable to move. Shift+drag still works as a one-off. An armed
  press that never moves still leaves a single corner, so arming and clicking is not a dead end.
* **A 9 px handle is a hard target for a trackpad.** Handles are drawn 11 px across (`circle-radius`
  5.5, stroke 2) and hit-tested in a square of `HANDLE_HIT_PX` = 9 px each way around the pointer
  (`handleHitBox`, `src/mapwidgets.ts`), used by both the press and the hover cursor.

**Verified in the cloud browser** (384×745, dev server): with the pen off, a drag moved the coordinate
under a fixed screen point from 53.394140, -1.493135 to 53.384893, -1.530349 and left 0 corners; the
button then read "Trace with drag" / `aria-pressed=false`. Armed, it read "Tracing — drag the map" /
`true`, six paced drag steps produced six corners, the coordinate under the fixed point did not move
(so the map did not pan), and the button returned to "Trace with drag" / `false` on release; the next
drag panned (53.384893, -1.530349 → 53.392291, -1.496236) with the corners unchanged. Corner handles:
the cursor is `pointer` 7 px away from a corner and empty 20 px away, and a press 7 px off a handle +
drag left the corner count at 3 with the map unmoved, while a press 20 px clear of every handle panned
with the count still 3. `npm run build` clean, `npx vitest run` **87 passed** (2 new `handleHitBox`
cases).

**Not verified:** a physical trackpad (the automation is synthetic mouse input), the Tauri window,
Windows. Two-finger scroll still zooms rather than pans — MapLibre's default and the web-map
convention, deliberately unchanged.

### 2026-11-27 (tolerance) — a trackpad click is a click, and the notes stop eating them

* **A careful trackpad click was landing as a pan.** The press-to-release slop was 4 px, a mouse
  number; a finger settling on the trackpad button drifts more than that, so the gesture was read as
  a drag: the map nudged and no corner appeared. `CLICK_SLOP_PX` is 8 px now. MapLibre had the same
  problem from the other side — its own `clickTolerance` default is 3 px, below which a press starts
  panning — so the map is constructed with `clickTolerance: CLICK_SLOP_PX`, one threshold for both
  tests. Raised on one side only, a shaky click would place a corner and move the map under it.
* **The "Offline grid" note swallowed map clicks.** `.map-notes` is a column of static paragraphs in
  the map's top-left, and it sat over the map's own canvas: a click there hit the note, not the map.
  `pointer-events: none` on `.map-notes` makes the whole note stack click-through; nothing in it is
  a control, and each note still shows and still selects as text.

**Verified in the cloud browser** (384×745, dev server, draw mode): the note's box measured
225×33 px at 12, 69 and computed `pointer-events: none` on both the note and its container; a click
inside that box took the corner count 0 → 1, where the same click used to be swallowed. A press at
(120, 200) with a 5.8 px drift before release took the count 1 → 2 with the coordinate under a fixed
screen point unmoved (53.378881, -1.458634 before and after), so the drift neither panned the map nor
lost the corner. A 120×30 px drag starting well clear of both handles still panned — that coordinate
moved to 53.385818, -1.412117 — with the corner count unchanged at 2, so panning is not what the
wider tolerance took away. No console errors. `npm run build` clean, `npx vitest run` **88 passed**
(1 new `isClick` case, and the pan case moved from a 3 px to a 14 px drift now that 4 px is inside
the slop).

**Not verified:** a physical trackpad, the Tauri window, Windows. The 8 px figure is a judgement
about finger drift, not a measurement of it; if it still feels wrong on the laptop, it is one
constant in `src/mapwidgets.ts`, shared by the map through `clickTolerance`.

### 2026-11-27 (field sheet) — the window rebuilt as a survey sheet

**Rebuilt** (`src/styles.css` rewritten, `src/App.tsx` panel and map chrome restructured):

* **Palette.** Drafting paper `#eceee9` with ink `#161b1a`, and only two marks: mapping green
  (`#14513b` line, `#1f7a57` at 16 % fill) for dataset features, boundary magenta `#b02063` for the
  area being chosen. Ink is chrome and action; magenta is only the area, so the slider head is
  magenta and every button is ink. A light 6 % magenta wash inside the ring instead of 10 %, which
  had turned a 2 km circle pink.
* **Type.** Barlow 400/500/600 for text, IBM Plex Mono for every figure — count, measurements,
  coordinates, table columns, timestamps. Both bundled through `@fontsource` (2 new dependencies,
  ~180 KB of woff2) because the app promises to work with no connection.
* **The panel is two tabs.** **Area** (mode, address, coordinates, presets, radius, cut-geometry,
  progress, last export) and **Library** (datasets, name search, saved areas, explorer, setup).
  Import is one quiet button in the header, so the window has a single filled primary: **Export
  KMZ…** in the map collar. Before: nine sections and 1 230 px of content in a 768 px window, with a
  sticky export strip covering the panel's own last instruction.
* **Collars.** The reading (count, land, road, geometry counts, sample names) sits above the map and
  the scale, pointer position, truncation warning and base-map name below it. The floating notes
  that used to occupy the map's top-left are gone, which also removes the last thing that could sit
  over that corner of the canvas.
* **The offline grid reads as drawing paper**: `#c3cbc0` graticule on paper rather than a near-black
  field with a `#1b2836` grid. The default base map is now the designed state.
* Explorer, inspector, toast (now the one inverted surface), progress bar, focus ring and the
  slider (hairline track, 12 px magenta head) restyled to match; no behaviour changed.

**Verified.** `npm run build` clean; `npx vitest run` **88 passed**. In the cloud browser at
1366×768: panel 316 px, Area pane content 666 px in a 666 px pane (no scrolling), map canvas
1050×691, bottom collar 26 px; the export button is the only filled control and sits at the top
right of the collar; the key sits 22 px above the pane's foot. Contrast on paper: hint and labels
5.44:1, figures 8.28:1, the count 14.91:1. At 384×745 the top collar wraps instead of clipping
(button right edge 374 px in a 384 px window, no horizontal overflow). Draw mode: instructions and
the corner count are two paragraphs, and the empty count renders as a muted rule. No console errors.

**Not verified:** a physical trackpad, the Tauri window, Windows, real OSM raster tiles under this
palette, and legibility on a dimmed laptop outdoors. Screenshots: `artifacts/ui-sheet-final2.png`
(Area), `ui-sheet-library.png`, `ui-sheet-draw3.png`, `ui-sheet-narrow3.png`; the previous look is
`ui-desktop-before.png`.

### 2026-11-27 (basemaps) — street by default, satellite as an option, OSM's tile server dropped

**Changed** (`src/App.tsx`, `src/styles.css`, `src-tauri/tauri.conf.json`):

* **Street is the default base map**, drawn from **OpenFreeMap's** Liberty style: vector tiles, no key,
  no request limit, commercial use allowed, with the road casing and labels that raw OSM raster has
  not got. `tile.openstreetmap.org` is no longer referenced anywhere, and is gone from the CSP — its
  usage policy wants a `User-Agent` and `Referer` that a webview cannot set.
* **Satellite** is the Sentinel-2 cloudless mosaic from EOX (~10 m/px, keyless, `maxzoom` 14). Its
  licence is CC BY-NC-SA 4.0, so the panel's own hint says "free for non-commercial use" and the
  collar credits EOX. A commercial licence needs an API key (Stadia/MapTiler): one URL plus one CSP
  host to swap.
* **Offline grid** stays as the third option, unchanged, and still makes no requests.
* **A base map is a style, not a layer** here, so `setStyle` replaces it and takes the overlays with
  it: `addOverlays` now runs on every `style.load` (guarded by `getSource`), the graticule is re-added
  and refilled per style, and a `styleEpoch` counter re-applies the feature/area/handle data from
  state that has not changed. Without it, switching back to street left a clean map with the count
  still reading 14.
* **Readability.** Every overlay stroke is a paper casing under ink: features `#101a16` at 1.7 px over
  a 3 px `#f6f7f3` casing, the area ring `#b02063` at 2 px over a 4.5 px casing. The area wash went
  from 10 % to 7 % because a 2 km circle at 10 % fogged every label under it. Feature fills stay
  green at 20 %, and the sheet key shows a green wash with an ink border.
* **CSP** now allows exactly `https://tiles.openfreemap.org` and `https://tiles.maps.eox.at` in
  `img-src` and `connect-src`.

**Verified** in the cloud browser (1366×768, dev server): street renders with labels, land use and
road casing at 1 km and 5 km scale; the collar reads "OpenFreeMap · OpenStreetMap data"; Satellite
switches in ~6 s, imagery renders and the collar reads "Sentinel-2 imagery · EOX"; Offline shows the
graticule on paper; switching Satellite → Offline → Street leaves the feature layers, the 2 km area
ring and the handles drawn, with the count still 14 — the style swap does not lose the data layers.
No console errors across the three switches. `npm run build` clean, `npx vitest run` **88 passed**.
Screenshots: `bm-street-2.png`, `bm-sat-2.png`, `bm-offline.png`.

**Not verified:** Tauri WebView2 against the new CSP (the preview is Chromium, not the Tauri shell),
Windows, a commercial licence for Sentinel-2, imagery currency where the user actually looks, and
whether 10 m imagery is detailed enough at the zoom a 200 m radius needs.

### 2026-11-27 (basemap switch) — one click on the map instead of three in Setup

**Changed** (`src/App.tsx`, `src/styles.css`): the Street/Satellite/Offline switch is now a 35 px
chip floating at the map's bottom-left instead of a section inside the Setup disclosure on the
Library tab, and that section is removed rather than duplicated. `BASEMAP_OPTIONS` holds the three
labels and their tooltips (the Satellite one carries the CC BY-NC-SA note that used to be panel text).
The explorer now ends 48 px above the bottom edge so it cannot cover the switch, and the Setup
summary drops “base map” from its list.

**Verified** in the cloud browser at 1366×768: the chip measures 176×35 px at (326, 697) with 29 px
buttons, 10 px from the map's left and bottom edges; pressing Satellite inside it switched the base
map (collar read “Sentinel-2 imagery · EOX”, `aria-pressed` moved to Satellite) and pressing Street
switched back. The Area pane still measures 666 px of content in a 666 px pane, so the controls did
not lengthen the panel; Setup no longer matches “Base map”. With the explorer open its bottom edge is
at 694 px against the chip's top at 699 px, so nothing overlaps. `npm run build` clean,
`npx vitest run` **88 passed**. Screenshots: `switch-street.png`, `switch-satellite.png`,
`switch-explorer.png`.

### 2026-11-27 (overlays) — checked the chip at every width and fixed four collisions

**Measured** (1366×768 with the explorer open and a row clicked, which is the normal path because
clicking a row opens the inspector), then fixed in `src/styles.css` and `src/App.tsx`:

* **The inspector covered the explorer** at 1366: its filter row and close button were underneath.
  Now `≥1120 px` puts them in two columns (`explorer { right: 356px }`), `820–1119 px` in two vertical
  bands, and `≤760 px` the explorer steps aside while the inspector is open and returns when it
  closes. The map container carries `with-inspector` / `with-explorer` modifiers so the layout can
  depend on what is actually open.
* **The chip was buried** at 384: under the inspector and under an expanded attribution. It now sits
  40 px up at `≤820 px`, above the attribution, and everything else moves above it. Caps are
  `calc(100% - 94px)` / `calc(100% - 95px)` measured from the chip, not percentages — a percentage cap
  collided with the fixed-height chip as soon as the window got taller.
* **The page was 942 px wide inside a 768 px window** — a horizontal scrollbar and a cropped
  inspector. This predates the base-map work: `.stage` declared rows but no columns, so its implicit
  `auto` column sized to the collar's max-content (≈626 px). It now declares
  `grid-template-columns: minmax(0, 1fr)`.

**Verified** at 384×745, 384×900, 768×1024, 900×700 and 1366×768 with the explorer open and a row
clicked: `document.scrollWidth` equals the viewport at every width, and the chip/explorer/inspector/
attribution intersections are all empty. At 1366 the explorer ends at 1010 px and the inspector starts
at 1020; at 768 the inspector is fully inside the window (422–758) with no page scrollbar; at 384 the
inspector is 155 px tall and scrolls internally with the chip and attribution clear below it.
`npm run build` clean, `npx vitest run` **88 passed**. Screenshots: `done-1366x768.png`,
`done-768x1024.png`, `done-384x745.png`.

**Not verified:** the Tauri window (Chromium preview only), and the table's own horizontal scroll at
384–900 px, which is by design but cramped.

### 2026-11-27 (positron) — a quieter street map, and a cursor over clickable features

**Changed** (`src/App.tsx`):

* **Street is Positron, not Liberty.** Liberty's orange roads, land-use tints and dense labels were
  what the ink overlay had to be read against; Positron keeps the roads and labels and drains them to
  pale greys, so the features and the area ring are the loudest marks on the map. Satellite and
  offline are unchanged, and the style is still one constant.
* **Radius mode shows a pointer over a feature.** Clicking a placemark opens the inspector and nothing
  said so — the cursor stayed a grab hand. The handler queries the already-rendered features at the
  pointer, stays out of the way while a button is held (a pan keeps its grabbing cursor) and while
  the draw tool owns the cursor.

**Verified** in the cloud browser at 1366×768, dev server, street base map: the map renders pale roads
with labels and the green features, magenta ring and wash sit clearly on top; hovering a 12×8 grid of
points across the map produced `pointer` at 6 of 96 samples over features and the CSS default grab
cursor at the other 90, so the cursor follows the feature, not the map. `npm run build` clean,
`npx vitest run` **88 passed**. Screenshot: `positron.png`.

**Not verified:** the Tauri window (Chromium preview only), and whether the pale style reads well on
a dimmed laptop screen outdoors.

### 2026-11-27 (sized for the actual user) — bigger type, bigger targets, fewer visible controls

Context from the owner: the app is used by an older gentleman with limited computer experience.
That reframes the Field-sheet density as a defect rather than a style.

**Changed:**

* **`src/styles.css`** — the type scale moved up one step everywhere (body 13 → 15 px, labels
  11.5 → 13.5, hints → 13, table rows → 13.5, headings → 14, no panel text below 12.5 px);
  inputs/segments/buttons to ~40 px tall; radius thumb 12 → 20 px on a 3 px track; checkbox
  18 px; base-map chip 35 → 42 px; panel column 316 → 344 px; map row 44 vh → 52 vh in the
  stacked layout; the explorer's bottom offset 48 → 58 px (94 in narrow layouts) to clear the
  taller chip; the demo note hides at ≤1119 px while the inspector owns that corner.
* **`src/App.tsx`** — the typed coordinate pair and the exact-degree fields share one
  disclosure that reads the centre out in its summary; "Cut geometry to the area" →
  "Trim features at the edge" and its hint rewritten; the keyboard-panning sentence removed;
  zoom −/+ buttons added to the base-map chip behind a hairline; the radius number box now
  carries a visible "m"; the explorer's filter placeholder shortened so it no longer clips.

**Verified** at 1366 × 768, 1024 × 768, 800 × 900 and 384 × 745 with the explorer open and a
row clicked: no overlapping pairs between chip, explorer, inspector, attribution and note; page
width equals viewport; active tab scrolls 0 px at the three larger sizes and 294 px at 384
(the taller map costs panel height there). Zoom moves the scale label as expected. Build clean,
88 tests pass. Screenshots: `final-1366.png`, `final-1024.png`, `final-800.png`, `final-384.png`.

**Not verified:** the Tauri window, and real use by the intended user rather than by measurement.

### 2026-11-27 (recalibrated + scaled) — comfortable, not large print; 125 % and 150 % Windows

The owner corrected the brief: the user has less experience with this kind of software, not poor
eyesight. The type scale went back down to a comfortable middle, keeping everything that was about
understanding rather than seeing.

**Changed (`src/styles.css`):**

* Type back to body 14 px, labels and table rows 13, hints 12.5, floor 11.5; controls ~36 px;
  radius thumb 16 px; checkbox 16 px; chip 37 px; panel 332 px. The single centre disclosure, the
  plain wording, the zoom buttons and the radius "m" stay.
* Narrow-layout breakpoint 820 → **1020 px**: the wider chip and the expanded attribution cannot
  share the bottom of a 578 px map, which is what a 910 px window is at 150 % scaling.
* New `@media (max-height: 600px)`: the explorer steps aside while the inspector is open, because
  two bands in a 430 px map left the table with a header, a footer and no rows.

**Verified** at 1093 × 614 (1366 × 768 at 125 %) and 910 × 512 (at 150 %), explorer open and a row
clicked: page width and height equal the viewport at both, Export KMZ fully visible at both, no
overlapping panels. At 512 the inspector now fits its content entirely (300 px for 279 of
content). At 614 the table shows two rows before scrolling. Build clean, 88 tests pass.
Screenshots: `scale2-1093.png`, `scale2-910.png`.

**Not verified:** real Windows scaling (viewports emulated at those CSS sizes in Chromium), and the
laptop itself.

### 2026-11-27 (pipelines) — line features drawn as infrastructure, and a hover highlight

The point of the app is cutting a big oil-company KMZ down to an area; pipelines and pads are what
has to be visible. Lines and polygon outlines had shared one 1.7 px stroke, which read as grey
texture.

**Changed (`src/App.tsx`, `addOverlays`):**

* Polygon outlines keep 3 / 1.7 px; **lines** get a 6 px paper casing and a 3 px ink stroke with
  round joins and caps. Palette unchanged — ink for data, magenta still only for the area.
* Hover highlight via feature state: `promoteId: "id"` on the features source, `line-width` case
  3 → 6 (casing 6 → 10), polygon edge 1.7 → 3, point radius 3.5 → 7. Feature state rather than a
  second GeoJSON source, which needed `setData` per pointer move and rendered nothing.
* Click and hover hit-tests updated for the new `features-edge` layer.

**Verified** at 1366 × 768: lines clearly heavier than polygon edges; hovering line 16 ("Low Fell
circuit") doubles its width (clipped before/after screenshots `pipe-no-hover.png`,
`pipe-with-hover.png`); the pointer sets `feature-state` correctly (`{hover: true}` on the hovered
id). Build clean, 88 tests pass. Full view: `pipelines-final.png`.

**Not verified:** a real pipeline KMZ, dense networks, the Tauri window.

**Open question for the owner:** line features have no place marker or label on the map — a pipeline
is only identifiable by pointing at it. Options and a recommendation are in the reply, not in code
yet.

### 2026-11-27 (line marks) — a pipeline says its name, or offers a dot

Approved recommendation: labels for named pipelines, midpoint dot for unnamed ones. Text along the
line was tried first and abandoned — on a dogleg pipeline the name runs at every angle and some of it
upside down.

**Changed (`src/App.tsx`):**

* `lineMarks()` derives one point per LineString at its middle, carrying `{id, name}`;
  `setFeatureData()` writes features and marks together.
* New source `line-marks` with two layers: `line-name` (horizontal symbol, 12.5 px ink over a paper
  halo, `minzoom 10`) for named lines, `line-mid` (hollow circle) for unnamed.
* `GLYPHS` constant added to the satellite and offline styles so the label layer has fonts on every
  base map (street already ships one).
* `line-mid` and `line-name` added to the hover and click hit-tests.

**Verified** at 1366 × 768: four labels render horizontally at the line midpoints; clicking
"Riverside trail" opens its inspector (LineString, 3.44 km). Dot path verified by temporary inversion
of the name test, then reverted. Build clean, 88 tests pass. Screenshots:
`pipelines-name-marks.png`, `pipelines-name-marks-crop.png`, `label-click.png`.

**Not verified:** unnamed pipelines in a real KMZ, dense label fields, glyph loading in the Tauri
window.

### 2026-11-27 (polygon marks) — pads say their name too

Oil pads are polygons and had nothing on the map. The line marks became feature marks.

**Changed (`src/App.tsx`):**

* `lineMarks()` → `featureMarks()`; source `line-marks` → `feature-marks`; layers `line-mid` /
  `line-name` → `mark-dot` / `mark-name`.
* New `geometryAnchor()` and `ringCentroid()`: lines keep the middle vertex, polygons use the
  area-weighted centroid of their outer ring (largest part for a MultiPolygon), so a pad's label sits
  inside the pad rather than on its fence line.
* Click and hover hit-tests updated to the new layer ids.

**Verified** at 1366 × 768: labels sit inside "Millbrook Common", "Low Fell reservoir" and
"High Tor crags"; the line labels are unchanged; clicking "Millbrook Common" opens the Polygon
feature (80.29 ha). Build clean, 88 tests pass. Screenshots: `pad-labels.png`,
`pad-labels-crop.png`, `pad-label-click.png`.

**Not verified:** unnamed pads in a real KMZ, dense fields, ring-shaped polygons (centroid lands in
the hole).

### 2026-11-27 (release v0.1.6) — ship the readable map

All of the field-sheet and map-legibility work was on `main` but in no installer: the newest release,
v0.1.5, was built before any of it, so the download still had gray pipelines and no names. This cuts
v0.1.6 from the current `main` so the file people install carries the readable map.

**Changed:**

* Version `0.1.5` → `0.1.6` in `package.json`, `Cargo.toml`, `src-tauri/Cargo.toml`,
  `src-tauri/tauri.conf.json` and the two geopoint entries in `Cargo.lock`.
* The release body in `.github/workflows/windows-build.yml` gained a v0.1.6 section for the map work,
  retitled the older version sections as history, and recorded that feature names need network.
* New `README.md`: the repository had no front door at all, so nothing on GitHub pointed at a
  download. It explains the two artefacts, the SmartScreen warning and the demo mode.

**Verified:** `npm test` (88 tests) and `npm run build` pass on the bumped tree; the tag matches the
version check in the workflow; the Windows runner built both artefacts and attached them to the
release.

**Not verified:** neither artefact has been launched — there is no Windows machine here — so a
first-run problem is still possible, and the map changes are only checked in Chromium, not WebView2.

### 2026-11-28 (base map, units) — imagery with roads, and no unit switch

Two complaints with one cause each: the map was not the ground, and the panel asked a question nobody
wanted to answer twice. ADR-031 and ADR-032 record the reasoning.

**Changed (`src/App.tsx`, `src/mapwidgets.ts`, `src-tauri/tauri.conf.json`):**

* **Satellite is now Esri World Imagery with the World Transportation overlay over it**, and it is the
  base map the window opens on. Two raster sources in one style: imagery at `maxzoom` 19, then the
  transparent road and place-name tiles above it. Keyless, about 0.3 m per pixel in settled country,
  and the outline of a pad's fence is legible at the zoom it is drawn at. The Sentinel-2 mosaic it
  replaces is gone — 10 m, seasonal, and nothing on it but colour.
* `BASEMAP_OPTIONS` reordered with Satellite first; the switch, the three hints and the collar
  ("Esri World Imagery · roads") all follow it. Street and Offline are unchanged and still one click
  away.
* **CSP** in `src-tauri/tauri.conf.json` swaps `https://tiles.maps.eox.at` for
  `https://server.arcgisonline.com` in `img-src` and `connect-src`. Nothing else is allowed.
* Attribution is two short strings — "Imagery: Esri, Vantor, Earthstar Geographics, GIS User
  Community" and "Roads: Esri, HERE, Garmin, OpenStreetMap" — chosen so the expanded control stays on
  one line beside the base-map switch at 1366 wide instead of covering it.
* **Units are fixed**: `LENGTH_UNIT = "mi"`, `AREA_UNIT = "acre"`, and the Setup section with the two
  pickers is deleted along with the four imports that fed it. The session still writes `length_unit`
  and `area_unit` (now the constants) so an old `prefs.json` neither fails nor is reinterpreted.
* `scaleBar` in `src/mapwidgets.ts` is imperial: 1/2/5 × 10ⁿ feet to 2,000 ft, then half-mile and
  whole-mile steps, `ft` under a mile and `mi` above. Its tests moved with it.
* The radius box beside the slider is in miles now, two decimals, instead of metres under an imperial
  label; the default radius is one mile, so a fresh window reads "1.00 mi" rather than "1.24 mi".
* The PDF's and the workbook's "Units" note now says acres and miles — it still claimed the window
  could show six units.

**Verified:** `npm test` **88 passed**, `npm run build` clean (tsc + vite). In Chromium through the
preview, at 1366 × 768 on the demo dataset: 48 `server.arcgisonline.com` tile requests, all 200, 15
imagery and 13 road tiles in the first viewport; imagery, road linework and place names render;
Satellite is the pressed segment on load and the collar reads "Esri World Imagery · roads"; the radius
reads "1.00 mi" with `mi` in the box and the four preset chips read 0.25 / 1.00 / 5.00 / 25.00 mi;
the scale bar reads "2 mi"; no Units section anywhere in the panel; no 4xx resource in
`performance.getEntriesByType("resource")`. The attribution control's box starts at x=741 against the
switch's right edge at x=619, i.e. clear of it. Screenshots: `satellite-default.png`,
`satellite-default-1366.png`.

**Not verified:** WebView2 with this CSP (Chromium only), Esri's behaviour on a metered or blocked
link, whether the imagery over this user's own fields is current or high enough resolution, and the
miles radius box on a real trackpad. The Esri terms are recorded in ADR-031: fine for internal use
with attribution, not clean for commercial distribution without a key.

### 2026-11-28 (draw clicking, dataset deletion) — two clicks that did nothing

**Fixed (`src/App.tsx`, `src/api.ts`):**

* **A click on a feature in draw mode added a corner instead of opening it.** The click handler
  returned before the hit-test whenever draw mode was active, so a pipe's details could only be read
  by leaving draw mode and losing the outline. The hit-test now runs first, in both modes: a hit opens
  the inspector, otherwise draw mode leaves a corner and radius mode moves the centre. The hover
  handler runs in draw mode too, so the pointer cursor advertises a clickable feature there; a corner
  handle still outranks a feature under the cursor, because dragging it is a different gesture. The
  layers hit-tested are the thin ones — lines, their names, the dots, polygon edges — so a pad's
  interior is still free ground and drawing across a pad adds corners. The panel hint says so.
* **Delete in the library did nothing.** `onDelete` asked with `window.confirm`, and
  `tauri-plugin-dialog` replaces `window.confirm` with a call to a command the plugin no longer
  registers: it returns a Promise — or nothing — instead of a boolean, so the guard read "no" on
  every click and the delete never ran. Nothing threw, so nothing was reported. `askConfirm()` in
  `api.ts` now uses the plugin's own async `confirm`: a native dialog, awaited, covered by the
  `dialog:default` permission the app already grants, and false when the dialog cannot open (a dialog
  that will not open must never be read as "yes"). The list is also re-read in a `finally`, so a failed
  delete puts the row back instead of leaving the panel claiming something untrue.

**Verified** in the Chromium preview on the demo dataset, map 384 × 305 CSS px: clicked the
"Millbrook" row in the explorer to fly to it, closed the inspector, switched to Draw area, then
clicked the marker at the canvas centre — the inspector opened for **Millbrook** and the outline still
read "0 points so far"; clicking 45 px away added a corner ("1 point so far"); switching to Radius and
clicking the marker still opened the inspector. `npm run build` clean, `npm test` 88 passed.

**Not verified:** the delete path cannot run in the browser demo at all (`isDesktop` is false there, so
the row's × is not rendered) and there is no Windows machine here, so neither the native dialog nor the
delete itself has been exercised. Found while testing and **not fixed**: the explorer's sticky header
intercepts clicks on rows scrolled underneath it, so a row can look clickable and do nothing.

### 2026-11-28 (search) — the box people use could not find a feature

Reported as "I searched for a feature and got no results". The search that works — "Find a place" in the
Library tab — does query feature names and descriptions through SQLite FTS5, prefix-matched per token,
and is covered by six tests in `crates/geopoint-core/tests/text_search.rs`. The box in front of the
user was the one at the top of the Area panel, and it was **address-only**: it called Nominatim and
reported "No place found" for anything that is not a postal address. A pad or a pipeline name is not an
address, so that box could never return one, however it was spelled.

**Changed (`src/App.tsx`):**

* The Area panel's search is now "Find a place" and answers from two sources in one press: the features
  in the loaded KMZ first (local, instant, no network), then the address service. Results are grouped
  under "In this KMZ" and "Addresses"; a KMZ hit opens the inspector and flies the map to it.
* An empty search now says so: *Nothing in this KMZ and no address matches "x". Check the spelling, or
  click the place on the map.* It used to be silence whenever the query was one character, or "No place
  found" when only the address lookup had been asked.
* `goToHit` no longer switches to radius mode before flying to a hit: looking a feature up threw away a
  drawn outline. It also opens the inspector now, which is what the Library list's own copy promised
  ("click a row to open it on the map") and never did.
* The browser demo skips the address half entirely instead of throwing the desktop-only guard.

**Verified** in the Chromium preview on the demo dataset: typing "Low Fell" in the Area panel's search
returns three hits under "In this KMZ" (Low Fell, Low Fell circuit, Low Fell reservoir); clicking the
first opens the inspector for Low Fell; "zzzz-no-such-thing" shows the nothing-matches message instead of
nothing at all. `npm run build` clean, `npm test` 88 passed.

**Not verified:** the same search against the real KMZ — no such file here — and the address half on
Windows, since the demo has no address service. **If it still finds nothing, the likely cause is the
file, not the search:** the index covers `<name>` and `<description>` only. A KMZ whose names live in the
attribute table (`ExtendedData`) has no searchable names and no map labels either, which would also
explain the labels question left open on 2026-11-27. That needs reading the real file's structure.

### 2026-11-28 (search) — one box, not two

The Area panel's search and the Library tab's "Find a place" asked the same question in two places and
answered it differently: the Library one searched the KMZ only, the Area one addresses only (until the
change above). "Why do we need two searches?" had no good answer, so there is one.

**Changed (`src/App.tsx`):**

* The search moved to the top of the Area panel, **above** the Radius / Draw area switch, so it is not
  tied to a mode and works while an outline is being drawn. It is the only search input in the window.
* Deleted with it: the Library tab's "Find a place" section, the `query` and `hits` state, the 200 ms
  debounced search effect, and the `setHits([])` reset on delete. `searchFeatures` is now called from
  `findPlace` alone.
* The Library tab is down to Datasets, Saved areas, Data explorer and the Setup disclosure.

**Verified** in the Chromium preview: exactly one element in the document matches the search
placeholder; the Library tab's headings are Datasets, Saved areas, Data explorer, Settings, Messages;
in Draw area mode "reservoir" returns three KMZ hits (High Tor, Low Fell, Low Fell reservoir), and
clicking High Tor opens the inspector while the mode stays on Draw area with the outline untouched at
"0 points so far". `npm run build` clean, `npm test` 88 passed.

**Not verified:** the same on Windows, and against the real KMZ — as above, nothing here has seen that
file.

### 2026-11-28 (search) — results that outlived their question

A search result belongs to one text in one dataset. The panel kept showing it after the text was gone:
emptying the box left the old hits in place, and deleting the selected dataset left results that
described features which no longer existed (or belonged to the KMZ that had just taken its place).

**Changed (`src/App.tsx`):**

* New `clearSearch()`: empties the feature hits, the address hits, the attribution, the no-match message
  and any error, and bumps `searchText` so a request still in flight cannot put them back. `findPlace`
  now checks `searchText` after each await and drops an answer whose text is no longer in the box.
* Called when the box is emptied (whitespace counts), and from the existing effect on `selected`, which
  is what fires when the selected dataset is deleted or another one is chosen.
* Typing over a result list keeps the list on screen until the box is empty; only the "nothing matches"
  message is withdrawn on the first keystroke, since it describes the old text.

**Verified** in the Chromium preview: after a successful search for "Low Fell" the panel shows three
hits and the "In this KMZ" heading; clearing the box leaves 0 hits, 0 headings and no message. After a
search that matches nothing, the message is shown, and clearing the box removes it. `npm run build`
clean, `npm test` 88 passed.

**Not verified:** the delete case, which cannot run in the browser demo (`isDesktop` is false, so the
row's × is not rendered) — it goes through the same `selected` effect, unexercised on Windows.

### 2026-11-28 (bug dive) — a full pass, and what it found

Scope: all of `src/` read end to end; `crates/geopoint-core/src/search.rs` and the selection path read;
the export/preview selection checked for silent truncation (`selection.rs` passes `usize::MAX`, so the
`limit` in `select_with` never bites on the export path); the running demo exercised with Playwright at
1366×768 and 384×745. `tsc --noEmit` and `npm run build` clean, `npm test` 88 passed.

**Fixed, each reproduced in the running app first**

1. **An emptied number field took the area with it.** `Number("")` is `0`, so clearing the radius box
   set the radius to zero — the collar read "0 features in this area", `—` for land and road, and the
   slider jumped to 100 m, with no message. Clearing a centre field did the same to the map: the summary
   went from `53.40000, -1.50000` to `53.40000, 0.00000` (the Gulf of Guinea). `useNumberField` now
   holds the typed text, reports only finite numbers, and restores the real value on blur.
2. **A typed radius ignored the slider's range.** "500" in the miles box produced a 500 mi radius while
   the slider and the export used its 50,000 m maximum — two different circles from one control.
   `clampRadius` now applies to typed, nudged and restored radii, and the box's `min`/`max` come from
   the same constants.
3. **Typing "1" in the miles box rounded 1,609.344 m to 1,609.3**, which unlit the "1.00 mi" chip that
   had just set that radius. The rounding is gone; the chip stays lit.
4. **A slow measurement could overwrite a newer one**, and a *failed* one left the previous count in the
   collar beside the new area. `previewToken` discards an answer for an area that has since changed, and
   an error clears the count instead of leaving a stale number next to an export button.
5. **The saved-area row printed a metric radius** ("2,000 m radius") in a window that has no unit switch.
6. **"Centre here" moved the area, not the map**: the circle sat off-screen. It flies there now.
7. **Re-reading the dataset list re-fitted the map**, so deleting one dataset moved the view of another.
   Fitting is now tied to a change of selection (`lastSelected`), not to a new array.
8. **Picking an address result in draw mode threw away the outline** (`setMode("circle")`), the same bug
   the feature hits had.
9. **A feature whose id is null was opened as feature 0**, because `Number(null)` is `0` and only `NaN`
   fails `Number.isInteger`. `hitFeatureId` requires a real, non-negative integer.

**Investigated, not a bug**

* **The Data explorer's sticky header.** Isolated the earlier note: at 1366×768 the sticky `th` occupies
  y 374–404 inside the scroll box, rows scrolled under it are covered by an opaque background, and the
  first fully visible row receives the click (`elementFromPoint` → `TD.name`; clicking it opened
  "Cragside"). The old measurement was of the `thead` element, which a sticky `th` does not move, so the
  header never swallowed a click on a row anyone could see. No change made.

**Found, not fixed**

1. **The restored zoom is thrown away.** `session_get` restores `zoom`, then the selection effect's
   `fitBounds` runs on the restored dataset. Centre, radius, mode and ring survive; zoom does not.
2. **The zoom is never saved.** The session effect does not depend on the map's zoom, so the stored
   zoom is whatever it was when some other field last changed.
3. **Address lookup is network-only.** Offline or refused, the panel prints the provider's own error.
4. **No Rust was compiled or run**: no `cargo` in this sandbox. The `search.rs` reading above is a
   reading, not a test; the delete and export paths remain unexercised on Windows.


### 2026-11-28 (session) — reopening where you were

Reported as "the map forgets where I was when it reopens". Two causes, both in `src/App.tsx`:

* **The zoom was saved almost never.** The session effect wrote `map.getZoom()` but did not depend on
  it, so the stored zoom was whatever it had been when the last *other* field changed — drag the radius
  and it recorded the zoom, then zoom twice and close and nothing was written. The map now reports its
  zoom on `load` and on `zoomend` into a `zoom` state, which is what the session carries.
* **The restored zoom was thrown away.** `session_get` restored `zoom`, then the selection effect ran
  `fitBounds` on the restored dataset, replacing it. The saved view is now applied once, after the map
  exists, as one `jumpTo` of centre *and* zoom, and the dataset fit is skipped while that view is
  pending (`restoredView === null` is part of the condition).

Also guarded: a session is not written until the map has reported a zoom (`zoom === null` returns early),
so the empty state at start-up cannot overwrite the stored view before it is restored.

**Verified:** `tsc --noEmit` and `npm run build` clean, `npm test` 88 passed. In the Chromium preview the
zoom path is live — the scale bar moves 2 mi → 2,640 ft as the map zooms in, the feature count stays 10,
and switching to Offline and back to Satellite keeps the zoom (2,640 ft) with no console errors.

**Not verified:** the restore itself, and the session write. The browser demo has no session backend
(`session_get` returns null and `session_put` returns early unless `isDesktop`), so the round trip needs
a Windows run: zoom in on an area, close, reopen — the same view should come back — then select another
dataset, which should still fit to its bounds.

### 2026-11-28 (session) — the initial zoom does not wait for a frame

Follow-up to the entry above. The zoom that the session saves was first reported from the map's `load`
event, which fires only after a complete first frame has been drawn; on a slow or offline start that can
be seconds late, and if the style never finishes it does not fire at all, so the session would keep
`zoom: null` and nothing would be recorded.

`src/App.tsx`: `setZoom(m.getZoom())` moved from the `load` handler into the `style.load` handler, which
fires as soon as the style is parsed and already carries `setMapReady`/`setStyleEpoch`. The transform has
a zoom as soon as the map is constructed, so that value is the real one. `zoomend` still reports every
later change. One extra render per base-map switch, at the same value.

**Verified:** `tsc --noEmit` clean, `npm run build` clean, `npm test` 88 passed.

**Not verified:** the session round trip itself — the browser demo has no session backend — and the
offline-start case the change is for, which needs a Windows run with the network disabled at launch.

### 2026-11-28 (search) — the address half failing in a sentence

The Find box answers from two places: the open KMZ, read from disk, and an address geocoder, which
needs the network. When the geocoder could not answer, the panel printed the provider's own text —
`error sending request for url (https://nominatim…): error trying to connect: dns error: failed to look
up address information: Name or service not known` — which neither names the part that failed nor the
part that still works, and buried the KMZ hits under it.

**Changed (`src/App.tsx`):**

* The address call is caught on its own, so its failure cannot take the KMZ results with it.
  `addressNotice()` turns the failure into one sentence that says what still works: with KMZ hits on
  screen, *"…The names found in this KMZ, above, are unaffected."*; without them, *"Names in the open
  KMZ still work without one: clear this box and search for a pad, pipeline or site."*
* A 429 / rate-limited answer is told apart from an unreachable one: *"did not answer this time — try
  again in a moment"* instead of blaming the connection.
* The provider's raw text is appended to the session's Messages log, so it is not lost for whoever has
  to diagnose it, and it never appears in the panel.
* The notice is withdrawn when the text changes or the box is emptied, like the nothing-matches message.

**Verified** against a stubbed desktop backend in the Chromium preview (`__TAURI_INTERNALS__` faked so
`isDesktop` is true; `search_address` rejecting):

* DNS failure with one KMZ hit: the hit stays ("Well 12 pad"), the notice reads *"Addresses need a
  connection, and that lookup did not go through. The names found in this KMZ, above, are unaffected."*,
  no provider text anywhere in `#pane-area`, and the raw error is in the Messages log.
* 429 with no hits: *"The address service did not answer this time — try again in a moment. Names in the
  open KMZ still work without one: clear this box and search for a pad, pipeline or site."*
* Emptying the box removes the notice; no console or page errors in either run.

Also `tsc --noEmit` clean, `npm run build` clean, `npm test` 88 passed.

**Not verified:** a real dropped connection on Windows — the stub exercises the message path, not the
transport — and the KMZ-only search offline against the real file.

### 2026-11-28 (search) — "without one" needs a connection to refer to

Follow-up on the notice above. The shared tail made the rate-limited wording say *"Names in the open KMZ
still work without one"* — and the sentence it was appended to ("did not answer this time") never
mentions a connection, so the reader is left to guess what "one" is.

`addressNotice()` now builds the two failures separately. The offline wording is unchanged in both of its
forms; the busy wording, when there is nothing to show from the KMZ, says it outright: *"Searching names
in the open KMZ needs no connection: clear this box and search for a pad, pipeline or site."*

**Verified** with the stubbed backend in the preview:
* 429 with one KMZ hit → *"The address service did not answer this time — try again in a moment. The
  names found in this KMZ, above, are unaffected."*
* 429 with no hits → *"…Searching names in the open KMZ needs no connection: clear this box and search
  for a pad, pipeline or site."*
* DNS failure with no hits → unchanged: *"Addresses need a connection, and that lookup did not go
  through. Names in the open KMZ still work without one: …"*

`tsc --noEmit` clean, `npm run build` clean, `npm test` 88 passed.

### 2026-11-28 (panel) — navigation: where am I, and where does this button land

The window did three jobs in one 332 px column, and two of them were easy to lose track of.
Reviewed both tabs at 1366 × 768 (and at 910 × 512, the same window at 150 % scaling) and
changed the structure rather than the paint:

* **The open KMZ is now stated on both tabs.** A strip under the tab bar reads `Working in /
  Sample dataset (fictional) / 22 features · 5 folders`, with `Change` jumping to the file
  list. It was only visible on the second tab, although it decides the search, the count, the
  export and the preview. The strip is not a setting and not a row of the list, so it is
  neither.
* **The tab called Library is now Files**, and the pane holds its own three things: KMZ files,
  Saved areas, and one disclosure named for what is inside it (`Settings, messages, first-run
  check` — it used to say "Setup — storage, first-run check" while containing a message log).
  An empty library says to use `Import KMZ…` at the top instead of showing nothing.
* **The feature table moved onto the map.** It was an `Open` link on the Files tab that drew a
  panel over the map, two levels away from what it opens. It is now a `Feature list` chip in
  the map's own control cluster, beside the base maps and zoom, with a pressed state and a
  tooltip that still says browsing never writes anything.
* **The Area tab is split into two named groups** — `Find a place` and `Shape the area` — with
  the printed rule between them, so searching and sizing are separate blocks instead of one
  long column. The second group carries the current count (`10 features`).
* **The search has a Clear**, which appears only when there is text or a result, and a line
  under it that says what it searches: "Looks in this KMZ first, then in addresses."
* Changing tabs returns the pane to the top instead of to wherever the last visit left it.

Two layout defects found while checking the result at 910 × 512 and fixed with it: the map
control cluster sat on the first line of a two-line attribution (`bottom: 40px` was measured
against a one-line one; now 66 px, with the explorer and inspector offsets raised to match),
and the new strip would have cost 70 px of a 334 px pane, so below 620 px of window height it
drops its counts line and tightens to 49 px.

**Verified** in the preview at 1366 × 768, 910 × 512 and 720 × 900: the strip reads the open
dataset and `Change` lands on Files; `Find` on "Low" returns 3 KMZ hits, `Clear` empties the
box and the list; the `Feature list` chip opens the 22-row table, Escape closes it and the chip
unpresses; Files reads KMZ files → Saved areas → one disclosure; no page errors, no horizontal
overflow at any of the three sizes.

`tsc --noEmit` clean, `npm run build` clean, `npm test` 88 passed.

### 2026-11-28 (map controls) — an action chip is not a fourth base map

The `Feature list` switch was a segment inside the same pill as Satellite / Street / Offline, and its
open state was the same dark fill as the selected base map. Both are true statements about state, and
neither read as a different kind of control: the map looked like it was drawing satellite *and*
"feature list".

* It is now its own chip, 8 px to the left of the base-map pill, with a list mark, the words and a
  caret that points down while the table is closed and up while it is open.
* Its open state is a paper fill with an ink ring and the upturned caret, never the ink fill: the chip
  reports a panel, it does not select a base map. `aria-pressed` became `aria-expanded` with
  `aria-controls="feature-explorer"`, which is what a disclosure is.
* The two chips keep one height (the action stretches to the pill, 39 px), so the explorer's 10 px
  clearance above the cluster and the narrow-window `bottom: 66 px` rule still measure the same edge.

The two states the browser demo cannot reach were then exercised with a stubbed desktop backend
(`__TAURI_INTERNALS__` present with an empty `list_datasets`, so `isDesktop` is true and the library is
empty):

* **No KMZ open.** The chip keeps its place but is disabled — 45 %, no shadow — and its tooltip says
  why ("Open a KMZ first: this lists the features in the file that is open.") instead of promising a
  table. The panel reads `Nothing open / no KMZ yet / Import one to begin` with `Open` jumping to
  Files, the collar says `Import a KMZ to begin` beside a disabled Export, and the line under the
  search stops promising the KMZ half: "No KMZ is open, so this looks in addresses only." Opening a
  file later cannot inherit a table nobody asked for — `exploreOpen` is reset when the selection goes.
* **Empty KMZ-files list.** `KMZ files / Nothing open yet. Use Import KMZ… at the top of this window to
  open the file you were sent.` sits above Saved areas and the settings disclosure, which is why the
  one import button stays in the header rather than being repeated in the empty pane.

**Verified** in the preview. At 1366 × 768: chip 120 × 39, pill 277 × 39, gap 8 px; the open chip
computes to paper plus an inset ink ring while `Satellite` keeps the ink fill; Enter opens and Escape
closes it with focus left on the chip; the explorer opens 370 px tall over the map. At 910 × 512: the
cluster is 405 px wide, 11 px clear of the explorer and above the two-line attribution. At 720 × 900:
32 px above the attribution. No horizontal overflow at any of the three sizes. The no-KMZ and
empty-list states above were read at 1366 × 768 and 910 × 512 from the stub, with no page errors.

`tsc --noEmit` clean, `npm run build` clean, `npm test` 88 passed.

**Not verified.** A real empty library in Windows/WebView2 — the stub is the browser's, not the
packaged window's. The disabled chip explains itself on hover; a reader who never hovers has the
greyed chip and the panel's own sentence, which is the intended fallback and not a tested one.

### 2026-11-28 (first run) — the empty window says what to do, in the order it happens

The app was usable only if you already knew its shape. With no KMZ open the panel opened on
`Nothing open / no KMZ yet / Import one to begin`, one outfit in a 10 px strip, a single `Open`
link two tabs from the work, and then the *entire* Radius panel: presets, slider, a number box,
`Trim features at the edge`. None of it could measure anything, and nothing on the screen said
which part to touch first. The one control that mattered was a ghost `Import KMZ…` in the header.

The readouts were written for the person who built the index, not the person cutting a lease:
`4 poly / 5 line / 1 pt`, `12.82 mi road`, `re-imported and matched`, `resources`, `A drawn area
must be convex`.

* **The empty panel is the first run.** With nothing open, the strip under the tabs becomes
  `No KMZ open yet` and four numbered steps — import, find the place, shape the area, export —
  over one filled `Import KMZ…` button. It disappears with the first import; the controls it
  described take its place, so it is an empty state rather than a manual.
* **One filled button per state.** The header's ghost import hides while nothing is open (the
  start panel carries the import); with a file open it returns for loading another. The filled
  button is always the next step: import when the window is empty, export when it is not.
* **No dead controls.** `Shape the area`, the trim option and the feature key are hidden until
  there is a KMZ, because a slider that cannot measure anything is not a preview. `Find a place`
  stays: an address still moves the map and still sets the centre.
* **The circle follows the file.** Opening a KMZ whose bounds do not contain the current centre
  moves the centre to the middle of that file (unless a saved session view outranks it). Before
  this, the first import of a file from anywhere but the previous spot showed its features and a
  circle measuring nothing, with a readout of `0 features` that looked like a failure.
* **Plain words in the readouts.** `467.62 ac of land · 12.82 mi of road · 4 areas / 5 lines /
  1 point`, `10 features · 3 linked files · checked by re-opening it`, `Anything crossing the edge
  is cut off at the line`, `A drawn outline must bulge outward all the way round`. The export
  toast says `Saved 10 features to …` instead of `Wrote … — validated`.
* **Where the file went.** The `Last export` section sits below the fold of a 768 px window, so a
  finished export scrolls it into view instead of relying on a toast that fades in nine seconds.
* The four-line Draw instruction is two short ones (`Click empty ground to add a corner — three
  corners close the outline. Shift+drag draws it freehand instead.`), and the Files tab's empty
  sentence now explains what the library is for rather than repeating the import instruction.

**Verified** in the preview from a stubbed desktop backend (empty `list_datasets`, null session):
at 1366 × 768 the start panel is 331 × 240 with the button full width at 299 × 39, four steps
each on one or two lines, and the panel does not scroll; at 960 × 640 (the app's minimum window)
all four steps and the button fit with `scrollHeight === clientHeight` (640). `Find a place`
follows, `Shape the area` and the key are absent, and the Files tab shows the reworded library
sentence. The demo state is unchanged apart from the new words in the figures line and the key:
`467.62 ac of land · 12.82 mi of road · 4 areas / 5 lines / 1 point`, `Features in the KMZ`.

`tsc --noEmit` clean, `npm run build` clean, `npm test` 88 passed.

**Not verified.** No Windows/WebView2 machine: the real empty library, the real import dialog and
the scroll-into-view after a real export are unexercised. The centre-on-open rule is exercised
only through the demo dataset, whose bounds already contain the default centre, so the branch
that moves the circle has not been seen run against a real file from elsewhere.

### 2026-11-28 (first run, continued) — the circle lands in the file, and four Save buttons become one

**The centre-on-open rule, exercised.** The rule from the entry above could not be seen working
against the demo, whose bounds already contain the default centre. A stubbed desktop backend was
given one dataset with west-Texas bounds (`[-102.6, 31.4, -101.8, 32.0]`, Permian pads), nothing
else in the library and no session. On load the map fitted those bounds, the centre moved from
`-1.5, 53.4` to `31.70000, -102.20000` — the middle of the file — and the one-mile circle was drawn
in the middle of the view over Odessa, above the `10 mi` scale bar rather than off the edge of it.
**Kept.** The rule only moves a centre that is outside the new file's bounds, so a centre the
person placed by hand inside the file survives a re-read of the library, and a restored session
view still wins outright.

**`Radius` said twice.** The shape switch offered `Radius | Draw area` — a size next to an action —
and the size control directly beneath it was also labelled `Radius`. The switch is now
`Circle | Draw area`, two shapes named alike, over a control that keeps its own name; the group
carries `aria-label="How to shape the area"`.

**Four Save buttons.** `Last export` ended in `Save CSV… / Save workbook… / Save PDF report… /
Save summary…` — five files in a row at the moment the person had just written the one they
wanted, four of them named after formats rather than after what they produce. They now sit behind
one line, `Save a table or report as well…`, in a 2 × 2 grid of `Spreadsheet (CSV)`,
`Excel workbook`, `PDF report`, `One-page summary`. The KMZ stays the export; these are copies of
it, and they arrive only when asked for.

**Verified** against the stub, at 1366 × 768: `Export KMZ…` wrote through a stubbed save dialog and
`export_area`, the panel scrolled itself 150 px so `Last export` sat fully in view (top 538, pane
152–742), the readout read `10 features · 3 linked files · checked by re-opening it`, the toast read
`Saved 10 features to …`, and the disclosure was closed on arrival with four buttons inside it,
opening to a 2 × 2 grid (166 × 39 each). The demo still reads `Circle | Draw area` and keeps its
figures. `tsc --noEmit` clean, `npm run build` clean, `npm test` 88 passed.

**Not verified.** The path in the stub was doubled-backslash test data, not what Rust returns. No
Windows: the native save dialog, the real export and the real scroll position are still unexercised
against a packaged build.

### 2026-11-28 (area option) — the checkbox says both answers before it is touched

`Trim features at the edge` was an unchecked box with no sentence under it: the explanation
(`Features crossing the edge are trimmed. A drawn area must be convex.`) appeared only once the box
was ticked, which is after the reader has already had to guess. Two words in it were also the
index's rather than the reader's — *trim*, *convex* — and *features* had already cost the legend a
rewrite.

* The box is now `Leave out what crosses the edge`, which says what ticking it does.
* One line sits under it in **both** states: `Unchecked, anything crossing the edge is kept whole,
  so the KMZ holds more than the area.` / `Checked, anything crossing the edge is cut off at the
  line.` Neither uses the word *trim*, *clip*, *convex* or *feature*.
* The draw-only caveat survives, rewritten in the same voice, still only where it can matter:
  `A drawn outline has to bulge outward all the way round.`

**Verified** in the preview at 1366 × 768 in all three states — unchecked, checked, and checked in
Draw mode (where the caveat appears) — read from the rendered panel, with the magenta tick matching
the radius slider's accent. The unchecked line wraps to two lines at the panel's 300 px; the section
grows by one line, which the 768 px window absorbs without a scrollbar in the demo. `tsc --noEmit`
clean, `npm run build` clean, `npm test` 88 passed.

**Not verified.** No Windows/WebView2 window; the wording was read in the preview only.

### 2026-11-28 (copy) — the last of the index's vocabulary, and two controls that explained themselves late

A sweep of everything the window still says to the person, after the empty state and the area
option. The rule applied is the one already in the last two entries: name the thing the way the
readout names it, and put the explanation where the choice is made rather than after it.

| Was | Now |
| --- | --- |
| Inspector heading `Feature` | `Selected` |
| `KML id` | `ID in the file` |
| `Original markup` | `The KML text for this place`, with `What Google Earth reads to draw it.` above the text |
| `Attributes` | `Details from the file` |
| Explorer sort `Document order` | `As in the file` |
| Explorer filter `Filter features` | `Filter by name` |
| `No feature matches these filters.` | `Nothing in this KMZ matches. Clear a filter or the search.` |
| `Geometry type` (select) | `Type` |
| Types `Polygon` / `LineString` / `Point` | `Area` / `Line` / `Point`, matching the collar's `4 areas / 5 lines / 1 point` |
| `Reading the index…` | `Reading the list…` |
| Files `Index 12 MB · stored originals 120 MB` | `Search data 12 MB · saved KMZ files 120 MB` |
| Dataset row `· 3 unsupported` | `· 3 not read` |
| `First-run check` / summary `…, first-run check` | `Health check` / `…, health check` |
| `WebView2, whether GeoPoint can write…` | `The built-in browser, whether GeoPoint can write…` |
| Messages hint `in case a toast faded` | `in case one disappeared` |
| `with its dataset and radius` | `with its file and size` |
| Demo note `a fictional dataset` | `a made-up file to try the panel on`; the demo file is now `Sample KMZ (fictional)` |
| `close the explorer` / `close the inspector` (aria) | `close the feature list` / `close the details` |

Two things were also fixed beyond the wording. The inspector's `Centre` printed longitude first
(`-1.52300, 53.41100`) while the panel's `Type the centre —` line and the latitude/longitude fields
print latitude first; the inspector now matches them, so one point is written one way in the window.
`Save area` was disabled with no reason on hover; it now carries one per missing precondition
(`Open a KMZ first.` / `Add at least three corners to the outline first.`), as ADR-035 requires of
disabled controls.

**Verified** in the preview at 1366 × 768: the demo opens as `Sample KMZ (fictional)`; the feature
list's Type filter reads `Point (11) / Area (6) / Line (5)`, the Type column reads `Point`, `Area`,
`Line`, and the sort picker ends with `As in the file`; the inspector opens on `Selected / Ashford
Bridge / Villages` with `Type Point` and `Centre 53.41100, -1.52300`, matching the panel's
`Type the centre — 53.40000, -1.50000`. `tsc --noEmit` clean, `npm run build` clean, `npm test` 88
passed.

**Not verified.** The KML-text disclosure and the `Details from the file` table do not appear in the
browser demo (its features carry no `raw_xml` or attributes), so those two strings were compiled but
not seen rendered. The storage line (`Search data … saved KMZ files …`) and the `not read` count
need a real library and an unreadable element, so they are also unrendered. No Windows/WebView2.

### 2026-11-28 (feature list) — one Type option per word, and a filter that covers it

The Type filter offered one option per geometry name in the file, labelled with the plain word
from the copy pass. A file holding both `Polygon` and `MultiPolygon` therefore offered two options
both reading `Area` — the same with `LineString` and `MultiLineString` — and neither could be told
from the other. The counts could not be added up either, so the two numbers were worse than one.

* `src/geometry.ts` now holds the one mapping: `plainType()` for the word, `typeKey()` for the
  value the filter sends (`area`, `line`, `point`, or a name the app has not met, spelled as the
  file spells it), `typeGroups()` for the options, and `matchesType()` as the mirror of the store's
  clause.
* The select is built from `typeGroups(facets.types)`, which groups by word and sums the counts:
  `Point (11) / Area (8) / Line (6)`. Order is count, then word, as before.
* The store's `WHERE` clause expands a word to every name it covers
  (`area` → `%Polygon%`, `line` → `%Line%` or `%Track%`, `point` → `%Point%`) and still matches an
  exact name for anything else. One bound value is referenced four times, so the parameter count is
  unchanged. The browser demo mirrors it through `matchesType()`.
* A Rust test (`a_kind_filter_covers_every_name_that_reads_as_that_word`) pins the clause to the
  fixture: `area` finds the polygon, `line` the line, `point` the four points, `Model` nothing, and
  an exact `Polygon` still works.

**Verified** in the preview against a stubbed library whose facets were
`Point 11 · Polygon 6 · MultiPolygon 2 · LineString 5 · MultiLineString 1`: the filter offered
`Point (11) / Area (8) / Line (6)` — three options, no duplicate word — and choosing `Area` sent
`geomType: "area"` and listed both the `Polygon` and `MultiPolygon` rows, each still reading `Area`
in the Type column. `tsc --noEmit` clean, `npm run build` clean, `npm test` 95 passed (4 files,
including the new `geometry.test.ts`, which also checks that each demo option's count equals the
number of rows it returns).

**Verified in CI as well.** This sandbox has no Rust toolchain, so the clause and its test could
not be compiled here. The push ran GitHub Actions (run 46173181656, commit `39c8c3f`): front-end
build, test and lint passed, `cargo test --workspace` passed with the new test, and the Windows
shell job passed. The SQL is therefore compiled and exercised, not only reasoned about.

### 2026-11-28 (index) — a multi-part feature is named by its parts

A placemark whose shapes sit inside one `<MultiGeometry>` was indexed as `MultiGeometry`.
That is the name of a container, not of anything on the ground: the Type filter offered it
as a fourth option beside `Area`, `Line` and `Point`, and choosing any of those three left the
feature out. A KMZ exported from Earth carries a split property boundary as one
`MultiGeometry` of polygons, so a whole crop of features could not be filtered for.

* `multi_geometry_name()` in `crates/geopoint-core/src/tree.rs` is the one rule, and both
  readers call it. A set of polygons is `MultiPolygon`, of lines `MultiLineString`, of points
  `MultiPoint` — each of which already reads as `Area`, `Line` or `Point` in the window and is
  already covered by the store's `%Polygon%` / `%Line%` / `%Point%` clauses.
* The node tree hands the parts it walks to `collect_parts()`. The streaming ingester records
  the geometry elements that are direct children of the container (`Capture::parts`, with
  `multi_depth`, so a `<LinearRing>` inside a `<Polygon>` is not counted as a part).
* A set that really mixes an area with a line has no single true word, so it keeps
  `MultiGeometry` and stays its own option; calling it `Area` would hide half of it.
* `tree_parity` now expects `MultiPolygon` / `MultiLineString` from the tree, and a new
  `a_multi_part_feature_is_found_by_what_it_holds` imports one placemark per kind plus a mixed
  one: `area`, `line` and `point` each find what they cover, only the mixed one answers to
  `MultiGeometry`, and the Type column's own names come back from the rows.
  `src/geometry.test.ts` pins that no word claims a mixed set.

**Verified locally, in full.** A Rust toolchain was installed into this sandbox for this change
(it was not there before), so the Rust was compiled rather than only reasoned about:
`cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` and
`cargo test --workspace` all pass, the new test included. On the front end `npx tsc --noEmit`,
`npm run build` and `npm test` pass (95 tests, 4 files).

**CI agreed.** The push ran Actions run 46178411801: formatting, the front-end build and tests,
clippy, `cargo test --workspace` and the Windows shell job all passed.

**Not verified.** No browser pass: the demo file has no multi-part feature, so the preview would
show the same three options as before, and the thing that had to be checked — the SQL that finds
these features — is what the new Rust test exercises. No Windows/WebView2. A library imported
before this change keeps `MultiGeometry` on those rows until the KMZ is imported again.
