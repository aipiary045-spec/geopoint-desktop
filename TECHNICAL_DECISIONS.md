# GeoPoint — Technical Decisions

ADR-style record. Each entry states context, the decision, the consequences (including what gets
worse), and the alternatives that were rejected and why. Status values: **Accepted**, **Proposed**,
**Deferred**, **Rejected**.

Date of record: 2026-11-24 (Phase 0).

---

## Summary table

| ID | Decision | Status |
|---|---|---|
| ADR-001 | Tauri 2 + Rust backend, React/TypeScript front end | Accepted |
| ADR-002 | GDAL is **not** in the v1 core; a purpose-built streaming KML parser is the authority | Accepted |
| ADR-003 | Original archives stored immutably, content-addressed by SHA-256 | Accepted |
| ADR-004 | Lossless element tree with raw XML slices + fidelity reporting | Accepted |
| ADR-005 | Plain SQLite (rusqlite, bundled) with R\*Tree; not GeoPackage, for the internal store | Accepted |
| ADR-006 | Two-stage spatial search: R\*Tree bbox prefilter → exact geodesic/planar refinement | Accepted |
| ADR-007 | No C PROJ in v1; pure-Rust geodesic math; proj4rs only if a CRS need appears | Accepted |
| ADR-008 | Return the entire original geometry by default; clipping is opt-in and separate | Accepted |
| ADR-009 | Local LAEA/AEQD projection for planar predicates and clipping | Accepted |
| ADR-010 | Ship no basemap imagery; switchable source registry + Rust tile proxy | Accepted |
| ADR-011 | Nominatim-compliant geocoding: single-shot, rate-limited, cached, no autocomplete | Accepted |
| ADR-012 | In-process worker threads for import/export, with a worker-process escape hatch | Accepted (revisit after Phase 2) |
| ADR-013 | Export writers: own CSV/KMZ, `rust_xlsxwriter`, `printpdf`; every export reports its limits | Proposed (KMZ writer in Phase 4B; tabular/PDF in Phase 6) |
| ADR-014 | Optional GDAL as a sidecar executable, not a linked library | Deferred |
| ADR-015 | No telemetry, no accounts, no cloud, no auto-update phone-home | Accepted |
| ADR-016 | NSIS `currentUser` installer, WebView2 bootstrapper, no VC++ redistributable requirement | Accepted |
| ADR-017 | MPL-licensed or GPL-licensed components excluded from the shipped binary | Accepted |
| ADR-018 | Subset KMZ export is a primary output, assembled from the node tree via a pruned projection | Accepted |
| ADR-019 | Path-preserving resource layout + namespace closure; splice bytes, never re-serialise | Accepted |
| ADR-020 | Standalone policy: drop `NetworkLink`, retain-and-flag external/`file://` references, report everything | Accepted |
| ADR-021 | Clipping is an opt-in export mode with its own precision and tagging rules; stored data never changes | Accepted |
| ADR-022 | Validate every export by re-importing it through the real pipeline and structurally diffing | Accepted |
| ADR-023 | Record sibling order and document-level elements as positions in the index, so export can restore them | Accepted |
| ADR-024 | Address lookup is a single-shot Nominatim-compatible client: ≥1 s spacing persisted across restarts, disk cache, ODbL attribution, configurable endpoint; no offline gazetteer in v1 | Accepted |
| ADR-025 | The draw tool shares the left drag with the map: drag pans, click adds a corner, Shift+drag traces; `boxZoom` off | Accepted |

---

## ADR-001 — Tauri 2 + Rust, React + TypeScript

**Context.** A Windows-only desktop GIS app with a rich map UI and heavy background file processing,
built by one developer, distributed as a free installer.

**Decision.** Tauri 2.12.x (verified current stable, 18 Nov 2026; MSRV 1.90) with Rust for all file,
database, geometry and export work, and a React 18 + TypeScript + Vite front end rendered in WebView2.
MapLibre GL JS for mapping.

**Why not Electron.** Electron ships a full Chromium (~120 MB+ per app) and pushes heavy data work
into Node, while our heavy work is file parsing and geometry — Rust's strength and the reason the
500 MB requirement is tractable at all in bounded memory. Tauri uses the WebView2 runtime already
present on every supported Windows version, giving a ~10 MB installer instead of ~150 MB.

**Why not a native C++/Qt or C#/WPF GIS app.** Both are legitimate, but the requirement list (MapLibre
vector map, fast iteration on a seven-screen UI) is a better fit for web UI, and Rust gives us
deterministic performance and memory safety for an untrusted-file parser — the highest-risk code in
the project.

**Consequences.**

* Installer is small; no bundled browser; no per-app Chromium patching burden.
* We inherit WebView2 behaviour, and its version varies by machine. The app must not depend on
  cutting-edge browser features; Phase 1 verifies against WebView2 stable on Win10 and Win11.
* Windows 7 support is irrelevant (Tauri dropped it in 2.12; we target Win10 1809+ and Win11).
* Rust build times and a Windows MSVC toolchain are a developer-environment requirement — see R4.

**Alternatives rejected.** Electron (size, data-heavy work in Node); Qt/C++ (slower UI iteration);
Avalonia/C# (weaker MapLibre integration, less compelling for the parser work); a local web app +
browser (no credible file system access, no installer story, no untrusted-file isolation).

---

## ADR-002 — GDAL is not in the v1 core; a purpose-built parser is the authority

**Context.** The brief proposes GDAL/OGR for KMZ/KML processing, and separately states the most
important requirement: *preserve all KMZ data, including folder nesting, ExtendedData/SchemaData,
styles, icons, images, timestamps, ids and other supported elements; do not assume one parser
preserves everything.*

**Evidence gathered in Phase 0.**

* GDAL's **KML driver documentation** states: "There are limitations, for example: the nested nature
  of folders in a source KML file is lost; folder `<description>` tags will not carry through to
  output." It also ends with: "Also note this driver is **not** KMZ-aware."
* GDAL's **libkml driver** does read `.kmz` (and directories), but: "nesting of feature sets more than
  one deep will be flattened to support ogr's internal format", and it maps KML into the Simple
  Features model, so "not all features of KML are able to be represented".
* Both drivers reduce the document to OGR layers and features. Anything outside that model —
  `<StyleMap>` specifics, `gx:Track`, `<Region>`, overlays, `<Model>`, unknown vendor elements — is at
  best partially mapped, at worst dropped.

**Decision.** GDAL is **not** a dependency of the v1 application. The authority for KML/KMZ is a
streaming parser we own: `zip` for the archive, `quick-xml` for the document, a lossless element tree,
and explicit models for the elements we index. GDAL remains the obvious choice for *other* formats
later, and is designed in as an optional sidecar (ADR-014).

**Consequences — what we gain.**

* Preservation becomes a property we can test: a fixture with 12-level folder nesting, `gx:Track`,
  `SchemaData`, inline `StyleMap` and unknown namespaced elements must round-trip byte-comparably.
  No third-party driver behaviour can regress that.
* No GDAL DLLs, `GDAL_DATA`, `proj.db`, plugin path or PATH edits in the installer. This removes the
  single largest packaging risk on Windows.
* Installer stays ~10 MB instead of 150–300 MB.
* We control cancellation, progress, memory ceilings and error isolation per element — essential for
  untrusted 500 MB input. A C library gives us a call and a hope.

**Consequences — what we lose, and how we pay for it.**

* We must implement KML parsing ourselves, including its quirks: CDATA descriptions, entity escaping,
  `lon,lat,alt` ordering, `gx:` extensions, multiple `.kml` entries in one archive, encoding variants.
  Cost: real, bounded, and testable — Phase 2.
* We get no free support for Shapefile/GeoJSON/GPKG/DXF. **v1 imports KMZ and KML only**, and the UI
  says so. ADR-014 records how to add more without repeating this analysis.
* No free CRS machinery — irrelevant for KML (EPSG:4326 only), see ADR-007.

**Alternatives rejected.**

* *GDAL KML driver as the primary path.* Directly contradicts the primary requirement (loses nesting,
  not KMZ-aware). Only viable as a fallback, which adds a failure mode without adding value.
* *libkml via GDAL.* Reads KMZ but flattens deep nesting and requires a C++ libkml build on Windows —
  all the packaging pain, minus the fidelity.
* *`georust/kml` crate.* Convenient for small files, but it materialises the whole document into
  owned Rust structures: no lossless unknown-element retention, no raw slices, no streaming for large
  input. Useful as a test oracle for our parser, not as its replacement.
* *`geopackage`/`shapefile` crates for output.* Fine later; not a KML reader.

---

## ADR-003 — Immutable, content-addressed original archives

**Context.** The original KMZ is the source of truth and must remain unchanged and permanently
available.

**Decision.** Copy each import into `originals/<sha256>.kmz`, verify the hash, set read-only, and
never write to it again. Record source path, size, mtime and hash. Re-verify on demand from Settings.

**Consequences.** Deduplication for free; re-indexing after parser improvements without re-import;
guaranteed recovery from any parser bug; a clear answer to "where is my original file?". Costs disk
space equal to the inputs (a 500 MB import keeps 500 MB forever) and requires the store to be on a
volume with room; the UI reports per-dataset footprint and total. Backups default to referencing
archives rather than copying them, with the choice stated in the UI.

**Alternatives rejected.** Referencing the user's file in place (they may move, edit or delete it; a
sync client may mutate it under us). Storing only the parsed result (unrecoverable if parsing is
wrong). Storing the archive inside SQLite (bloats the DB, slows backups, gains nothing over a file
with a hash for a name).

---

## ADR-004 — Lossless element tree with raw XML slices and fidelity reporting

**Context.** "Do not assume one parser preserves everything… Never silently discard geographic
information." A normalised feature table cannot represent unknown elements.

**Decision.** Every element becomes a `node` row (qualified name, namespace, attributes, text, depth,
ordinal, parent, byte offset/length in the decoded document). Elements we do not model are stored with
`decoded = 0` and surfaced in an "Unindexed content" report. `<coordinates>` text is stored as a single
payload BLOB, not per-point rows. Exports reproduce original markup from the offsets rather than
re-serialising from our model.

**Consequences.** This is the mechanism that makes the headline promise true: anything we cannot
understand is still retained and re-exportable. Costs: a larger database (mitigated by blob payloads
and optional compression), a more careful parser, and the discipline that new features must degrade to
"unmodelled but retained" rather than "ignored". Tests enforce that an unknown element never
disappears between import and export.

**Alternatives rejected.** Normalised-only storage (loses unknown elements, cannot round-trip).
Storing the decompressed KML as one blob and re-parsing on demand (no index, no query, repeated cost).
"Best effort" mapping with a warning (that is precisely the silent-loss behaviour the brief forbids).

---

## ADR-005 — Plain SQLite with R\*Tree for the internal store; not GeoPackage

**Context.** The brief proposes "SQLite/GeoPackage". A local database is needed for features,
attributes, geometry, spatial search, saved selections and job state.

**Decision.** One `library.db` SQLite file, `rusqlite` with the `bundled` feature (compiles the SQLite
amalgamation, so no external DLL), WAL mode, an `rtree` virtual table for feature bounding boxes, and
geometry stored as WKB. GeoPackage is reconsidered only as an *export* format.

**Verified fact.** `libsqlite3-sys`'s build script defines `-DSQLITE_ENABLE_RTREE` (line 180 of
`build.rs`, alongside FTS5, JSON1, STAT4) for the bundled build, so the spatial index is available in
our build without shipping an extension.

**Consequences.** Full freedom in the schema (the node tree and raw slices have no OGC representation),
one file to back up, no C extension to load — `mod_spatialite` and its GEOS/PROJ DLL chain are exactly
the Windows packaging problem we are avoiding. Costs: we implement spatial predicates ourselves on top
of `geo` (ADR-006/009) instead of using Spatial SQL; there is no `.gpkg` file to hand to another GIS
tool until we add an exporter. Bundled SQLite needs a C compiler at build time — already required by
Tauri on Windows.

**Alternatives rejected.** GeoPackage as the internal store (rigid feature-table model; the pure-Rust
`geopackage` crate is self-described as a research preview not for critical data; and `gpkg_rtree_index`
triggers need `ST_*` functions we would have to supply anyway). DuckDB (no R\*Tree, heavier
dependency). LMDB/sled (no SQL, no spatial index, more code). PostGIS/anything server-based (violates
local-only, no-services).

---

## ADR-006 — Two-stage spatial search

**Context.** Radius and polygon searches must be accurate *and* fast over hundreds of thousands of
features.

**Decision.** Stage 1: R\*Tree range query on feature bounding boxes, with a radius-derived bbox that
includes a safety margin and antimeridian handling. Stage 2: exact refinement — geodesic point-to-
segment distance for radius searches, planar segment-intersection with a scale margin for polygon
searches, plus centre-in-polygon containment.

**Consequences.** Correctness is decoupled from the index: the R\*Tree only ever produces candidates,
so a false positive costs time and never changes the answer. p95 latency target ≤150 ms on a prepared
index. Requires storing reliable bboxes at import (computed from WKB, never trusted from the file) and
a linear scan fallback for degenerate cases (all-point features with null bboxes).

**Alternatives rejected.** Bbox-only matching (wrong at every boundary). Pure linear scan (fails the
500 MB requirement). A server-side spatial database (out of scope).

---

## ADR-007 — No C PROJ in v1; pure-Rust geodesic math

**Context.** The brief proposes PROJ for geographic calculations, and Phase 0 must assess Windows
packaging. PROJ on Windows means either linking libproj (vcpkg source build of GDAL+PROJ, long builds,
large redistributables) or the `proj` crate's `bundled_proj` (compiles libproj from source at build
time) — plus `proj.db` and grid files at runtime.

**Decision.** v1 uses no C PROJ. KML is EPSG:4326 by specification, so no reprojection is needed for
import, mapping, search or export. Geodesic distance, length and area use the `geo` crate's Karney
implementations (`Geodesic`, `GeodesicArea`, `GeodesicLength`) on WGS84. Planar work happens in a
locally defined equal-area/equidistant projection that we compute ourselves (ADR-009). If a real CRS
need appears (importing projected data, EPSG-code transforms), the first answer is `proj4rs`
(pure Rust, MIT/Apache-2.0, 2D, verified accuracy target ~1e-6 m against PROJ 9.x), and only then the
`proj` crate with `bundled_proj` as a last resort.

**Consequences.** No PROJ DLLs, no `proj.db`, no datum grids in the installer — a large risk class
removed. Distances and areas are ellipsoidal and defensible. Costs: no support for arbitrary EPSG
identifiers or 3D datum shifts in v1 (not needed for KML); if we later import `gx:Track` with
orthometric heights requiring geoid models, that becomes a new decision with new dependencies.

**Alternatives rejected.** `proj`/`proj-sys` linked in v1 (packaging weight, no requirement).
`bundled_proj` (build-time source compile of a C library on MSVC; slow, fragile, unnecessary).
`proj4rs` immediately (good crate, but we do not yet have a CRS requirement to justify it).

---

## ADR-008 — Entire original geometry by default; clipping opt-in

**Context.** Explicit requirement: "If a polygon partially intersects the selected radius, return its
entire original geometry by default, not just the clipped portion. Also calculate the portion of a
feature that lies inside the selected boundary when requested."

**Decision.** The search result is always the original feature with its full geometry, plus a
classification (`inside` / `crosses` / `touches`) and its distance. A separate, explicit toggle
computes `portion_inside` geometry, area and length, written to a transient result set and labelled as
clipped in the UI, the data grid and the export report.

**Consequences.** Matches the stated requirement and the practical need (you usually want the whole
parcel, not a sliver). Means two geometry representations can coexist in an export; every artifact
states which one it contains, and clipped exports are never the default. Costs: clipping work is done
only on demand, so the UI must make the toggle discoverable rather than implicit.

**Alternatives rejected.** Clipping by default (destroys context, contradicts the brief). No clipping
at all (the brief asks for the measurement).

---

## ADR-009 — Local projection for planar predicates and clipping

**Context.** `geo`'s boolean operations and most predicates are planar; lon/lat degrees are not a
metric space, and naive degree-based area is wrong everywhere except the equator.

**Decision.** For each selection, define a local projection centred on the selection centroid —
**Lambert Azimuthal Equal-Area** for area/clipping, **Azimuthal Equidistant** for distance-sensitive
predicates — transform boundary and candidates, do the planar work, inverse-transform, then compute
final area/length with the geodesic algorithms. Report an explicit accuracy caveat beyond ~500 km of
extent. Handle the antimeridian by shifting longitudes into a continuous frame before projecting.

**Consequences.** Area numbers are ellipsoidal and stable; clipping is topologically sound. Approach
is transparent and testable against known shapes (a 1°×1° square at 45° latitude has a known geodesic
area). Costs: a transform layer to implement and test, and a documented accuracy boundary rather than
a claim of global exactness.

**Alternatives rejected.** Planar degrees (silently wrong). Web Mercator (catastrophically wrong for
area away from the equator; the classic "Greenland is not Africa" error). Full PROJ pipelines (ADR-007).

---

## ADR-010 — No shipped basemap imagery; switchable source registry + Rust tile proxy

**Context.** The brief asks for street and "optional satellite" views, with no paid services.

**Verified facts.** Esri World Imagery requires an ArcGIS licence, is not for commercial use and is not
intended for offline export (Esri documentation and staff answers). OSM's Tile Usage Policy prohibits
bulk/offline pre-fetching, requires a unique identifying User-Agent, and offers no SLA. EOxCloudless
Sentinel-2 mosaics are CC-BY-NC-SA for recent years. Sentinel-2 itself is open under Copernicus terms.

**Decision.** GeoPoint ships **no** tile archive and **no** third-party imagery keys. The default street
basemap is OSM raster tiles fetched through a Rust protocol handler (`geopoint://tile`) that sets the
required User-Agent, caches to disk under the app data directory, and never pre-fetches. Satellite is a
user-configured tile URL (their own provider) or a local MBTiles/PMTiles file. Attribution is rendered
in the map corner and cannot be hidden.

**Consequences.** GeoPoint stays free and legally clean; offline use is fully supported through local
tiles rather than by abusing a donated service. Costs: "satellite view" is not point-and-click out of
the box — the user supplies a source, and Settings explains how with a clear notice about each
provider's terms. Routing tiles through Rust is slightly more code than a bare XYZ URL, but it is the
only way to satisfy the User-Agent requirement from a WebView, and it keeps tokens out of the front end.

**Alternatives rejected.** Hard-coding Esri World Imagery (unlicensed). Hard-coding Google tiles
(explicitly not permitted). Bundling OSM tiles for offline use (prohibited by the tile policy).
Shipping EOxCloudless as the default (non-commercial licence would not travel with the app).

---

## ADR-011 — Nominatim-compliant geocoding

**Context.** "Search an address using a free geocoding option", with no paid services.

**Verified facts.** Nominatim's policy: absolute maximum 1 request/s, identifying User-Agent or
Referer, results must be cached, autocomplete is strictly forbidden, bulk/systematic queries forbidden,
data is ODbL (attribution + share-alike for derived databases).

**Decision.** One Nominatim request per explicit user action ("Search address" button / Enter), never
on keystroke; a client-side rate limiter enforcing ≥1 s spacing plus a persistent request log; results
cached in SQLite keyed by normalised query; OSM/ODbL attribution displayed with the results; provider
URL configurable (self-hosted or Photon) and failing gracefully to "enter coordinates manually".

**Consequences.** Compliant by construction, and it degrades to coordinate entry rather than breaking
area selection. Costs: no search-as-you-type (which the app must therefore not advertise), and results
are best-effort. Bulk address geocoding of an imported file is explicitly out of scope for the same
policy reason.

**Alternatives rejected.** Autocomplete against Nominatim (forbidden; would get the app blocked).
Shipping an offline geocoder (world dataset is tens of GB; Photon needs ~95 GB for a planet dump, and
Java). Paid geocoders (out of scope).

---

## ADR-012 — In-process worker threads, with a worker-process escape hatch

**Context.** Imports must not block the UI, must report progress and must be cancellable; a crash in
the parser must not destroy the session.

**Decision.** Jobs run on dedicated OS threads inside the app process, coordinated by a job registry
with cancellation tokens and throttled progress events. Exactly one SQLite writer thread. Module
boundaries (`ingest`, `export`) are kept free of Tauri types so they can move into a separate
`geopoint-worker.exe` later without a rewrite. This is revisited after Phase 2 stress tests.

**Consequences.** Simplest thing that meets the requirement today: one process, one log, trivial IPC,
no extra binary to sign or ship. A panic in a worker is caught and surfaced as a failed job. Costs: a
hard OOM or abort in native code would take the UI with it; if stress tests show that, the escape hatch
is a packaging change.

**Alternatives rejected.** Moving everything to a sidecar process now (adds IPC design, packaging and
lifecycle work before there is evidence it is needed). Running imports in the async runtime (long
CPU-bound work must not occupy async workers; blocking pool would still share the process).

---

## ADR-013 — Export writers

**Context.** XLSX, CSV, KMZ, PDF, preserving attributes, geometry and organisational information.

**Decision (proposed; confirmed at Phase 6).** Own streamed CSV writer; own KMZ writer that rebuilds
`doc.kml` from raw slices and copies original resources; `rust_xlsxwriter` (verified MIT/Apache-2.0)
for XLSX with typed cells, frozen headers and autofilter; `printpdf` (verified MIT) for the PDF report.
Every export writes a sidecar fidelity report listing what the format could not represent.

**Consequences.** All four formats are pure Rust, cross-platform, permissively licensed, and no
external process (no LibreOffice, no headless Chromium, no wkhtmltopdf) is required — which also keeps
the installer small and the builds reproducible. Costs: PDF layout is code, not HTML, so report design
is more manual; `printpdf`'s table/page-break support must be validated early in Phase 6 with a
throwaway spike before committing. If the spike fails, the fallback is rendering report HTML in the
WebView and printing to PDF from WebView2, keeping the dependency count unchanged.

**Alternatives rejected.** `calamine` (that is a *reader*). Excel via COM automation (requires Excel
installed). PDF via headless Chromium (150 MB+ dependency). A GeoPackage/SHP exporter in v1 (out of
scope; see ADR-014 for the format story).

---

## ADR-014 — Optional GDAL as a sidecar executable (deferred)

**Context.** ADR-002 removes GDAL from the core, which also removes free support for Shapefile,
GeoJSON, GPKG, DXF and raster formats.

**Decision.** If broader format support becomes necessary, add **`ogr2ogr.exe` as a Tauri sidecar**:
an optional, explicitly downloaded component that converts a foreign format to KML/GeoJSON in the app
data directory, after which the normal import pipeline takes over. Never link GDAL into the main
binary.

**Consequences.** The core app keeps its zero-native-dependency property, its small installer and its
preservation guarantees; users who need Shapefile import opt into a component whose ~200 MB, PROJ data
and DLL set are contained and versioned as a unit. Costs: an optional download (or bundled variant),
a process boundary to supervise, and a conversion step that is lossy in ways we must report — exactly
the kind of thing to do after v1 is trusted, not before.

**Why phase 0 rejects the linked-library plan (`gdal` crate + vcpkg/`GDAL_HOME`).** Verified
requirements: the `gdal` crate links a compatible libgdal with headers and shared libraries; on Windows
that means vcpkg (`x64-windows-static-md`, a long source build of GDAL plus PROJ and their
dependencies) or hand-built GISInternals/OSGeo4W binaries with `GDAL_HOME`, `GDAL_DATA`,
`GDAL_DRIVER_PATH` and PATH implications. Every one of those becomes a support surface in an installer
whose primary requirement is data integrity, while the specific KML reading it would provide is
documented as lossy. Paying that cost to get *worse* KML fidelity is not defensible.

---

## ADR-015 — No telemetry, no accounts, no cloud

**Context.** Personal tool, local data, no paid services.

**Decision.** No analytics, no crash reporting upload, no update check that transmits library contents,
no accounts, no sync. Network is used only for (a) user-initiated basemap tiles after consent and
(b) user-initiated geocoding. Both are allow-listed in Rust; the WebView cannot reach the internet.

**Consequences.** Privacy is structural rather than a policy statement, and the app works fully
offline with local tiles. Costs: no remote diagnostics, so logging and the integrity/import reports
must be good enough for the user to self-diagnose — which they need to be anyway.

---

## ADR-016 — Installer and runtime packaging

**Context.** Deliver a Windows EXE installer for Win10/Win11, free to build.

**Verified facts.** Tauri produces MSI (WiX, Windows-only build) or NSIS `-setup.exe` (cross-buildable);
WebView2 install modes range from `downloadBootstrapper` (0 MB, needs internet) through
`embedBootstrapper` (~1.8 MB, needs internet only if the runtime is missing) and `offlineInstaller`
(~127 MB) to `fixedVersion` (~180 MB); WebView2 ships with Win10 1803+ and Win11; `bundleVCRuntime`
copies the VC++ runtime DLLs if needed.

**Decision.** NSIS `-setup.exe`, `installMode: currentUser` (installs under `%LOCALAPPDATA%`, no admin
prompt), `webviewInstallMode: embedBootstrapper`, `bundleVCRuntime: true` as a safety net, data outside
the install directory, unsigned for personal use.

**Consequences.** Small downloadable installer, no admin rights, no runtime prerequisites in practice,
and user data survives upgrades. Costs: an unsigned app triggers SmartScreen on first run, and Windows
11 Smart App Control can block it outright; signing would require a paid OV certificate, so this is
documented rather than solved. A fully offline installer is available as an option but not the default,
because of its size.

**Alternatives rejected.** MSI as the primary artefact (Windows-only build, VBSCRIPT optional-feature
requirement; kept as a secondary CI artefact). `perMachine` install (needs admin for no benefit on a
personal machine). `skip` for WebView2 (fails on machines lacking the runtime). Bundling a fixed
WebView2 version (~180 MB, adds a patching obligation we would then own).

---

## ADR-017 — Licence posture

**Context.** "Use free, actively maintained libraries and verify their licenses."

**Verified in Phase 0.** GDAL: MIT (project docs) — relevant only to the deferred sidecar.
`rust_xlsxwriter`: Apache-2.0/MIT. `printpdf`: MIT. `proj4rs`: MIT/Apache-2.0. SQLite: public domain.
Tauri: MIT/Apache-2.0 (project metadata). Everything else in the stack (React, MapLibre GL JS,
`quick-xml`, `zip`, `geo`, `rusqlite`) must be confirmed mechanically rather than from memory.

**Decision.** Only MIT/Apache-2.0/BSD/public-domain components ship in the binary. `cargo-deny`
(`licenses` + `bans` + `advisories`) and a front-end licence scan run in CI from Phase 1, and a
generated `THIRD_PARTY_NOTICES.md` is produced as a build artefact. No Copyleft (GPL/AGPL) and no
MPL-2.0 code linked into the shipped executable; MPL components would need a source-availability plan
and are simply avoided.

**Consequences.** Redistribution stays unencumbered. Costs: occasional crate substitution, and CI
work in Phase 1 to make the check real instead of a document claim. This ADR is the honest answer to
"verify the licences": the verification is automated, and its first run is a Phase 1 deliverable.

---

## ADR-018 — Subset KMZ export is a primary output, built from the node tree

**Context.** The brief now states that creating a new KMZ from a geographic search is one of the
application's primary purposes, and that the result must preserve complete original geometry, names,
descriptions, `ExtendedData`, styles, folders, nested folders and resources, and open correctly in
Google Earth. The first draft of the plan treated KMZ export as one format among four in Phase 6.

**Decision.** The KMZ writer is a first-class component, scheduled in **Phase 4B** (immediately after
search produces a result set) rather than Phase 6, and it is built from the lossless node tree and raw
slices (ADR-004), never from the normalised `feature`/`geometry` tables. Assembly is a **pruned
projection**: ancestors of selected features are retained, non-container children of retained folders
are kept, sibling order is preserved, and each element is emitted from its original byte slice.

**Consequences.** The output is recognisably the same document the user imported, so it satisfies the
preservation requirement that the whole project is built around. Costs: the writer needs the node
tree's byte offsets to be exact (a Phase 2 invariant), it is more complex than serialising a feature
table, and it moves real work earlier in the schedule. That is the correct trade — the feature the
user cares most about should not be the last thing built.

**Alternatives rejected.** Serialise from normalised tables (loses unknown elements, attribute order,
CDATA, precision — reintroduces the exact loss the app exists to prevent). Use GDAL/OGR to write KML
(ADR-002: documented lossy flattening, plus all the packaging cost). Shell out to an external tool
(non-deterministic output, extra dependency, no control over fidelity reporting).

---

## ADR-019 — Path-preserving resources and namespace closure

**Context.** Verified from Google's KMZ documentation: relative references inside a KMZ resolve
**against `doc.kml`**, Google Earth 6.0+ enforces this strictly, and the rule also applies to links
inside `<description>` balloon HTML. Raw slices may reference namespace prefixes declared on ancestors
that a pruned export does not retain.

**Decision.** Two rules. (1) **Preserve each resource's original archive-relative path** (`files/x.png`
stays `files/x.png`) so no href rewriting is needed in the common case — including relative links
buried in description CDATA that cannot be safely re-serialised. Only unsafe paths (absolute, `..`,
Windows-illegal, case-colliding) are relocated, with the href rewritten and the change reported. (2)
Before writing, compute the in-scope namespace bindings of every retained slice and emit the missing
declarations on the output root.

**Consequences.** Exports keep working when moved to another machine, balloons keep their images, and
the writer avoids the two classic failure modes of naive subsetting (broken relative paths, unbound
prefixes). Costs: resource paths are sometimes uglier than a flat `files/` scheme, relocation needs
careful reporting when it happens, and the namespace pass is real code that needs its own fixtures.

**Alternatives rejected.** Flatten all resources to `files/<hash>_<name>` and rewrite every href
(breaks description-embedded links, which we would then have to regex-edit). Copy the whole archive's
resources unconditionally (violates "only the selected features", and can carry hundreds of MB of
irrelevant data).

---

## ADR-020 — Standalone policy for non-portable constructs

**Context.** "The export must be a standalone KMZ, not a reference to the original dataset or its
location." Some KML constructs are pointers by nature.

**Decision.** A `NetworkLink` is omitted by default and reported (inlined instead when its target is
inside the same KMZ and already part of the selection). `file:///` references are retained as text
because deleting them would destroy information, but are classified as non-portable. `http(s)` and
`data:` references are retained and classified as external dependencies. Overlays and `Model` files
with local resources are copied. Every classification appears in the export report and is surfaced in
the UI count ("12 items could not be made standalone").

**Consequences.** The file is genuinely self-contained for everything that can be, and its
shortcomings are stated rather than hidden. Costs: an export can be slightly less complete than the
source in a way the user must acknowledge; retaining `file:///` text means a reader will still see a
broken link (which is the honest representation of an unresolvable dependency).

**Alternatives rejected.** Silently stripping non-portable elements (violates never-silently-discard).
Failing the export when any non-portable element exists (too brittle for real-world files). Inlining
remote content by downloading it during export (contradicts no-automatic-network-access; also licence
and reproducibility problems).

---

## ADR-021 — Clipping semantics

**Context.** Clipping is requested as an *optional setting*, with whole geometry as the default.

**Decision.** Clipping is an export mode, never a mutation. It clips in a local LAEA projection
(ADR-009), inverse-projects, writes 7-decimal coordinates (≈1.1 cm), drops degenerate parts with a
count, interpolates altitude linearly along clipped edges, preserves all feature metadata, and (by
default) tags output with `<Data name="GeoPoint:Clipped">` so a Google Earth reader can tell the
geometry is not the source geometry. Original vs clipped area/length are both reported.

**Implementation status (2026-11-24).** The first implementation ships the cut itself, not every
promise above:

* Clipping runs in lon/lat degrees against a convex region (a circle is polygonised to a 96-gon),
  not in LAEA. At city and regional scales the difference is below the precision of the source
  data; a projected implementation is still wanted for continental or polar regions.
* Coordinates are written with 9 decimals, not 7.
* Altitude is **not** interpolated: regenerated geometry carries lon/lat only, so a clipped 3D
  feature loses its heights. This is a known data loss and is documented in the export notes.
* Output is **not** tagged `GeoPoint:Clipped` yet. Nothing in the file marks it as clipped; the
  application reports `clipped_away` and warnings in the export summary instead.
* Area/length reporting is not implemented.

Concave regions are refused with an error rather than clipped incorrectly, because
Sutherland–Hodgman is only valid for convex clip regions. `Model` and `gx:Track` are kept whole and
counted in a warning.

**Consequences.** Users get the analytic result without losing the option of the complete parcel
later; two exports of the same selection can differ, and the report says which mode produced each.
Costs: clipped vertices have no original precision to preserve (so "byte-identical" guarantees apply
only to whole mode), and altitude after clipping is an approximation that must be stated.

**Alternatives rejected.** Clipping by default (contradicts the explicit requirement, destroys
context). Clipping stored data in place (irreversible; violates the archive-as-truth model).
Silently omitting the tag (a reader could easily mistake a sliver for the whole feature).

---

## ADR-022 — Validate every export by re-importing it

**Context.** The requirement is to validate the new KMZ by reopening it through GeoPoint's
import/validation process and report anything that could not be preserved.

**Decision.** Every export job automatically (a) checks the container against the KMZ rules of ADR-019,
(b) parses `doc.kml` with the real parser, (c) imports it into a throwaway dataset through the real
import pipeline into a scratch store, (d) structurally diffs every retained feature against the
source (identity, folder path, vertex arrays, attributes, style resolution, times, resource hashes),
and (e) classifies each item as preserved / intentionally changed / dropped / degraded / unverified,
then deletes the temporary dataset. The report is shown and can be saved beside the KMZ.

**Consequences.** The check is end-to-end and uses the same code path a user's later import would, so
it catches real regressions (truncated writes, unbound prefixes, lost styles, resource mismatches)
rather than only format sniffing. Costs: export takes longer (roughly one extra parse and insert pass,
budgeted in the phase targets), needs scratch disk, and still cannot prove Google Earth rendering —
that stays a separate manual checklist, and the report says so rather than implying more.

**Alternatives rejected.** Zip/XML well-formedness only (misses semantic loss, which is the whole
point). XSD validation only (proves syntax, not that features survived, and rejects legal KML variants
that Google Earth accepts). Trusting the writer because its unit tests pass (an unfalsifiable claim at
the exact boundary where the product's promise lives).

---

## Evaluation of the proposed stack, item by item

| Proposed | Verdict | Reason |
|---|---|---|
| Tauri 2 + Rust | **Keep** | Small installer, native-speed file work, Win10/11 support verified |
| React + TypeScript | **Keep** | Appropriate for the seven-screen UI and MapLibre |
| MapLibre GL JS | **Keep, with constraints** | Excellent renderer; must be fed viewport queries, never whole datasets; basemap licensing handled in ADR-010 |
| GDAL/OGR | **Replace for KML** | Documented lossy/not-KMZ-aware; deferred as an optional sidecar for *other* formats (ADR-002, ADR-014) |
| PROJ | **Defer** | KML is EPSG:4326; geodesic math is pure Rust; avoids a C dependency entirely (ADR-007) |
| SQLite | **Keep** | Bundled, R\*Tree confirmed, WAL, one file to back up |
| GeoPackage | **Not for internal storage** | Rigid feature model conflicts with lossless preservation; a viable future export (ADR-005) |

---

## Open questions to resolve during implementation

1. **Import throughput reality check (Phase 2).** What is the actual ratio of compressed KMZ to decoded
   XML for representative files, and therefore the real disk/time cost of a 500 MB import? If node-tree
   size is unacceptable, the fallback is "preservation-first": keep archive + raw KML, index features
   lazily by viewport. This is a measurement, not a preference.
2. **`printpdf` report layout (Phase 6 spike).** Tables, page breaks and a map raster must be proven on a
   200-row report before the PDF design is fixed.
3. **WebView2 variability (Phase 1).** Verify MapLibre GL JS on the WebView2 versions actually present on
   Win10 21H2/22H2 and Win11, including GPU-disabled fallback.
4. **Cross-dataset search UI (Phase 5).** Same-name features across datasets need stable identity in
   results; decide whether "dataset" is a column or a grouping.
5. **Fixture corpus (Phase 2).** We need legal, representative KMZ samples — including a genuinely large
   one — supplied by the user, plus synthetic generators for the 100/250/500 MB targets.

## ADR-023 — Preserve sibling order and document-level elements in the index

**Context.** The first database-backed writer rebuilt a document from tables that recorded
containment but not order: folders came out sorted by id, placemarks followed every subfolder, and
folder metadata was concatenated at the top of its folder. Document-level elements GeoPoint does not
model (`GroundOverlay`, `ScreenOverlay`, `NetworkLink`, `LookAt`, vendor elements) were not stored
at all, so exporting from the index silently dropped them. Both break the rule that geographic
information is never silently discarded.

**Decision.** The index records structure as positions, not just containment. Every direct child of
a container takes the next value from that container's counter: folders and features store it in a
`position` column, folder metadata elements become rows in `folder_item(folder_id, position, xml)`,
and document-level elements become rows in `document_item(dataset_id, position, xml)`. Export merges
the three streams per container and sorts by `(position, kind)`, so folders, placemarks and metadata
interleave exactly as they did in the source. Styles, `name` and `description` stay writer-owned,
because the writer rewrites them for the exported document.

**Consequences.** Document order survives a full round trip, and elements the application does not
understand survive too, stored and re-emitted as opaque markup — the same principle already applied
to features. The cost is two tables and one integer column; ingest increments a counter per direct
child, which is invisible against parse time. `validate_dataset_export` now also compares the
document-level element sequence and each folder's metadata sequence, so a regression fails a test
rather than surfacing in Google Earth.

**Self-closing elements.** An element written in empty form (`<Style id="x"/>`, `<Placemark/>`)
produces no `Start`/`End` pair. The ingester handles `Empty` events explicitly, so these are stored
and re-emitted like any other element; tests cover an empty style and an empty placemark.

---

## ADR-024 — Address lookup is a rate-limited Nominatim client, not an offline gazetteer

**Status.** Accepted (2026-11-26). Refines ADR-011, which chose Nominatim and left the mechanics —
where the cache lives, how the rate limit survives a restart, what is not stored — open.

**Context.** Phase 4's fourth selection gesture is "find an address". The plan's journey needs a
point the user can name rather than click, and the app is offline-first: the offline grid is the
default basemap, no launch needs the network, and ADR-015 rules out accounts and telemetry. A
geocoder is the one selection feature that cannot be answered from the imported data.

**Options, with the numbers that decided it.**

| Option | What it gives | Why it was not chosen for v1 |
|---|---|---|
| Self-hosted Nominatim | Street addresses worldwide, offline once imported | A planet import is 100+ GB in PostgreSQL/PostGIS and needs a running service, regular re-imports (OSM changes daily) and an operator. It cannot ship inside a Tauri installer. |
| Self-hosted Photon | Search-as-you-type with typo tolerance | Its planet dump is ~90–100 GB plus Java and OpenSearch/PostgreSQL, for the same reasons. Photon's public instance is fair-use only and offers no availability guarantee. |
| Bundled place-name gazetteer (GeoNames `cities500`, ~5–12 MB zipped, ~200k places, CC-BY 4.0) | Offline lookup of towns, cities and some features | It answers "Springfield", not "1600 Pennsylvania Ave". Street addresses — the input the export journey actually starts from — are the part it cannot do, while still adding a data file, its attribution and a refresh process to every install. Typed coordinates already cover the offline case. |
| **Nominatim client (chosen)** | Real street addresses, no key, no account | Needs a network; sends the query to a third party, but only when the user asks. Its policy constraints are all implementable in the client. |

The Nominatim policy is the design brief: an absolute maximum of **one request per second for the
whole application** (not per user), an identifying `User-Agent` or `Referer` ("stock User-Agents as
set by http libraries will not do"), results **must be cached**, ODbL attribution must be shown, and
client-side autocomplete and bulk/systematic geocoding are forbidden.

**Decision.** `crates/geopoint-app/src/geocode.rs` is a Nominatim-compatible client with these rules:

* **One search per explicit action.** The window calls it from a button or Enter; nothing in the
  client or the UI fires on keystroke, and there is no timer or suggestion loop.
* **Spacing is enforced in the client, from a persisted timestamp.** `spacing_wait(last, now, min)` is
  a pure function with `MIN_INTERVAL_MS = 1_000`; the last request time lives in the cache database,
  so restarting the app does not buy a free request. A clock that moved backwards counts as "just
  asked".
* **Answers are cached on disk.** `<app-data>/cache/geocode.db` (SQLite, WAL) holds
  `geocode_cache(key, query, fetched_at, payload)` with a 30-day window and a 2,000-entry cap, keyed
  by SHA-256 of provider + normalised query + limit, so changing the endpoint never mixes providers.
  Empty answers and failures are treated differently: "no place found" is a cached answer, a 403 or a
  timeout is not.
* **The cache is disposable.** It sits beside `prefs.json`, never in `library.db`: no dataset, export
  or validation touches it, and deleting `cache/` costs one repeated search.
* **No query log.** Only the single last-request timestamp is stored. A log of every address typed
  would be a diary of where the user looked, so ADR-011's "persistent request log" is deliberately
  not implemented that way.
* **Identity and attribution.** `User-Agent: GeoPoint/<version> (+https://github.com/aipiary045-spec/geopoint-desktop)`,
  and `ATTRIBUTION` ("© OpenStreetMap contributors (ODbL)") travels in the command's reply so the
  window shows it beside the results instead of a front-end constant drifting from the provider.
* **Failures degrade to the coordinate field.** Network errors read as "address lookup needs an
  internet connection (…) — type coordinates instead"; 429 becomes "try again in N seconds" using
  `Retry-After`; anything else names the status. A place whose coordinates are missing, unparseable
  or outside the world is dropped rather than plotted, and `limit` is clamped to 1..=10 so a caller
  cannot turn this into a bulk query by accident.
* **The provider is configurable** through `prefs.json` → `geocode_endpoint` (a self-hosted Nominatim
  or a proxy); no Settings field yet. Only the Nominatim request/response shape is supported.

The transport is behind the `GeocodeTransport` trait: `ureq` in the shipped build, a fake in tests.
That is what makes the whole client — spacing, cache, URL, JSON, error mapping — testable without a
network, and it keeps a future async or system-HTTP transport a one-file change.

**Consequences.** Address search works without a key or an account and obeys the policy by
construction; the app still starts and exports with no network. What gets worse: the answer depends on
a donated service with no SLA; a fresh answer can be up to 30 days old; there is no offline address
search; and the 1 req/s limit is per application, so a widely distributed build would have to point
at its own instance — the configurable endpoint is the escape hatch, and that is why it exists.

**Rejected.** Bundling a planet-scale geocoder (installer size, an operator, daily re-imports); a
city-level gazetteer as the whole answer (wrong granularity for the journey); paid geocoders (out of
scope); autocomplete (forbidden by the policy and would get the app blocked).

**Not covered here.** Reverse geocoding (a click → address label), which is a separate endpoint and a
separate policy question; Photon's GeoJSON response shape; and the public-instance contact detail a
wide release should carry.

---

## ADR-025 — The draw tool shares the left drag with the map instead of owning it

**Status.** Accepted (2026-11-27). Supersedes the gesture split recorded in the 2026-11-24 *drawing*
entry of `DEVELOPMENT_PLAN.md`, which disabled `dragPan` while the draw tool was active.

**Context.** The draw tool took every left press in draw mode: a drag traced a freehand outline and a
press that never moved added a corner. To keep the two apart it called `map.dragPan.disable()`
whenever the mode was "draw". Once **Draw area** was selected the map could no longer be moved with
the gesture everyone uses — only the wheel, the +/- keys and the arrow keys worked — so a user picking
a boundary somewhere else had to leave the mode first. Reported as "when draw area is selected you
can't move around on the map using click hold drag".

**Decision.** The map keeps its drag in every mode.

* **Left drag pans**, exactly as in radius mode. `dragPan` is never disabled for the mode.
* **A click adds a corner.** A press that stays inside `CLICK_SLOP_PX` (8 px, `isClick` in
  `src/mapwidgets.ts`) is a click, which is the backstop for a click that arrives with no drag behind
  it: MapLibre suppresses the click after a pan, and the slop covers the cases where it does not. The
  map's own `clickTolerance` is the same number, so the press is judged by one threshold on both
  sides of the gesture.
* **Tracing is armed, not held.** A **Trace with drag** button in the draw panel arms the pen for one
  outline: the next drag traces (sampling every 6 px, capped at 2 000 points), then the drag goes back
  to the map by itself, so the mode cannot be left unpannable. Shift+drag still traces without the
  panel, for a one-off; `boxZoom` is `false` because MapLibre's box zoom already claims Shift+left-drag.
* **A press on a corner handle still moves that corner.** That press, and a Shift trace, disable
  `dragPan` for their own duration and hand it back on `mouseup`; a window-level `mouseup` does the
  same, so a release outside the window cannot leave the map unable to pan.
* **The cursor is MapLibre's**: grab, grabbing while panning, `pointer` over a handle. The draw
  mode's crosshair is gone, because the primary gesture there is now the map's own.

**Consequences.** Panning works in draw mode, including touch panning, which the mode used to disable
as well. What gets worse: tracing is two gestures — arm, then drag — unless Shift is held, and
Shift+drag no longer box-zooms. A click inside the "Offline grid" note in the map's top-left corner
used to be swallowed by that overlay; the notes are click-through now (see the tolerance addendum).

**Trackpad addendum.** The gesture above assumes Shift can be held while dragging with the same hand,
which is the wrong assumption on the laptop this runs on: a trackpad drag is often a tap-drag, and a
9 px handle is a small target for a trackpad pointer. So the pen is armed from the panel instead of
from a held key, handles are drawn 11 px across instead of 9, and the hit test is a square of
`HANDLE_HIT_PX` = 9 px each way around the pointer (`handleHitBox` in `src/mapwidgets.ts`), shared by
the press that grabs a handle and the hover that changes the cursor. The square is MapLibre's shape
(`queryRenderedFeatures` takes a box), and its corners reach 12.7 px from the pointer, which is as far
as a trackpad should have to aim. Two-finger scrolling still zooms and pinch still zooms through
MapLibre's `scrollZoom`; that is the convention every web map uses, so it was left alone.

**Tolerance addendum.** 4 px is a mouse number. A trackpad click is a finger settling on the key with
a button underneath it, so the pointer drifts several pixels between press and release, and those
clicks were being read as pans — the map nudged and nothing was placed. `CLICK_SLOP_PX` is now 8 px,
and `clickTolerance: CLICK_SLOP_PX` is passed to `new maplibregl.Map`: MapLibre's default of 3 px
otherwise started panning on the same drift, so raising only the click test would have placed a
corner *and* moved the map under it. One number, both sides. Also fixed here: the `.map-notes` stack
in the map's top-left is a column of `<p>`s that no one can click for anything, and it sat over that
corner swallowing map clicks; `pointer-events: none` on `.map-notes` lets them through, so the
corner is ordinary map again.

**Alternatives rejected.** Separate Pan and Add-corner tools (a mode for something every map already
does); right-drag to pan (unfamiliar, and MapLibre already rotates on it); tracing only while a second
button is held (same modifier cost, worse discoverability); pan on a middle drag (invisible on
trackpads).

## ADR-026 — The window is a survey sheet: two tabs, one accent, the reading in the collar

**Status.** Accepted (2026-11-27). Supersedes the visual direction of the 2026-11-26 UI passes, not
their behaviour: every gesture, request and export path recorded above still holds.

**Context.** The UI worked and read badly. At the 1366×768 window this ships to, the panel held nine
sections in one 340 px column — 1 230 px of content in a 768 px window — so datasets, the area
controls, saved areas, the explorer and a setup disclosure were one scroll strip. A sticky export bar
sat over the bottom of it and covered the panel's own last instruction. Two filled teal buttons
("Import KMZ" at the top, "Export area as KMZ" at the bottom) competed for primary. Teal meant the
primary action, the selected dataset, the active mode, the slider thumb, the focus ring and the
dataset itself on the map; amber meant the area *and* a warning. Every object had the same 8 px radius
and the same border. And the default base map — an offline grid — was a near-black field (#0b1017)
with the graticule at #1b2836 and features at 18 % opacity, so the app's one distinctive property, no
network needed, looked like nothing had loaded.

**Decision.** A light "field sheet": the window is a map sheet with a printed collar and a margin.

* **Palette.** Cool drafting paper `#eceee9`, sheet `#e4e7e0`, ink `#161b1a`, rules `#c9cfc5` and
  `#a7b0a5`, and exactly two marks: mapping green `#14513b`/`#1f7a57` for dataset features and
  boundary magenta `#b02063` for the area being chosen. **Ink is chrome and action; magenta is only
  ever the area.** That is why the radius slider's track head is magenta while every button is ink.
* **Type.** Bundled Barlow (400/500/600) for text and IBM Plex Mono for every figure: the count, the
  measurements, coordinates, radii, table columns, timestamps. Numbers are what this tool is for, and
  a tabular figure is what makes them scannable.
* **Structure.** The panel is a header (wordmark, one quiet **Import**) and two tabs, **Area** and
  **Library**. Area is the job: mode, address, coordinates, presets, radius, the cut-geometry option,
  progress and the last export. Library is everything visited once: datasets, name search, saved
  areas, the explorer and the setup disclosure. The map key sits at the foot of the Area tab.
* **The collar.** The reading — count, land, road, geometry counts, sample names — and the one filled
  button in the window (**Export KMZ…**) live in a bar above the map, and the scale, pointer position,
  truncation warning and base-map name live in the bar below it. The number is in the sheet's margin,
  where a paper map keeps its scale and grid letters, not in a strip that covers the controls.
* **The map is drawing paper.** The offline grid is the default and now reads as one: paper ground,
  a hairline graticule at `#c3cbc0`, green ink features, a 2 px magenta boundary and only a 6 % wash
  inside it (10 % turned the map pink and muddied everything under it).
* **Two families, not five radii.** `4px` for anything field-like, `6px` for the two floating
  surfaces (inspector, explorer) and the primary button, `0` for printed rules and bars.

**Consequences.** The panel no longer scrolls at 1366×768 (666 px of content in a 666 px pane), and
there is one filled button instead of two. Nothing at the top-left of the map eats clicks any longer
because the notes that did it are gone: the basemap name is in the bottom collar and the truncation
notice is a readout, not an overlay. Costs: two new runtime dependencies (`@fontsource/barlow`,
`@fontsource/ibm-plex-mono`) and about 180 KB of woff2 in the bundle, accepted because an app that
promises to work with no connection cannot fetch fonts from a CDN; and a light window for a tool that
used to be dark, which suits the OSM raster base map it can switch to and does not suit a dark desktop.
Muted text was darkened to `#57625b` after measuring: the first pass sat at 4.68:1 on paper, which
passes AA by a hair at 11 px, and is now 5.44:1.

**Alternatives rejected.** Keep dark and rebuild it as a graphite instrument panel with a 56 px icon
rail (still a shorter jump from what existed, and dark-on-teal was already refined twice); fix only
the information architecture and leave the palette (leaves the offline map a void); systems fonts only
(cheaper by 180 KB, and gives up the one thing that makes the sheet look drawn rather than templated).

**Not verified.** A physical trackpad, the Tauri window on Windows, real OSM raster tiles under this
palette, and how the sheet reads on a low-brightness laptop screen outdoors.

## ADR-027 — Street is the default base map, satellite is optional, and neither is OSM's tile server

**Status.** Accepted (2026-11-27). Changes the default recorded with the offline-first basemap in
`PROJECT_ARCHITECTURE.md` and the CSP in `src-tauri/tauri.conf.json`.

**Context.** The app shipped with the offline lat/lon grid as its default, chosen so a normal run made
no network requests. It made the map the weakest part of the window: no roads, no places, no context,
and after ADR-026 that pale grid sat next to paper-coloured chrome and read as empty paper. Reported
as "the map is hard to read right now", with a request for street by default and satellite as an
option.

**Decision.** Three base maps, chosen in Setup, and none of them served by `tile.openstreetmap.org`.

* **Street (default).** OpenFreeMap's Liberty style: vector tiles from OpenStreetMap data, no API key,
  no request limit, commercial use allowed, and road casing plus labels that OSM's raw raster
  simply does not have. The OSM Foundation's tile server is donated capacity whose usage policy
  requires an application to identify itself with a `User-Agent` and to send a `Referer`; a Tauri
  webview can do neither reliably, so continuing to point at it was the wrong side of that policy.
* **Satellite.** The Sentinel-2 cloudless mosaic served by EOX, about 10 m per pixel, keyless and
  global. It is **CC BY-NC-SA 4.0: free for non-commercial use, not for shipping commercially**, and
  that is written in the panel's own hint and in the collar, not just here. A licence that covers
  commercial distribution needs an API key: Stadia's Alidade Satellite or MapTiler. Swapping to one
  is a single URL constant plus its host in the CSP.
* **Offline.** The graticule, unchanged, and still the base map with no requests at all.

**How a base map is applied.** A base map here is a whole style, not a layer: `map.setStyle` replaces
it and takes every source and layer with it. So the overlays moved from a one-shot `load` handler to
`style.load` (`addOverlays`, guarded by `getSource`), the graticule source is re-added and refilled on
every style, and a `styleEpoch` counter re-applies the feature, area and handle data from the state
that did not change. Without that counter a switch back to street would have shown a clean map with
the count still reading 14 — the data layers would simply be gone.

**Readability.** A street map and imagery are busy, and the paper palette's thin green line vanished
into a park or a green field. Every overlay stroke is now drawn twice: a paper casing (`#f6f7f3`) and
the ink on top of it (`#101a16` for features, `#b02063` for the area). The casing is what the line is
read against, so the ink no longer depends on what happens to be underneath it. The area wash dropped
to 7 %, because at 10 % a 2 km circle fogged every label it covered.

**Consequences.** The default now makes network requests, which reverses the earlier "a normal run
makes none" property: with no connection the tiles fail silently and the map is paper until the user
switches to Offline, while import, drawing, preview and export are unaffected. The CSP allows exactly
two remote hosts (`tiles.openfreemap.org`, `tiles.maps.eox.at`) and no longer `tile.openstreetmap.org`.
Sentinel-2 tiles are overzoomed past z14, and the mosaic is a seasonal composite: it is a locator, not
survey evidence. Satellite imagery is not written into any export — the KMZ still carries the KML
source and the drawn geometry, so nothing here changes what an export contains.

**Alternatives rejected.** Esri World Imagery (its terms are the Esri Master Licence, it is not
intended for third-party tiles, and Esri explicitly rules the service out for offline export);
Stadia and MapTiler now (excellent, but each needs a key and a paid plan before it can be shipped,
and this app has no key store yet); Protomaps (a street basemap only, and its hosted API needs a key —
although a self-hosted PMTiles file is the natural endgame for a truly offline vector map); CARTO
basemaps (key required since they moved behind it); keeping OSM raster and adding a satellite layer
(solves the view, keeps the policy problem).

**Not verified.** Tauri's WebView2 honouring this CSP against both hosts (checked in a Chromium
preview only), the licence position for any future commercial distribution, and imagery currency —
the 2024 mosaic is current at the time of writing, not necessarily where the user is looking.

**Placement addendum.** The switch first shipped inside the Setup disclosure on the Library tab:
Library, then open Setup, then press one of three buttons. That was the right home while there were
only two base maps and one of them was the default, but satellite made this a control used in the
middle of the job — toggle, look at the imagery, toggle back — and it was three clicks to reach. It is
now a three-button chip floating on the map's bottom-left (`#101a16` fill for the active one, paper
under it), and the Base map section is gone from Setup rather than duplicated there. The corner was
chosen around the overlays: top-right is the inspector, the explorer spans the bottom but now ends
48 px above the switch so it cannot cover it, and top-left is where a first corner gets placed. The
licence that used to be spelled out beside the buttons is on the Satellite button's tooltip and in the
map's own attribution, which has to carry it anyway. The panel did not grow — the Area pane still
measures 666 px of content in a 666 px pane at 1366×768, and removing the Setup section made the
Library tab shorter.

**Overlap addendum.** Measured at 1366×768 with the explorer open and a row clicked — which is the
normal path, because opening a feature from the table is what opens the inspector — four collisions
showed up: the inspector lay over the explorer's own filter row and close button; at 384 px the
base-map chip was under both the inspector and an expanded attribution; and the inspector covered the
explorer there too. Worse, at 768 px the whole page was 942 px wide inside a 768 px window, so a
horizontal scrollbar appeared and the inspector was cropped at the right edge.

The last one was not caused by this work at all: `.stage` declared rows but no columns, so its
implicit `auto` column sized to the collar's max-content (the reading, the figures and the button,
about 626 px) and stretched the page. It is now `grid-template-columns: minmax(0, 1fr)`, which is
what the collars were written to expect.

The layering rules are now explicit, driven by `with-inspector` / `with-explorer` modifiers on the
map container, because CSS cannot otherwise ask whether a floating panel is open:

* **≥ 1120 px**: two columns. The explorer's right edge stops 10 px short of the inspector.
* **820–1119 px**: two bands. Inspector capped at 46 %, explorer at 38 %.
* **≤ 820 px**: the chip moves 40 px up so an expanded attribution (about 300 px wide) cannot reach
  it, the explorer sits above the chip, and both panels are capped with `calc(100% - 94px)` and
  `calc(100% - 95px)` — measured from the chip rather than as percentages, because a percentage cap
  collided with the fixed-height chip as soon as the window got taller.
* **≤ 760 px**: the map is about 250 px tall, which cannot hold the table, the inspector and the chip.
  The inspector is what was just asked for, so the explorer steps aside while it is open and returns
  when it closes; its state is untouched, so nothing is lost.

**Verified** at 384×745, 384×900, 768×1024, 900×700 and 1366×768, with the explorer open and a row
clicked: `document.scrollWidth` equals the viewport at every size, and every pairwise intersection
between the chip, the explorer, the inspector and the attribution control is empty.

**Legibility addendum.** The street base map moved from OpenFreeMap's **Liberty** to its **Positron**.
Liberty is a coloured general-purpose map — orange roads, strong land-use tints, dense labels — and
those are exactly the things a 1.7 px ink line has to be read against. Positron keeps the roads and
labels but drains them to pale greys, so the features, the magenta ring and its wash are the loudest
marks on the map, which is what a data overlay needs. Both are the same URL with a different last
word, so `bright`, `liberty` and `dark` are one constant away if the preference changes.

**Hover addendum.** A placemark could be clicked to open the inspector and nothing said so: the
cursor stayed a grab hand until the click. Radius mode now runs `queryRenderedFeatures` at the pointer
and shows a pointer cursor over a feature, skipping the test mid-drag so a pan keeps its grabbing
cursor and skipping it while the draw tool owns the cursor. It is the same query the click already
runs, just at the position under the pointer.

## ADR-028 — Sized for an occasional user, not a power user

**Context.** The app is used by an older gentleman with limited computer experience. The
Field-sheet rebuild was tuned for someone who reads a 11.5 px label without leaning in, and
that assumption was wrong: the sheet carried a 13 px body and most labels between 10.5 and
12.5 px, controls around 30 px tall, a checkbox the size of a pinhead, and four separate ways
to set the centre — address, typed pair, exact degrees, and clicking the map. Nothing was
broken for a power user; all of it was work for the person this was built for.

**Decision.** Legibility and one-path-at-a-time over density:

* **A type floor.** The whole sheet moved up one step: body 13 → 15 px, labels 11.5 → 13.5,
  hints 11.5 → 13, table rows 11.5 → 13.5, headings 12 → 14, the wordmark 16 → 18. Nothing
  in the panel is smaller than 12.5 px any more. The collar's figures stay the smallest text
  on screen (12.5 px mono) because they are a readout, not an instruction.
* **Control targets.** Inputs, segments and buttons went to roughly 40 px tall (padding 7 → 10),
  the radius thumb from 12 to 20 px on a 3 px track, the checkbox to 18 px, the base-map chip
  from 35 to 42 px. The panel column grew 316 → 344 px to hold the larger text without wrapping
  every label.
* **One path, the rest one click away.** The typed latitude/longitude pair and the two exact-degree
  fields now share a single disclosure that still reads the centre out in its summary
  ("Type the centre — 53.40000, -1.50000"). The visible order is now: pick radius or draw, search
  or click the map, pick a size, export. That also paid for the larger type inside a panel that
  was already full.
* **Words.** "Cut geometry to the area" → "Trim features at the edge", "Crossing features are cut
  to the edge" → "Features crossing the edge are trimmed", the keyboard-panning sentence is gone
  (it answered a question nobody asked and made the map sound harder than it is).
* **Zoom buttons.** Wheel and pinch zoom are invisible affordances. Two 38 × 36 px buttons sit at
  the right end of the base-map chip, behind a hairline, because every map corner is already
  claimed by a panel at some width — riding in the existing cluster inherits its placement and
  needed no new collision rules.
* **The radius box says what it is.** The label reads "Radius 2.00 km" while the box beside the
  slider counts metres, so it now carries a visible "m" and an "in metres" accessible name.
* **A taller map in narrow windows.** The stacked layout went from 44 vh to 52 vh of map; at
  44 vh a 745 px window left 250 px of map, which is barely a map once the chip and an open
  feature sit on it.

**Consequences.** The area tab still fits 1366 × 768 exactly (no scroll), and the Library tab still
scrolls when it is long. The sheet is no longer dense enough to show every control at once — that
is the point of the disclosure, and the summary keeps the hidden values visible. Denser chrome had
to give way: the collar's figure line stayed at 12.5 px rather than growing with the rest.

**Verified** with the dev server in the cloud browser at 1366 × 768, 1024 × 768, 800 × 900 and
384 × 745, explorer open and a table row clicked: no overlap between the base-map chip, the
explorer, the inspector, the attribution and the demo note at any size, the page width equals
the viewport at every size, and the active tab scrolls by 0 px at 1366/1024/800. Zoom buttons
moved the scale label from 1 km to 500 m at 1366 and 2 km → 1 km → 500 m → 200 m at 384.
`npm run build` clean, `npx vitest run` **88 passed**.

**Not verified:** the Tauri window (Chromium preview only), and any real use by the intended
user — the sizes here are argued from standards, not from watching him work.

**Recalibration addendum.** ADR-028 above over-read the brief. The user is an adult with plenty of
experience of ordinary software and less of this kind of tool — not someone with low vision — so
a 15 px body and 40 px controls made the app look like a large-print edition and cost it panel
space. The scale was brought back to a comfortable middle: body **14 px**, labels and table rows
**13**, hints 12.5, floor 11.5 (the collar's figures), inputs and buttons ~36 px tall, radius thumb
16 px, checkbox 16 px, base-map chip 37 px, panel 332 px. What stays from the pass is everything
that was about *understanding* rather than *seeing*: the single centre disclosure, the plain
wording, the zoom buttons, the radius box's "m", and the taller map in narrow windows.

**Scaling addendum.** A 1366 × 768 laptop at 125 % scaling gives a 1093 × 614 CSS viewport and at
150 % gives 910 × 512 — smaller than the 1366 × 768 the sheet was designed against. Checked with
the explorer open and a row clicked, at both: the page does not scroll (`scrollWidth` and
`scrollHeight` equal the viewport), and **Export KMZ is fully inside the viewport in both** at
(969–1079, 7–46) and (786–896, 7–46). Two defects surfaced and were fixed:

* **The switch and the attribution collided at 910.** The chip is ~280 px wide and an expanded
  attribution ~340, so they cannot share the bottom edge of a 578 px map. The narrow-layout
  breakpoint moved from 820 to **1020 px** (the same rules, earlier), which is where a 910 px
  window now sits — the switch moves above the attribution instead of under it.
* **The table collapsed to its header and footer at 512 px tall.** Two bands plus the chip left
  the explorer's scroll area at zero height: it rendered a filter row, a column header, and
  "1–22 of 22", with no rows to click. Below **600 px of window height** the explorer now steps
  aside while the inspector is open, exactly as it already did below 760 px of width; the
  inspector — the thing that was just asked for — keeps the space, and the table returns when it
  closes.

**Remaining, accepted:** at 1093 × 614 the open explorer shows two rows before its own scrollbar.
It is usable and it no longer clips, but a shorter window cannot give the table more without
taking the space from the inspector.

**Not verified:** Windows itself at 125 %/150 % (the viewports were emulated at those CSS sizes in
Chromium, not on a scaled WebView2), and the actual laptop's DPI behaviour.

## ADR-029 — Pipelines are the subject, not the edge of a polygon

**Context.** The app exists so an oil company can cut a large KMZ down to the area being worked:
the features that matter are pipelines and pads. On the map, a line feature and a polygon outline
shared one pair of strokes — 3 px paper casing, 1.7 px `#101a16` ink — so a network of pipelines
read as grey texture laid over the base map rather than as infrastructure, and worse on Positron's
pale roads and at laptop zoom.

**Decision.**

* **Lines get their own, heavier pair.** A 6 px paper casing at 0.92 and a 3 px ink stroke at full
  opacity, with round joins and caps. Polygon outlines keep the light pair (3 / 1.7) because an area
  boundary is context, while a pipeline is the thing being cut for. This is nearly double the old
  weight and the casing, not the base map, is what the stroke is read against.
* **The palette does not change.** Lines stay ink: near-black on a pale map is the highest contrast
  available, and magenta stays reserved for the area being exported. Weight and casing carry the
  distinction, so a pipeline never reads as a boundary.
* **The pointer picks a line out.** Hovering thickens what is under the pointer — line 3 → 6 px
  (casing 6 → 10), polygon edge 1.7 → 3, point radius 3.5 → 7 — so one pipeline can be identified in
  a hundred without clicking each one.
* **Feature state, not a second source.** The features source now carries `promoteId: "id"` (the KMZ
  id is already in `properties.id`), and the hover is a `["feature-state","hover"]` case inside the
  existing paint properties. A dedicated "hover" source was tried first: it needs `setData` on every
  pointer move, which round-trips through the worker, and in practice the layer rendered nothing.
  Feature state is a paint-time lookup and needs no re-upload.
* **The click and hover hit-tests name the new layer.** Polygon edges moved `features-line` →
  `features-edge` for polygons, so both queries list `features-points`, `features-line` and
  `features-edge`; without that, clicking a polygon would have started moving the area centre
  instead of opening the inspector.

**Consequences.** At 3 px on a 6 px casing a dense network reads as a network, which is the point,
but it is a heavier map than before; if it proves too heavy the widths are two numbers in
`addOverlays`. Promotion gives every feature an id, so future selection highlighting is available
without another data path.

**Verified** in the cloud browser at 1366 × 768 on the demo dataset: lines render visibly heavier
than polygon edges over the street base map; with `feature-state.hover` set on line 16
("Low Fell circuit") that line renders at double width in a clipped screenshot comparison; the
pointer path sets the state (`getFeatureState({source:"features", id:7})` → `{hover:true}`) and the
cursor still turns to a pointer over features. `npm run build` clean, `npx vitest run` **88 passed**.

**Not verified:** a real pipeline KMZ (the demo dataset is a fictional 14 features), the Tauri
window, and how the heavier network looks where lines are dense — the demo has five.

## ADR-030 — Every line says its name, or offers a dot

**Context.** With ADR-029 a pipeline became visible, but still anonymous: a line could only be
identified by pointing at it and opening the inspector, one at a time. For a KMZ that exists to be
cut down to an area of pipe, that is the wrong way round — the map should say which line is which.

**Decision.**

* **One mark per line, at its middle.** A named line gets its name in a horizontal label sitting
  just above the line; an unnamed line gets a hollow dot. The mark carries the line's id, so
  clicking it opens the pipeline's own inspector rather than a marker's.
* **Not text along the line.** `symbol-placement: "line"` was built first and looks right on a
  gentle curve; on a pipeline made of doglegs the name runs at every angle and some of it comes out
  upside down. A horizontal label at one place on the line is what a route map actually does, and it
  is what someone with less computer experience can read at a glance.
* **The mark is derived, never stored.** `lineMarks()` turns the loaded collection into one point per
  LineString, and `setFeatureData` writes the features and the marks together so they cannot drift.
* **Labels are map glyphs, not the UI fonts.** The street style already ships a glyphs URL; the
  satellite and offline styles are built in this file, so they now carry the same OpenFreeMap
  `{fontstack}/{range}.pbf` URL (the CSP already allows that host) and the layer asks for
  `Noto Sans Regular`. On the offline base map this means labels need a connection, like the tiles
  do; without one they simply do not draw.
* **Labels are hit-testable.** `line-mid` and `line-name` joined the hover and click queries, so the
  mark behaves like the pipe: pointer cursor, click opens the feature.

**Consequences.** A dense field of pipes now has text in it; MapLibre's collision handling drops
labels that do not fit, so the map thins them out rather than overprinting. Below zoom 10 the label
layer is hidden, where the whole network is on screen and every label would collide.

**Verified** at 1366 × 768 on the demo dataset: four named lines show horizontal labels at their
midpoints ("Riverside trail", "High Tor ridge walk", "Moorland bridleway", "Low Fell circuit");
clicking the "Riverside trail" label opens the inspector for that LineString (3.44 km). The dot path
was verified by temporarily inverting the name test so named lines drew dots, then reverted.
`npm run build` clean, `npx vitest run` **88 passed**.

**Not verified:** a real KMZ whose pipelines have no name, how a dense label field looks (the demo
has five lines), and glyph loading in the Tauri WebView2.

**Polygon addendum.** Lines were not the only anonymous features: an oil pad is a polygon, and it had
no name on the map either. The mark now covers both — `featureMarks()` (was `lineMarks()`) walks every
feature, and `geometryAnchor()` decides where its mark goes:

* **Lines** keep the middle vertex, which is on the line by definition.
* **Polygons** use the **area centroid** of the outer ring, computed from the ring's cross products.
  A ring's middle vertex is a corner, so a pad's name would have sat on its fence line; a bounding-box
  centre would have fallen outside an L-shaped pad. An area-weighted centroid sits where the shape
  actually is, however unevenly its vertices are spaced.
* **MultiPolygons** use the largest part, so a pad drawn as one block plus a sliver is labelled on the
  block.
* **Degenerate rings** (zero area) and features with no usable ring get no mark: there is no inside
  to put one in.

Everything else is unchanged from ADR-030: a name is drawn horizontally just above the mark, an
unnamed feature gets the hollow dot, both carry the feature's id, both are in the click and hover
hit-tests, and the label layer still starts at zoom 10.

**Verified** at 1366 × 768 on the demo dataset: four named polygons show labels at their centroids
inside their outlines ("Millbrook Common", "Low Fell reservoir", "High Tor crags"), the four line
labels are unchanged, and clicking the "Millbrook Common" label opens the inspector for that
**Polygon** (80.29 ha). `npm run build` clean, `npx vitest run` **88 passed**.

**Not verified:** an unnamed pad in a real KMZ, dense fields, and a ring-shaped pad whose centroid
would fall inside its hole — the mark would land in the middle of the hole, which is the one shape
where an area centroid is the wrong answer.

## ADR-031 — The base map is imagery with roads on it, and it opens that way

**Status.** Accepted (2026-11-28). Supersedes the base-map choice in ADR-027 (street by default,
Sentinel-2 as the satellite option) and the "a normal run makes no network requests" position
recorded there.

**Context.** ADR-027 made the pale Positron street style the default and offered the Sentinel-2
mosaic as the satellite option, rejecting Esri World Imagery on licence grounds. Living with that
produced a plain verdict: the map still did not do the job. Sentinel-2 is a seasonal 10 m composite —
farmland, forest and water in four colours, with no roads, no place names and no pad fences on it — so
it can say "this is the general area" and nothing else, at exactly the zoom where a lease boundary
needs to be read against a treeline. Positron is a drawing of the roads, not the ground. The request
that followed was specific: a satellite map that shows roads, and make it the default.

**Decision.** The default base map is **Esri World Imagery with the World Transportation overlay on
top** — two raster sources in one MapLibre style, imagery underneath, the transparent road and
place-name overlay above it. Keyless, global, z0–z19, about 0.3 m per pixel in settled country. The
overlay is the part that earns its place: at the zoom a pad is drawn at, its grey linework and labels
are the only thing that separates one green field from the next.

Street (OpenFreeMap Positron) and Offline (the graticule, no requests) stay exactly as they were, one
click away in the map's own switch — street for a slow link and for road names the raster overlay
drops at continental zoom, offline for a machine with no network.

**The licence, stated plainly.** Esri's basemap services are licensed for use with an ArcGIS
subscription and exclude commercial redistribution of the tiles; they are not public-domain data, and
this app has no key store. That is the same class of restriction the Sentinel-2 mosaic carried
(CC BY-NC-SA 4.0, non-commercial), so the change does not make the position worse — but it does not
make it clean either, and it is recorded in the switch's tooltip, in the map's attribution control and
in the collar rather than only here. **A commercial rollout needs a key:** ArcGIS, MapTiler or Stadia
all serve imagery with a road overlay, and the swap is two tile URLs plus one host in the Tauri CSP.

**Why the earlier rejection was reversed.** ADR-027 rejected Esri partly because the service is "not
intended for third-party tiles". That is still true of a keyless application. What changed is the
weighting: imagery with no roads on it was rejected in use for the job it was installed to do, while
the licence question is a commercial-licensing decision that a paid tile plan answers. Shipping the
map that works and stating the terms beats shipping the map that does not.

**Consequences.** The default now needs a connection, and with none the map is paper until Offline is
pressed; import, drawing, preview and export are unaffected. Tiles are JPEG at about 10 KB each and
the road overlay is a second request per tile, so the request count roughly doubles per pan; MapLibre
overzooms past z19 instead of asking for tiles the service would only enlarge. Imagery currency is
whatever Esri's contributors last flew, which is not uniform — 0.3 m in Texas, less in the North Sea.
Nothing about imagery reaches an export: the KMZ still carries the KML source and the drawn geometry.

**Alternatives rejected.** Sentinel-2 plus a separate OSM road overlay (the 10 m mosaic is not a
locator at lease scale, and OSM's tile server is donated capacity with a usage policy a webview cannot
meet); MapTiler and Stadia satellite (the right answer for a commercial rollout, but each needs a key
and a paid plan and this app has no key store); Google and Bing imagery (prohibited by their terms);
USGS/NAIP (United States only, no roads, enormous tiles).

**Verified** in Chromium at 1366 × 768 on the demo dataset: 48 `server.arcgisonline.com` tile
requests, all 200; imagery, road linework and place names all render; the switch opens with Satellite
pressed; the collar reads "Esri World Imagery · roads"; the attribution control sits clear of the
switch; no 4xx resource. `npm run build` clean, 88 tests pass.

**Not verified.** WebView2 honouring the widened CSP (Chromium only), Esri's rate behaviour on a
metered link, imagery coverage at the user's own fields, and the licence position for commercial
distribution.

## ADR-032 — Imperial only: acres and miles, no unit picker

**Status.** Accepted (2026-11-28). Supersedes the display-unit picker added for the 2026-11-26 units
change and the unit-switching half of ADR-028.

**Context.** The picker existed because field data can be read by someone who talks in acres and
miles and by someone who talks in hectares and kilometres. In use the answer was simply "we work in
imperial, we don't need to switch". A control that only ever holds one value is worse than no
control: it is a thing to mis-set, a question to answer, and another row in a panel that is meant to
stay short enough to fit a 1366 × 768 window without scrolling.

**Decision.** Two fixed display units, as constants in `src/App.tsx`: `LENGTH_UNIT = "mi"` and
`AREA_UNIT = "acre"`. The Setup section that held the two pickers is gone, and so are the imports
that fed it. `src/units.ts` keeps its whole table — every factor, every formatter, every test —
because the conversions are what the display runs on; only the choice is removed.

Three things had to follow the decision rather than be left metric:

* **The scale bar** (`mapwidgets.scaleBar`) now picks 1/2/5 × 10ⁿ feet up to 2,000 ft, then half-mile
  and whole-mile steps, labelled `ft` and `mi`. A bar reading "2 km" under a panel reading "1.24 mi"
  asks the reader to convert in their head, which is the work the panel exists to save.
* **The radius box** beside the slider now shows miles, to two decimals, instead of metres with an
  `m` suffix. It was the one control that stayed metric whatever the panel said; the slider still
  counts metres internally because the index and the Rust area maths do.
* **The default radius** is one mile (1,609.344 m), so a fresh window opens on "1.00 mi" rather than
  converting 2,000 m into "1.24 mi" for no reason.

**Consequences.** A metric reader has no path any more; that is the decision, and it is what the users
of this build asked for. `prefs.json` still carries `length_unit`/`area_unit` and the window still
writes `"mi"` and `"acre"` into them, so an older file is neither refused nor reinterpreted; nothing
reads them back. The PDF and the workbook used to say the window could display six units — their
"Units" note now says acres and miles, because that is what the window shows.

**Not verified.** No WebView2 window here, so the miles box and the imperial scale bar were exercised
only in the Chromium preview.

## ADR-033 — Never ask a question with `window.confirm`

**Status.** Accepted (2026-11-28).

**Context.** The library's delete button asked for confirmation with `window.confirm`, and on Windows
it never deleted anything. `tauri-plugin-dialog` installs its own `window.confirm` that invokes
`plugin:dialog|confirm`, a command the plugin stopped registering; the call returns a Promise — or
nothing at all — instead of a boolean, and a `if (!confirm(...)) return;` guard therefore reads "no"
every time. The dialog never appears and the action never runs, silently: no exception, no toast,
nothing in the log.

**Decision.** Questions go through `askConfirm()` in `src/api.ts`, which calls the dialog plugin's own
`confirm` (async, awaited, a native dialog that comes to the front) through the `dialog:default`
permission the app already has. It returns `false` if the dialog cannot open, because a confirmation
that cannot be shown must never be read as consent. Browser demo mode falls back to the ordinary
`window.confirm`, which is honest in a browser.

**Consequences.** Any future confirmation, including the ones this app does not have yet (overwrite an
export, discard a drawn outline), has to be awaited — the surrounding function becomes `async`, and a
caller that forgets `await` gets a Promise that is always truthy, which is the same bug in a new
place. There is no compile-time guard against that; the rule is written here so it is not relearned.

**Not verified.** The native dialog on Windows: this repository has no Windows machine, and the browser
demo does not render the control at all.

## ADR-034 — Navigate by the two halves of the job, not by storage

**Status:** accepted, 2026-11-28.

The panel had drifted into a single column of nine blocks, cut into two tabs named for
storage rather than for work: `Area` and `Library`. The open KMZ — the fact that decides
every control on both tabs — was printed only on the second one, and the feature table was
opened from that tab while it drew itself over the map. A reader had to hold the file in
their head while using the first tab, and look in one place for something that appeared in
another.

**Decision.** The panel is the job, in reading order. A strip under the tabs names the open
KMZ and offers `Change`; `Area` is `Find a place` then `Shape the area`; `Files` is KMZ files,
Saved areas and one disclosure; the feature table is opened from the map, where it appears.
A control lives next to what it changes: the export stays in the collar beside the count, the
table's switch sits in the map's own cluster, and nothing is a link to a panel somewhere else.

**Consequences.** Two tabs and one strip, so the model is "which file, then where and how big".
The table is one chip less discoverable than a labelled link on a list page — accepted, because
it is now one click from the map it describes and the chip carries a tooltip; the alternative
was two ways in, which the panel already rejected once for search.

## ADR-035 — A control that opens something is not a segment

**Status:** accepted, 2026-11-28.

The `Feature list` switch was a segment in the base-map pill and took the same dark fill when open as
the selected base map. One look for two states: "the map draws satellite" and "a table is open over
the map" were indistinguishable at a glance, and the second read as a fourth base map that cannot
exist.

**Decision.** Segments pick one value from a set (Satellite / Street / Offline) and are drawn as
tinted fills inside one pill. A control that opens a panel is its own chip, beside the set rather than
inside it, and says so: a mark, a caret pointing at where the panel appears, and a ring instead of a
fill for its open state. `aria-expanded` + `aria-controls` describe it; `aria-pressed` never did.
The disabled case follows the same rule — the chip keeps its place so the cluster does not move, and
its tooltip names the missing precondition instead of describing what it would do.

**Consequences.** The bottom-left cluster is two objects, 405 px wide at the app's 960 px minimum
window (measured in the preview, not assumed). A future map action — a legend, a measuring tool —
joins the action side of the gap rather than the pill, and has to keep the shared 39 px height, since
the floating explorer's clearance is written against it.

## ADR-036 — The filled button is the next step, and the empty window is the instructions

**Status:** accepted, 2026-11-28.

With no KMZ open the panel showed a library-status strip, a `Open` link into another tab, and the
whole Radius panel — presets, slider, unit box, trim option — none of which could measure anything,
because there was no file to measure. The only control that mattered, `Import KMZ…`, was the
window's quietest button. Nothing on the screen said what the four controls were for or which one
came first, so the app assumed a reader who had been shown it once.

**Decision.**

1. **An empty state describes the job, in order, and carries the action.** With nothing open the
   strip under the tabs is `No KMZ open yet` plus four numbered steps (import → find → shape →
   export) and one filled `Import KMZ…`. It is removed by the first import: the controls it named
   appear in its place, so it teaches once and never becomes furniture.
2. **Controls that cannot act are not shown.** `Shape the area`, the trim option and the feature key
   exist only while a file is open. A disabled slider is not a disabled control, it is a question.
   Address search stays, because it still moves the map and still sets the centre.
3. **One filled button, and it is the next action.** The filled slot marks what to do next rather
   than a fixed function: the import while the window is empty, the export once there is something
   to cut. The header's ghost `Import KMZ…` returns with the first file (loading another is a
   secondary action then), so each state has exactly one way in to each action.
4. **Readouts are written in the reader's words.** `poly / line / pt`, `road`, `resources`,
   `re-imported and matched` and `convex` became `areas / lines / points`, `of road`, `linked
   files`, `checked by re-opening it` and `must bulge outward all the way round`. A count carries
   its noun through one `tally()` helper so `1 area` never prints as `1 areas`.
5. **The circle follows the file.** A newly selected dataset whose bounds do not contain the
   current centre moves the centre to the middle of that dataset, unless a restored session view is
   already being applied. Otherwise the first file a person opens from a different region shows its
   features around a circle that measures nothing — a correct `0 features` that reads as a fault.
6. **A finished export is scrolled to.** `Last export` is below the fold in a 768 px window; the
   answer to "where did my file go" cannot be nine seconds of toast.

**Consequences.** The "one filled button" rule is now about the state, not the export, so any future
primary action has to argue that it is the next step rather than that it is important. Hiding the
area panel with nothing open means the panel's height changes at the first import — accepted, since
the alternative is a first screen full of inert controls. The centre-on-open rule can override a
centre the person placed by hand if they then switch files; that is the intended reading of "open
this file and cut an area in it", and a saved area or session view still wins.

**Not verified.** Windows/WebView2 is not available here: the real empty library, the native import
dialog and the post-export scroll were seen only in the browser preview against a stubbed backend.
The centre-on-open branch was exercised on 2026-11-28 with a stubbed dataset in west Texas: opening
it moved the centre to 31.70000, -102.20000 and the circle landed in the middle of the fitted view.

## ADR-037 — One save control per result; formats live behind it

**Status:** accepted, 2026-11-28.

The finished export showed five files to choose from in a row: the KMZ (already written) followed by
`Save CSV…`, `Save workbook…`, `Save PDF report…` and `Save summary…`. At the one moment the job is
done, the panel asked a second question in a vocabulary — CSV, workbook, PDF — that the person
cutting a lease has no reason to hold. The extras are real and sometimes wanted; they were just
sitting in the primary path.

**Decision.** A result section shows the file it produced and the two things to do with it
(`Show in folder`, `Open in Google Earth`). Any other renderings of the same result sit behind one
disclosure whose summary says what they are for — `Save a table or report as well…` — and are named
by their output rather than their extension: `Spreadsheet (CSV)`, `Excel workbook`, `PDF report`,
`One-page summary`. Closed on arrival; nothing is pre-selected.

**Consequences.** The four formats are one click further away for the person who wants them, and
invisible to the person who does not. The same rule applies to any future secondary output (a
shapefile, a printable map sheet): it joins the disclosure rather than the result's own buttons.
The export itself is unchanged — the KMZ is still the job the collar performs.

## ADR-038 — Two shapes, one size

**Status:** accepted, 2026-11-28.

The area switch read `Radius | Draw area`: a measurement beside an action, so the pair did not say
"pick a kind of area". Worse, the size control underneath is also called `Radius`, which made the
panel say the word twice in two roles — the mode, and the number that belongs to one of the modes.

**Decision.** A mode switch names kinds of the same thing. The two are `Circle` and `Draw area`;
the control that sets the circle's size keeps the name `Radius`, where it can only mean one thing.

**Consequences.** Saved areas still print `1.00 mi radius` (a fact about the shape). The internal
mode id stays `circle`, and the presets' label stays `Radius presets`. Any third shape joins the
same switch as a noun.

**Not verified.** Windows/WebView2 is not available here; the labels were checked in the preview.

## ADR-039 — A toggle states both outcomes before it is touched

**Status:** accepted, 2026-11-28.

`Trim features at the edge` explained itself only when ticked — so the one moment the explanation
was needed (deciding whether to tick it) was the one moment it was absent. Unticked it was four words
of the index's vocabulary on a control with no consequence described.

**Decision.** A switch that changes what gets written says, in one line and in both states, what the
output will contain: what happens when it is off, and what happens when it is on. The label names
the action in the reader's words (`Leave out what crosses the edge`), and the explanatory line
avoids the index's terminology (`trim`, `clip`, `convex`, `feature`) in favour of what the person
will see in the file. A caveat that only applies in one state (`a drawn outline has to bulge outward
all the way round`) appears in that state, next to the switch it belongs to.

**Consequences.** The area section is one line taller, and the line changes as the box is toggled —
accepted, because a reader who toggles it is owed the sentence either way. Any future option that
changes the output (`keep the folder structure`, `include styles`) follows the same shape: label,
both outcomes, state-specific caveat.

## ADR-040 — One name per idea, and the reader's name for it

**Status:** accepted, 2026-11-28.

The window had been rewritten around the person cutting an area, but the explorer, the inspector and
the setup disclosure still spoke the index's language: `Feature`, `KML id`, `Document order`,
`Original markup`, `Attributes`, `Geometry type`, `Polygon`, `unsupported`, `index`, `stored
originals`, `WebView2`. A reader who has never seen a KML met four vocabularies for one thing
(feature, geometry, placemark, item) and two for the same idea in different places (`stored
originals` for the KMZ the app keeps).

**Decision.** Each idea has one name, and it is the name the readout already uses.

* The things in a KMZ are **features** — the count in the collar, the key, the table and the panel
  all say so, and the inspector's bare `Feature` heading (which carried no information of its own)
  is now `Selected`.
* Types are named as the collar tallies them: `Area`, `Line`, `Point` — never the KML geometry names.
  The raw value stays the option's value, so filtering and sorting are unchanged.
* Storage says what it holds: `Search data` and `saved KMZ files`, not `index` and `originals`.
* A value the app could not read is `not read`, not `unsupported`.
* Text taken verbatim from the file is `The KML text for this place`, not `markup`; the raw name
  `KML id` becomes `ID in the file`.
* Setup is `Settings, messages, health check`, and the built-in browser is called that, not WebView2.
* One point is written one way: latitude first, everywhere (the inspector used to print longitude
  first while the panel printed latitude first).

**Consequences.** Any new surface has to pick its noun from this list rather than from the Rust
types; a type the app has not met before is printed as the file wrote it rather than guessed at.
`plainType()` is the single place where a geometry name becomes a reader's word, so the table, the
filter and the inspector cannot drift apart again.

**Not verified.** Windows/WebView2; and two of the strings (`The KML text for this place`,
`Details from the file`) are not reachable in the browser demo, whose features carry no markup.

## ADR-041 — The filter offers words; the store expands them

**Status:** accepted, 2026-11-28.

The Type filter listed one option per geometry name, labelled with the plain word from ADR-040. A
KMZ with `Polygon` and `MultiPolygon` features produced two options both reading `Area`, two
`LineString`/`MultiLineString` options both reading `Line`, and a count split between them — a
reader could not choose between two identical labels, and one option's count understated what it
would show.

**Decision.** The filter is a choice between words, not spellings. `typeGroups()` groups the
facets by word and sums their counts, so there is exactly one option per word. The value sent is
the word (`area`, `line`, `point`) or, for a name the app has not met, the name as written. The
store expands a word to every name it covers — `%Polygon%`, `%Line%`/`%Track%`, `%Point%` — and
matches anything else exactly. `matchesType()` in `src/geometry.ts` is the browser mirror of that
clause, and the two are expected to answer identically.

**Consequences.** Adding a new geometry spelling does not add an option as long as it contains one
of the three words; a genuinely new kind (a `Model`, a `GeometryCollection`) still gets its own
option, printed as the file spells it, until it is given a word. The count on an option is now the
total the table will show for it, which the tests assert for the demo data.

**Verified.** No Rust toolchain here, but the push ran CI (run 46173181656): `cargo test
--workspace` passed, including `a_kind_filter_covers_every_name_that_reads_as_that_word`, and the
clippy and format steps passed before it.

## ADR-042 — A `MultiGeometry` is indexed by its parts, not by itself

**Status:** accepted, 2026-11-28.

A `<MultiGeometry>` is a container. Its `geom_type` was the container's element name, so the
Type filter listed `MultiGeometry` as an option of its own while the three words beside it —
`Area`, `Line`, `Point` — could not find the feature, and the Type column counted it as nothing.
A KMZ that splits one boundary into several polygons, which is what Earth writes, produced
exactly that.

**Decision.** The name is derived from the parts when the file is read. `multi_geometry_name()`
returns `MultiPolygon`, `MultiLineString` or `MultiPoint` when every part is of one kind, and
`None` when the set mixes kinds — the caller then keeps the container's own name. Both readers
call the same function: the node tree collects the parts it walks, the streaming ingester counts
the geometry elements one level inside the container. No SQL changed: the store's word clauses
already match by `LIKE '%Polygon%'`, `%Line%`, `%Point%`, so a named set is found by the word its
name contains.

**Consequences.** The names the index stores are not KML element names for these rows; they are
geometry names in the same family as `MultiPolygon`/`MultiLineString`/`MultiPoint` in GeoJSON,
and nothing writes them into a file — export is the original markup. Reports that print the raw
`geom_type` now print the new name. A genuinely mixed set stays `MultiGeometry` and stays its own
option, which is honest: no one word is true of a set holding an area and a line. A library
imported before this change keeps the old name on those rows until the KMZ is read again, because
the parts are known from the file, not from the stored row.
