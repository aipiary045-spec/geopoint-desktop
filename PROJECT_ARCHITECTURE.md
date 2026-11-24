# GeoPoint — Project Architecture

**Status:** Phase 0 output. Architecture proposed and justified; no application code written yet.
**Date:** 2026-11-24
**Target platform:** Windows 10 (1809+) and Windows 11, x64
**Deployment:** standalone desktop application, off-line capable, no paid services

---

## 1. Executive summary

GeoPoint is a local Windows GIS tool for importing large KMZ/KML files, exploring them on a map,
selecting areas (radius or polygon), and extracting the features that fall inside or intersect
those areas, with measurements and exports.

The requirement that dominates every other consideration is **complete preservation of the original
KMZ data**. That single requirement invalidates the obvious technical shortcut — "load the KMZ with
GDAL and store the result in a geodatabase" — because GDAL's KML reader is documented as *not
KMZ-aware* and as *losing folder nesting*, and its alternative libkml driver *flattens nesting more
than one level deep*. Neither can be the source of truth for an app whose main promise is "nothing
is lost."

The architecture therefore separates three concerns that are usually conflated:

| Concern | Layer | Authority |
|---|---|---|
| The bytes the user gave us | **Archive layer** — immutable, content-addressed copies of the original `.kmz` and every embedded resource | Absolute |
| The structure and metadata inside those bytes | **Structural layer** — a lossless element tree, including unknown elements and raw XML slices | High |
| Fast querying, mapping and measurement | **Index layer** — normalized features, attributes, geometry and spatial index; rebuildable at any time | Derived, disposable |

The index can be deleted and rebuilt from the archive layer at any time. It is never allowed to be
the only place a piece of information exists. This is what makes "we preserve everything" a property
of the design rather than a claim in a README.

The corollary is that **producing a new KMZ from a geographic selection is a primary output, not a
reporting feature**, and it is built from the same two layers: the node tree and its raw slices. A
subset export that reconstructed KML from normalised `name`/`description`/`geometry` columns would
reintroduce exactly the loss this architecture exists to prevent. The feature is specified in
`KMZ_SUBSET_EXPORT.md` and is scheduled in Phase 4B, before the tabular exports.

The resulting stack is Tauri 2 + Rust + React/TypeScript + MapLibre GL JS + SQLite, with **no GDAL
and no C PROJ in v1**. Both are deferred behind clean interfaces, with the reason and the cost
documented in `TECHNICAL_DECISIONS.md` (ADR-002, ADR-007). Concretely, this removes the entire class
of Windows native-dependency risk from the release: the installer carries no GDAL DLLs, no
`proj.db`, no `GDAL_DATA`, no plugin directory and no PATH requirements.

---

## 2. What was actually verified in Phase 0

Honesty about the verification boundary matters more than a confident-sounding plan. The Phase 0
workspace is a **Linux Ubuntu 24.04 x64 VM** (2 vCPU, 3 GB RAM, ~9.6 GB free disk), with Node 26 and
Python 3.12 available but **no Rust toolchain, no GDAL, no Windows SDK and no Wine**. Consequently:

| Claim | Status |
|---|---|
| Tauri 2 is at 2.12.7 (18 Nov 2026), MSRV 1.90, Windows 7 support dropped | **Verified** from the official Tauri release pages |
| GDAL is MIT-licensed and may be redistributed in an installer | **Verified** against gdal.org/license.html |
| GDAL's KML driver is not KMZ-aware; loses nested folders and folder descriptions | **Verified** against gdal.org KML driver docs |
| libkml driver reads KMZ but flattens nesting deeper than one level | **Verified** against gdal.org libkml driver docs |
| `rusqlite`'s bundled SQLite compiles with `SQLITE_ENABLE_RTREE` | **Verified empirically** — read `libsqlite3-sys/build.rs` at `master`; line 180 adds `-DSQLITE_ENABLE_RTREE` alongside FTS5/JSON1/STAT4 |
| crates.io and GitHub are reachable from this workspace | **Verified** by HTTP 200 and a real file fetch |
| Esri World Imagery is not free for this use | **Verified** — Esri staff and the item licence state it requires an ArcGIS licence and is not for commercial use, and is not intended for offline export |
| OSM tile servers prohibit offline/bulk pre-fetch and require a unique User-Agent | **Verified** against the OSMF Tile Usage Policy |
| Nominatim public instance: ≤1 req/s, identifying User-Agent, autocomplete forbidden, ODbL | **Verified** against the OSMF Nominatim Usage Policy |
| **A Windows MSVC build of this app compiles, bundles and installs** | **NOT VERIFIED — impossible here.** Requires a Windows 10/11 machine with VS Build Tools, Rust, WebView2 |
| Real-world KMZ import throughput on 100/250/500 MB files | **NOT VERIFIED.** No GDAL/Rust here, 3 GB RAM, and large fixtures must not be committed |
| Installer size, SmartScreen behaviour, upgrade-in-place | **NOT VERIFIED.** Phase 7, on Windows |

Every performance number in this document is a **target with a measurement plan**, not a measured
result. Phase 2 and Phase 7 exist partly to replace them with real numbers.

---

## 3. System context

```
┌──────────────────────────────────────────────────────────────────────┐
│ WebView2 (Edge Chromium, ships with Win10 1803+/Win11)               │
│                                                                      │
│  React 18 + TypeScript + Vite                                        │
│   Dashboard │ Map Explorer │ KMZ Library │ Geographic Search         │
│   Data Explorer │ Export Center │ Settings                           │
│                                                                      │
│   MapLibre GL JS ── raster basemap via geopoint:// protocol          │
│                  └─ GeoJSON feature sources (viewport-sized chunks)  │
└───────────────────────────┬──────────────────────────────────────────┘
                            │ Tauri IPC (commands + events), JSON
┌───────────────────────────▼──────────────────────────────────────────┐
│ Rust core (single process, multi-threaded)                           │
│                                                                      │
│  ipc/        typed commands, progress events, job registry           │
│  archive/    content-addressed immutable store, SHA-256, verification│
│  ingest/     safe ZIP reader, streaming KML parser, lossless tree    │
│  index/      SQLite schema, writer thread, migrations                │
│  spatial/    R*Tree queries, geodesic math, clipping, measurement    │
│  basemap/    tile proxy protocol, disk cache, attribution            │
│  geocode/    Nominatim-compliant client, rate limiter, cache         │
│  export/     xlsx, csv, kmz, pdf writers + fidelity report            │
│  jobs/       cancellable background work, progress, staging          │
└───────────────────────────┬──────────────────────────────────────────┘
                            │
┌───────────────────────────▼──────────────────────────────────────────┐
│ Local storage root (configurable, default %APPDATA%\GeoPoint)        │
│   library.db (SQLite, WAL)                                           │
│   originals/<sha256>.kmz        ← immutable, verified on read        │
│   datasets/<id>/resources/...   ← extracted, sanitized               │
│   selections/ exports/ logs/ backups/ cache/tiles/                   │
└──────────────────────────────────────────────────────────────────────┘
```

Single process is deliberate for v1: one place for cancellation, progress and crash reporting, and
no IPC protocol to design between two of our own binaries. See §12 for the worker-process escape
hatch if import crashes prove to threaten the UI.

---

## 4. The preservation architecture

### 4.1 Layer A — the archive layer (absolute truth)

On import, the source file is copied into the store and never touched again:

1. Stream the source file, computing SHA-256 as it is read, into `originals/<sha256>.kmz.part`.
2. `fsync`, then atomically rename to `originals/<sha256>.kmz`.
3. Mark it read-only. All later reads re-verify the hash (cheap enough at import, and on demand from
   Settings → "Verify library integrity").

Consequences:

* Identical files deduplicate automatically; the same 400 MB archive imported twice costs one copy.
* The archive survives every future parser change. If a later version of GeoPoint learns to read
  something v1 missed, it re-indexes from the same untouched bytes — no data has to be re-supplied
  by the user.
* "Re-import" of a damaged or partial dataset is always possible, because the input is intact.

The original path, size, mtime, hash and import timestamp are recorded in `dataset`, so the user can
always tell which file on disk a dataset came from.

### 4.2 Layer B — the structural layer (lossless element tree)

A single streaming pass over the KML content builds a **node tree of every element in the document**,
not just the ones we understand. `node` rows carry the element's qualified name, namespace URI,
attributes, text value, depth, sibling order, parent link, and its offset/length in the decoded XML.
Elements the app does not model are stored exactly like the ones it does, flagged `decoded = 0`, and
reported to the user in an "Unindexed content" panel. They are never dropped.

Two deliberate refinements keep this affordable at 500 MB:

* **Coordinates are not exploded into rows.** The raw `<coordinates>` text is stored once as a
  (optionally zstd-compressed) BLOB attached to its parent geometry node, and parsed streaming into
  binary geometry for the index. Storing one row per coordinate tuple would multiply the database by
  an order of magnitude for no benefit.
* **Raw XML slices, not re-serialised XML, are the export source.** Because the parser records byte
  offsets into the decoded document (a memory-mapped or chunked decoded stream), exporting a feature
  can copy its original markup verbatim — original attribute order, namespace prefixes, CDATA
  descriptions, and any vendor extensions preserved bit-for-bit.

### 4.3 Layer C — the index layer (derived, rebuildable)

Normalized tables for querying (`feature`, `geometry`, `attribute`, `folder`, spatial index). This is
the only layer the map, search and export UI read. Everything here is a function of Layers A and B:

```
delete dataset index → rebuild from original + parser → byte-identical query results
```

That property is a test in Phase 2, not an aspiration.

### 4.4 What "preserved" means, element by element

| KML content | Stored in | Queryable | Round-trips on KMZ export |
|---|---|---|---|
| `<Document>` / `<Folder>` nesting, names, descriptions, `open`, `visibility` | `folder` + `node` | yes (folder tree, path strings) | yes, original structure |
| `<Placemark>` `id`, `targetId` | `feature.source_id` + `node` | yes | yes |
| `name`, `description` (incl. CDATA/HTML), `address`, `phoneNumber`, `Snippet` | `feature` + `node` | yes (full-text) | yes, verbatim |
| `styleUrl`, inline `<Style>`, `<StyleMap>`, icon hrefs, colours, `hotSpot` | `node` (+ `style` table for UI swatches) | style name/colour only | yes, verbatim |
| `<ExtendedData><Data>/<value>`, `<SchemaData><SimpleData>`, `<Schema>` definitions | `attribute` + `node` | yes (filter/sort/column) | yes, with `<Schema>` rebuilt |
| `<TimeStamp>`, `<TimeSpan>`, `gx:*` time | `feature.time_start/end` + `node` | yes (range filter) | yes |
| `<Point>`, `<LineString>`, `<LinearRing>`, `<Polygon>` (+ `innerBoundaryIs`), `<MultiGeometry>` | `geometry` WKB + `node` raw | yes (spatial index) | yes |
| `altitude`, `altitudeMode`, `extrude`, `tessellate`, `coordinates` precision | `node` raw slice | altitude yes | yes, original precision |
| `gx:Track`, `gx:MultiTrack`, `gx:coord`, `gx:angles` | `node` + `feature` (as line) | as geometry only | yes, verbatim |
| `<NetworkLink>`, `<Region>`, `<LookAt>`, `<Camera>`, `<GroundOverlay>`, `<ScreenOverlay>`, `<PhotoOverlay>`, `<Model>` | `node`, `decoded = 0` where unmodelled | no | yes, verbatim |
| `<gx:Tour>` / `<gx:Playlist>` | `node` | no | yes, verbatim |
| Unknown elements, foreign namespaces, vendor extensions | `node` | no | yes, verbatim |
| Embedded images/icons/`.dae` in the KMZ | `resource` + file in `datasets/<id>/resources/` | referenced by href resolution | yes, copied |
| Anything at all that the parser fails on | `undecoded` row with byte range + reason | reported in UI | from raw archive |

The last row is the safety net: **the raw archive is the floor**. Even a total parser failure on an
element loses nothing permanent, because the bytes are indexed by offset and the original is intact.

### 4.5 Fidelity reporting

Every import produces a machine-generated `import_report` stored with the dataset and shown in the
KMZ Library:

* counts by geometry type, placemarks, folders, attributes, resources, time-enabled features
* every distinct unmodelled element name with occurrence count and a sample byte range
* parser warnings (invalid coordinates, non-finite values, encoding substitutions, duplicate ids)
* encoding detected, coordinate precision statistics, bounds of the dataset
* explicit statement of which features are **not** searchable and why

Every export produces a parallel `export_report` listing what that format could not represent
(see §10). GeoPoint never silently drops geographic information, and never claims more fidelity
than the file it wrote.

---

## 5. Data model (SQLite, provisional until Phase 2 sign-off)

```sql
-- Layer A
CREATE TABLE dataset (
  id            INTEGER PRIMARY KEY,
  name          TEXT NOT NULL,
  archive_sha256 TEXT NOT NULL UNIQUE,
  archive_bytes INTEGER NOT NULL,
  source_path   TEXT,
  source_mtime  INTEGER,
  imported_at   INTEGER NOT NULL,
  kml_encoding  TEXT,
  status        TEXT NOT NULL,        -- importing|ready|failed|upgrading
  schema_version INTEGER NOT NULL
);

-- Layer B
CREATE TABLE node (
  id          INTEGER PRIMARY KEY,
  dataset_id  INTEGER NOT NULL REFERENCES dataset(id) ON DELETE CASCADE,
  parent_id   INTEGER REFERENCES node(id),
  ordinal     INTEGER NOT NULL,
  depth       INTEGER NOT NULL,
  qname       TEXT NOT NULL,          -- e.g. "gx:Track"
  namespace   TEXT,
  local_name  TEXT NOT NULL,
  attributes  TEXT,                   -- JSON object, order preserved
  text_value  TEXT,                   -- trimmed character data only
  xml_offset  INTEGER NOT NULL,
  xml_length  INTEGER NOT NULL,
  decoded     INTEGER NOT NULL DEFAULT 1,
  payload     BLOB                    -- large raw text, e.g. <coordinates>
);
CREATE INDEX node_parent ON node(dataset_id, parent_id, ordinal);
CREATE INDEX node_qname  ON node(dataset_id, qname);

> **Implemented schema is v3 and differs from the sketch above.** Streaming ingest
> writes straight from the KML, so there is no `node` table; a feature's lossless
> representation is its stored `raw_xml`. Real tables: `dataset`, `folder`,
> `feature`, `geometry`, `attribute`, `style`, `feature_bbox` (R*Tree), plus
> `folder_item(folder_id, position, xml)` for folder metadata and
> `document_item(dataset_id, position, xml)` for overlays, NetworkLinks and other
> document-level elements. `folder.position` and `feature.position` carry each
> child's offset in its container, which is what restores sibling order on export
> (ADR-023).

-- Layer C
CREATE TABLE folder (
  id INTEGER PRIMARY KEY,
  dataset_id INTEGER NOT NULL,
  parent_id INTEGER,
  name TEXT,
  description TEXT,
  path TEXT NOT NULL,                 -- "Layer A / Sub / Deep"
  node_id INTEGER,
  feature_count INTEGER
);

CREATE TABLE feature (
  id INTEGER PRIMARY KEY,
  dataset_id INTEGER NOT NULL,
  folder_id INTEGER,
  node_id INTEGER NOT NULL,
  source_id TEXT,
  name TEXT,
  description TEXT,
  address TEXT,
  geometry_type TEXT NOT NULL,        -- point|line|polygon|multipoint|...
  min_lon REAL, min_lat REAL, max_lon REAL, max_lat REAL,
  centroid_lon REAL, centroid_lat REAL,
  point_count INTEGER,
  time_start INTEGER, time_end INTEGER,
  style_ref TEXT
);
CREATE INDEX feature_dataset ON feature(dataset_id, id);
CREATE INDEX feature_name ON feature(dataset_id, name);

CREATE TABLE geometry (
  feature_id INTEGER NOT NULL REFERENCES feature(id) ON DELETE CASCADE,
  part INTEGER NOT NULL,
  role TEXT NOT NULL,                 -- outer|inner|line|point
  srid INTEGER NOT NULL DEFAULT 4326,
  wkb BLOB NOT NULL,
  PRIMARY KEY (feature_id, part, role)
);

CREATE TABLE geometry_lod (           -- pre-simplified copies for low zooms
  feature_id INTEGER NOT NULL,
  level INTEGER NOT NULL,             -- 0=full 1..4 = increasing tolerance
  wkb BLOB NOT NULL,
  PRIMARY KEY (feature_id, level)
);

CREATE TABLE attribute (
  feature_id INTEGER NOT NULL REFERENCES feature(id) ON DELETE CASCADE,
  key TEXT NOT NULL,
  value_text TEXT,
  value_num REAL,
  display_name TEXT,
  PRIMARY KEY (feature_id, key)
);
CREATE INDEX attribute_key ON attribute(key, value_text);

CREATE VIRTUAL TABLE feature_bbox USING rtree(
  id, min_lon, max_lon, min_lat, max_lat
);                                     -- id = feature.id

CREATE TABLE resource (               -- extracted KMZ entries
  dataset_id INTEGER NOT NULL,
  entry_path TEXT NOT NULL,
  stored_path TEXT NOT NULL,
  mime TEXT, bytes INTEGER, crc32 INTEGER, sha256 TEXT,
  referenced_by INTEGER,              -- node.id of the href, if resolvable
  PRIMARY KEY (dataset_id, entry_path)
);

CREATE TABLE undecoded (
  dataset_id INTEGER NOT NULL,
  node_id INTEGER,
  qname TEXT,
  reason TEXT NOT NULL,
  xml_offset INTEGER, xml_length INTEGER
);

-- saved searches, jobs, logs
CREATE TABLE selection (
  id INTEGER PRIMARY KEY, name TEXT NOT NULL,
  kind TEXT NOT NULL,                 -- circle|polygon
  center_lon REAL, center_lat REAL, radius_m REAL,
  polygon_wkb BLOB, created_at INTEGER, updated_at INTEGER
);
CREATE TABLE import_checkpoint (
  dataset_id INTEGER PRIMARY KEY,
  byte_offset INTEGER NOT NULL,
  nodes_written INTEGER NOT NULL
);
```

Design notes:

* WAL journal mode, `synchronous=NORMAL`, `busy_timeout=5000`, single writer thread, separate reader
  connections. WAL keeps map queries responsive during a long import of another dataset.
* `library.db` is one file for all datasets. Datasets are addressable together (cross-dataset search
  is a first-class requirement), and `dataset_id` on every row makes isolation trivial.
* **Why not a GeoPackage for the internal store:** GeoPackage is an OGC *feature* container with
  mandatory table/geometry-type rules. The lossless node tree, raw slices and export provenance do
  not fit those rules, and the pure-Rust `geopackage` crate is explicitly a research preview
  (v0.14, MSRV 1.95, "should NOT be used for critical data"). SQLite with R\*Tree gives the same
  spatial indexing with full freedom. GeoPackage remains a **possible future export format**, where
  its constraints are a benefit rather than a cage. (ADR-005)

---

## 6. Import pipeline

Runs on a dedicated OS thread, reports progress through Tauri events, and is cancellable at any
stage. Cancellation discards staging tables and the checkpoint; the archive copy is removed if it
was created by this import and is unreferenced.

| Stage | Work | Cancellable | Failure mode |
|---|---|---|---|
| 0. Probe | sniff ZIP vs raw KML, size, entry count | instant | unsupported/corrupt → clear error, nothing written |
| 1. Acquire | stream copy + SHA-256 into `originals/` | yes | disk full → clean rollback |
| 2. Inspect archive | read central directory; validate names, sizes, ratios, encryption, symlinks; count entries | yes | reject with a specific reason, original retained |
| 3. Extract resources | write referenced entries into `datasets/<id>/resources/`, sanitized, with size/ratio caps | yes | skip entry, record in `undecoded`, continue |
| 4. Structure pass | streaming quick-xml over KML: build `node` rows, `feature`, `folder`, `attribute`; copy raw slices | yes | per-element error isolation; document continues |
| 5. Geometry pass | parse `coordinates`/`gx:coord` into WKB, compute bbox/centroid, insert R\*Tree | yes | invalid geometry dropped from index but **retained in the node tree** |
| 6. LOD build | Douglas–Peucker simplification at 4 tolerances | yes | recomputed lazily later if cancelled |
| 7. Verify & publish | row counts, hash re-check, `import_report`, status → ready | — | any mismatch → `failed`, index dropped, archive kept |

Staging strategy: rows are written into the live tables tagged with a dataset in `importing` state,
which all queries exclude; publish is a single `UPDATE dataset SET status='ready'` inside a
transaction. No table copies, no downtime for other datasets.

**Separate detection of KML vs KMZ:** a `.kmz` is a ZIP whose first `.kml` entry (normally
`doc.kml`) is the document; other entries are resources. A raw `.kml` is accepted too, with Layer A
storing the file itself. Multi-KML archives (rare but legal) index every `.kml` entry and record the
hierarchy, so nothing is skipped.

**Encoding:** KML is XML and may be UTF-8 (usual), UTF-16, ISO-8859-1 or Windows-1252. The parser
detects BOM/XML declaration, converts once into a UTF-8 working representation, and records the
original encoding so exports can reproduce it. Unsupported encodings are a hard, explained error
rather than mojibake.

---

## 7. Geometry, spatial search and measurement

### 7.1 Coordinates in and out

KML is EPSG:4326 by specification, with coordinates written as `lon,lat[,alt]` — longitude first.
This is the single most common source of silent sign errors, so the parser and every IPC boundary
carry explicit `lon`/`lat` field names, and a fixture asserts the order.

KML has no other CRS, so **no reprojection is needed for import, search, mapping or export in v1**.
PROJ is not required (ADR-007). Datasets carrying unusual coordinates (e.g. out-of-range values from
broken exporters) are flagged, never silently normalised.

### 7.2 Radius search

1. Build a query bbox from the centre and radius: Δlat = r / R, Δlon = r / (R·cos φ), with a
   safety margin and longitude clamped/split at the antimeridian.
2. `feature_bbox` R\*Tree range query → candidate set (typically 1–2 orders of magnitude smaller).
3. Exact refinement: **geodesic** (Karney inverse, `geo` crate) distance from centre to
   * point features: the point itself;
   * line/polygon features: the minimum distance to any segment, with early exit once a segment is
     known to pass within r.
4. Containment of the centre inside a polygon also counts as intersecting (a small radius inside a
   large parcel must match).

`distance_m` = that geodesic minimum. It is **straight-line** distance on the WGS84 ellipsoid. Road
distance is *not* provided: it needs a routing engine (OSRM/Valhalla) or a paid service, and the
requirement to avoid paid services rules the latter out. The UI labels the column
"Distance (straight-line)" and the docs say so plainly. A local OSRM profile remains a possible
future addition behind the same interface.

### 7.3 Polygon search

* Validate and, if needed, repair the drawn polygon (`geo` validation; self-intersections rejected
  with a clear message rather than undefined results).
* Candidate stage: polygon bbox in the R\*Tree.
* Refinement: segment-intersection tests between the boundary and each candidate feature, in a local
  projection (below), plus a scale-factor margin so a feature cannot slip through due to projection
  error.
* Containment: a feature whose bbox is fully inside is inside; otherwise ray-cast on one vertex and
  edge-crossing count.

### 7.4 Local projection for planar predicates and clipping

`geo`'s boolean operations and predicates are planar. For any selection, both the boundary and the
candidate features are projected into a **Lambert Azimuthal Equal-Area** projection centred on the
selection, perform the work, then inverse-project the result back to lon/lat. Rationale:

* AEQD preserves distance from the centre (good for radius work), LAEA preserves area (required when
  we report area inside the boundary). We use LAEA for area computations and AEQD for distance
  checks, and document that distinction.
* Inverse-projecting the clipped result and computing the **geodesic area** (Karney, `geo`'s
  `GeodesicArea`) gives an ellipsoidal number, not a projected-planar one.
* Above roughly 500 km of extent the planar approximation in either projection degrades; GeoPoint
  detects that and reports the area with an explicit accuracy caveat rather than pretending.

### 7.5 The "entire original geometry" default

The requirement is explicit: a polygon that partially intersects the radius must come back **whole**
by default. Implementation:

* Search returns the original feature (all vertices, all parts) plus a classification —
  `inside`, `crosses`, `touches` — and, on request, a separately stored `portion_inside`.
* "Calculate area inside boundary" is an opt-in toggle that writes the clipped geometry to a
  transient result set; the default view never mutates or truncates the source geometry.
* Both variants are exportable, and the export report states which one it wrote.

### 7.6 Measurements

| Measurement | Method | Unit handling |
|---|---|---|
| Distance between two GPS points | Karney geodesic inverse on WGS84 | mi, ft, km, m, nautical mi |
| Centre → feature distance | geodesic minimum distance to geometry (§7.2) | same |
| Line length | geodesic length per segment, summed | same |
| Polygon area | geodesic area (Karney 2013) | acres, sq mi, ha, m², ft² |
| Perimeter | geodesic boundary length | same |
| Total selected area | sum of geodesic areas, with overlap double-counting flagged | same |
| Area inside selection | clip → inverse project → geodesic area | same |

Overlapping polygons make "total acreage" ambiguous. GeoPoint reports both the naive sum and, when
requested, the union area (dissolved), and labels them "sum" and "union". Rounding is display-only;
all arithmetic is f64, and the report records the method used.

---

## 8. Map architecture

The hard constraint is the one in the brief: **do not load a large dataset into browser memory.**

* The map never receives a dataset. It receives **viewport answers**. A Tauri command
  `query_viewport(dataset_ids, bbox, zoom, filters, cursor, limit)` returns GeoJSON built in Rust
  from WKB, choosing a geometry LOD by zoom, limited to a bounded feature count and payload size.
* Zoomed out, the client requests a **density grid** (a precomputed count raster per zoom bucket)
  instead of geometry, and shows scaled circles. Crossing a threshold prompts "zoom in to see
  features", which is honest about what the data can display rather than hanging.
* Sources are replaced on debounced `moveend`, keeping 3–5 MapLibre layers total (points, lines,
  polygon fills, outlines, highlight). No per-feature layers, no data-driven style expressions over
  huge arrays.
* Hits are resolved by `promoteId` against `feature.id`, so a click can request the full record
  (including its raw XML slice) for the inspector panel.
* Selection highlight is a separate layer fed by ids only.
* Basemap: raster XYZ through a custom MapLibre protocol handled in Rust (§9), so attribution is
  honoured and the tile cache is under our control.

**Implemented so far:** a bounded slice of this section. `map_shapes` returns points, lines and
polygons (outer ring + holes) whose bbox meets the viewport, converted to GeoJSON in Rust, with limits
chosen from the zoom (`lod_for_zoom`: 200/32 far out to 2 500/240 close in) and a `matched` count so the
UI can say "showing 600 of 12 431 in view" instead of showing a fraction silently. The basemap is still
direct OSM raster tiles in the web view: no density grid, no `geopoint://` tile cache, no incremental
paging past the cap, and no geometry filtering beyond the bbox. `gx:Track` placemarks are indexed as line parts, so they are
drawn, measured and selected like any other line; A `Model` placemark is located from its
`<Model><Location>` and indexed as a one-point path (a model without a `Location` has no location and
is reported). A `GroundOverlay` is a feature whose geometry is its `LatLonBox`/`LatLonQuad` footprint:
all of its rings are outer, a box that wraps the antimeridian splits into two, and rotation is applied
about the box centre. Screen and photo overlays remain unmodelled document items.

**Browser demo mode.** When the front end runs outside the Tauri shell there is no index and no core,
so `src/demo.ts` answers the same four read commands (`list_datasets`, `map_shapes`, `preview_area`,
`search_features`) from a small in-memory dataset with identical DTOs. Its selection test mirrors `search.rs` — exact
segment/ring intersection, circle-to-segment distance and area-inside-polygon containment, with the
bbox used only as a prefilter — so the demo does not teach a different rule than the app. It exists so
the map, selection preview and search can be exercised without a Windows build; it is not a second data
path for the product, and import/export remain unavailable there. Narrow windows (< 760 px) stack the map above the
controls rather than squeezing it beside a fixed-width panel.

Progressive-loading budget (targets, to be measured): ≤ 8 000 features or ≤ 12 MB per response,
p95 command latency ≤ 150 ms on a prepared index, and "no visible stall" while an import runs in the
background of a different dataset.

---

## 9. Basemaps and geocoding — what is actually free

This is where a naive plan breaks a "no paid services" rule. Findings:

* **Esri World Imagery is not free for this purpose.** Esri's own documentation and support answers
  state the service requires an ArcGIS Online/Enterprise licence, is not for commercial use, and is
  not intended for tile export. Wiring `services.arcgisonline.com` into a product as the satellite
  layer would be an unlicensed use, so GeoPoint will not ship it.
* **OSM standard tiles** are usable interactively under the Tile Usage Policy, but *offline use and
  bulk pre-fetching are prohibited*, a unique identifying User-Agent is required, and the service is
  best-effort with no SLA. A viewport-driven, cached, attributed client is compliant; a
  "download this area for offline" button is not.
* **Sentinel-2 (Copernicus)** imagery is genuinely open and may be used commercially; **EOxCloudless**
  annual mosaics are CC-BY-NC-SA for recent years (fine for personal use, not redistributable as part
  of a product's default styling).
* **Photon** (komoot) is fair-use without a key; **Nominatim** allows ≤1 req/s, requires a real
  User-Agent, forbids autocomplete and requires caching, and its results are ODbL (share-alike).

Therefore the design is: **ship no imagery, ship a switchable basemap registry.**

| Layer | Default | Notes |
|---|---|---|
| Street | OSM raster via the Rust tile proxy, with attribution overlay | compliant UA, no pre-fetch, disk cache honouring headers (≥7-day TTL fallback) |
| Satellite | none by default; user configures a tile URL (their own provider account) or a local archive | keeps GeoPoint free of licensing violations |
| Offline | user-supplied MBTiles/PMTiles file | genuinely local, no network |
| Geocoding | Nominatim, one deliberate search per user action, results cached in SQLite | no search-as-you-type, ODbL attribution shown |

Tile access goes through a Rust protocol handler (`geopoint://tile?z=&x=&y=&source=`) rather than
letting the WebView request third-party URLs directly. That is what makes the required User-Agent
possible at all, keeps a token out of the front end, enforces the no-bulk rule, and lets the tile
cache live under the app's data directory. The WebView's CSP stays locked to `self` +
`geopoint:`; only the Rust side is allowed to make outbound HTTP, and only to allow-listed hosts.

---

## 10. Export architecture and fidelity

All exports are produced **from the index plus raw slices**, in a cancellable job, and each carries a
report of what it could not represent.

| Format | Implementation | Preserves | Known limits (reported, not hidden) |
|---|---|---|---|
| CSV | own writer (streamed) | selected attributes, one row per feature, WKT geometry, lon/lat, folder path, dataset, measurements | no styles, no nesting, no embedded images, no time spans beyond two columns |
| XLSX | `rust_xlsxwriter` (MIT/Apache-2.0) | multiple sheets: features, attributes, folders, selection metadata, import/export report; typed cells; frozen headers; autofilter | no geometry beyond WKT text; no inline images unless explicitly added |
| KMZ (subset, primary) | own writer: assemble `doc.kml` from raw slices, pruned folder tree, style/schema closure, original resources (§10.1, `KMZ_SUBSET_EXPORT.md`) | original markup, styles, `ExtendedData`/`Schema`, folder nesting, ids, times, coordinate precision, embedded icons, working relative hrefs | non-portable constructs (NetworkLink, `file:///`) are dropped or flagged in the report; clipped mode changes geometry by design |
| PDF | `printpdf` (MIT) — report layout rendered in Rust | summary, selection parameters, measurement tables, feature list, map snapshot, full fidelity report | no interactive map, page-count limits for enormous selections (chunked with a stated truncation) |

Two modes exist for every format: **selection only** (what the user found) and **preserve structure**
(re-create the folder tree around the selected features). Both are explicit in the UI.

### 10.1 Subset KMZ export — the primary output

Full specification: `KMZ_SUBSET_EXPORT.md`. The architectural points that matter here:

* **Input is a result set, not a query.** The writer consumes an immutable set of feature ids plus
  options, so an export always matches what the user saw and never re-runs a spatial query.
* **Assembly is a pruned projection of the node tree.** Ancestors of selected features are retained,
  non-container children of retained folders are kept, and every retained element is emitted from its
  raw byte slice. Only href targets and clipped geometry are spliced; nothing is re-serialised.
* **Closure over styles, schemas and resources.** `styleUrl`/`schemaUrl` references are resolved
  transitively; `<Schema>` is re-emitted at document level; every referenced resource is copied.
* **Namespace closure.** Prefixes declared on pruned ancestors are re-declared on the output root.
  Skipping this is the classic way to produce well-formed KML that no geobrowser can render.
* **Path-preserving resources.** Keeping original archive-relative paths (`files/icon.png`) means the
  relative links inside `<description>` balloon HTML keep working — Google Earth resolves those
  against `doc.kml` too, and they cannot be safely re-serialised.
* **Container conformance.** Exactly one `.kml`, written as the first zip entry, because Google Earth
  takes the first `.kml` entry and ignores the rest; Deflate or Stored only; no absolute paths.
* **Whole geometry by default.** A feature crossing the boundary is exported complete, with its
  original coordinate text. Clipping is an opt-in export mode that never touches stored data.
* **Self-validation.** Every export is re-imported through the real import pipeline into a throwaway
  dataset and structurally diffed against the source; results are classified as preserved,
  intentionally changed, dropped, degraded or unverified.
* **The original is provably untouched.** Read-only access to `originals/<sha256>.kmz`, hash asserted
  before and after the job.

---

## 11. Security model — imported KMZ files are untrusted

| Threat | Control |
|---|---|
| ZIP bomb (size) | per-entry uncompressed cap, total-uncompressed cap, compression-ratio cap with a small-file grace window, enforced on **actual decompressed bytes** read, not on declared sizes |
| ZIP bomb (count / depth) | entry-count cap, nesting rejected (no recursive archive extraction), path-depth cap |
| ZIP slip / path traversal | never join an entry name to a path; use `enclosed_name` semantics, reject absolute/`..`/drive-letter/UNC names, then re-verify the canonical destination is inside the dataset root |
| Symlink / hardlink / device entries | rejected outright |
| Encrypted archives | rejected with a clear message (no password handling) |
| XXE / billion laughs | DTD is rejected before parsing; no external entity resolution, no network, no file access; entity expansion bounded |
| Huge text nodes / attribute floods | per-node size caps; oversized values spill to `payload` BLOBs and are flagged |
| Malicious KML descriptions (HTML/JS) | descriptions rendered as sanitised text or sandboxed HTML with no script, no remote images by default; strict CSP |
| Remote `NetworkLink`/`href` fetching | outbound network is Rust-only and allow-listed; KML never triggers a fetch automatically |
| Local-file `href` (`file:///…`) | never dereferenced; recorded as an unresolvable reference |
| Malformed geometry (NaN, inf, out-of-range, millions of points) | validated; invalid features excluded from the index but kept in the node tree and reported |
| SQL injection | parameterised statements only; identifiers are compile-time constants |
| Export path traversal | filenames derived from sanitised dataset/selection names; write confined to the export directory |
| Resource exhaustion | cancellable jobs, memory ceilings, explicit "import refused: exceeds limit" with the limit shown and configurable |
| Telemetry / cloud | none. No analytics, no auto-update phone-home, no accounts |

---

## 12. Concurrency and job control

* Import/export jobs run on dedicated threads with a `CancellationToken` (atomic flag checked between
  elements and between batch commits), owned by a job registry with id, phase, counts, ETA and
  warning list.
* Progress events are throttled (≈10/s) so the UI thread is never flooded.
* Exactly one SQLite writer thread; N reader connections. WAL means a map query during import is not
  blocked by the writer.
* Batch commits every ~10 000 rows keep the WAL bounded and make cancellation cheap.

**Escape hatch:** if Phase 2 stress tests show that a pathological file can OOM or abort the process,
the whole `ingest` module moves behind a worker process (`geopoint-worker.exe`, launched by the
app) with hard-kill cancellation. The module boundaries are drawn so this is a packaging change, not
a rewrite.

---

## 13. Storage layout

```
%APPDATA%\GeoPoint\                (relocatable in Settings; validated writable at startup)
  config.json                      settings, basemap registry, limits, locale, units
  library.db                       SQLite (WAL) — index layer
  originals\<sha256>.kmz           immutable archives (read-only, hash-verified)
  datasets\<id>\
    meta.json                      source name, hash, counts, report summary
    resources\...                  extracted entries, sanitized paths
  selections\                      exported/imported selection definitions (JSON + WKB)
  exports\                         user exports with sidecar reports
  logs\                            rotating, opt-in verbose
  backups\                         manual + pre-migration snapshots
  cache\tiles\                     basemap tile cache (safe to delete)
  tmp\                             staging; wiped at startup
```

Backup = `VACUUM INTO` a snapshot database + a manifest of archive hashes + the config, packed as a
`.geopointbackup` file. Restore validates the manifest before touching anything, refuses to overwrite
a newer library without confirmation, and keeps a pre-restore snapshot. Because `originals/` dominates
size, backups default to "database + manifest" with the archives by reference, and the UI states
exactly what a backup does and does not contain.

---

## 14. Packaging and release

* **Tauri 2.12.x**, bundled as **NSIS `-setup.exe`** (`currentUser` install, no admin prompt) with an
  MSI/WiX build as a secondary artefact from CI later.
* **WebView2:** `embedBootstrapper` (~1.8 MB). On Windows 10 1803+ and Windows 11 the runtime is
  already present, so no network is normally needed. A fully offline installer would need
  `offlineInstaller` (+~127 MB) — documented as an option, not the default.
* **Bundled runtime DLLs:** aim for none. `bundleVCRuntime` is enabled if any dependency turns out not
  to statically link the CRT, so users never need the VC++ redistributable.
* **No GDAL in v1** → no `GDAL_DATA`, no `proj.db`, no plugin directory, no PATH edits, no 200+ MB of
  DLLs, and nothing to get wrong on a user's machine. See ADR-002 for what this costs and how it can
  be added later as an optional sidecar.
* **Expected installer size:** ~8–15 MB (to be measured in Phase 7). Data lives outside the install
  directory, so upgrades never touch user data.
* **Code signing:** currently unsigned, which means a SmartScreen warning on first run and, on
  Windows 11 with Smart App Control enabled, a possible block. Since this is a personal build,
  Phase 7 documents the "Run anyway" path instead of buying a certificate; if the app is ever shared,
  an OV certificate becomes a prerequisite, not an afterthought.
* **Upgrade testing:** install over previous version, data directory untouched, schema migration
  runs once with a pre-migration backup, downgrade refused rather than corrupting.

---

## 15. Risks

| # | Risk | Severity | Mitigation / decision |
|---|---|---|---|
| R1 | A 500 MB KMZ may hold hundreds of millions of coordinates; import could take many minutes and consume several GB | **High** | bounded-memory streaming; measured budgets in Phase 2; "preservation-first, index-later" mode; explicit progress and cancellation; no promise of instant import |
| R2 | Lossless node tree grows large | Medium | coordinates as blobs not rows; optional zstd payload compression; per-dataset size reported; index is disposable |
| R3 | MapLibre struggles with very dense geometry | Medium | viewport queries, LOD copies, density grid at low zoom, hard response caps (§8) |
| R4 | Windows build/packaging unverified in this environment | **High** | Phase 1 begins on a Windows machine; nothing in the architecture depends on unverified native deps |
| R5 | Geocoding depends on a donated public service | Medium | single-shot queries + cache; provider is a config value; failure degrades to coordinates, never blocks search |
| R6 | Satellite imagery licensing | Medium | no imagery shipped; user-configured source or local tiles (§9) |
| R7 | No GDAL means other formats (SHP, GeoJSON, GPKG) cannot be imported in v1 | Medium | explicit v1 scope; optional GDAL sidecar designed but deferred (ADR-014) |
| R8 | Unusual KML dialects (`gx:` extensions, odd namespaces, broken encodings) | Medium | lossless tree guarantees retention; unmodelled elements are reported, not dropped; torture fixtures in Phase 2 |
| R9 | Antimeridian / polar selections | Low | explicit handling and documented limitation; refused rather than silently wrong |
| R10 | Unsigned installer blocked by Smart App Control | Low (personal use) | documented; signing path known |
| R11 | SQLite schema changes across versions | Low | versioned migrations, pre-migration backup, refuse downgrade |
| R12 | A KML subset can be valid to us and still render poorly in Google Earth | Medium | container rules verified against Google's KMZ guidance; manual Google Earth Pro checklist in `KMZ_SUBSET_EXPORT.md` §11, recorded per release; no claim of compatibility without it |

---

## 16. Explicit non-goals for v1

Editing KML geometry; raster/imagery analysis; raster import; routing/road distance; multi-user or
sync; any cloud service; a plugin API; Mac/Linux packaging (the stack would allow it, but it is not
tested or promised); WMS/WFS clients beyond user-supplied tile URLs; KML `<Model>` rendering.

---

## 17. Related documents

* `TECHNICAL_DECISIONS.md` — every significant choice, its alternatives and its consequences.
* `DEVELOPMENT_PLAN.md` — phase-by-phase deliverables, acceptance criteria and test strategy.
* `KMZ_SUBSET_EXPORT.md` — specification for creating a new standalone KMZ from a geographic
  selection: container rules, assembly algorithm, resource closure, clipping, validation and tests.
