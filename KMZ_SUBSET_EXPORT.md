# GeoPoint — KMZ Subset Export

**Feature class:** primary output path, not a reporting feature.
**Status:** specified, not implemented. Design is Phase 0/1-ready; build lands in Phase 4B (see
`DEVELOPMENT_PLAN.md`), with the document-assembly core proven in Phase 2 because the round-trip
harness needs it.
**Supersedes:** the "KMZ export is Phase 6" assumption in the first draft of the plan.

---

## 1. Why this is a first-class feature

The application's loop is *import → find → take away*. Everything else (map, explorer, measurements)
supports producing a smaller, self-contained KMZ that the user can open in Google Earth, hand to
someone, or archive — with the original data's structure and metadata intact. That makes the KMZ
writer as important as the KMZ reader, and it must meet the same preservation bar.

Two consequences for the architecture, both already reflected in the parent documents:

* The writer is built from the **node tree and raw slices** (lossless layer B), never from the
  normalised feature tables. Rebuilding KML from `name`/`description`/`geometry` columns is exactly
  the lossy round-trip this project exists to avoid.
* It ships **before** the tabular/PDF exports, because the tabular formats cannot carry the thing the
  user actually wants to keep.

---

## 2. User flows

### 2.1 Radius or polygon search → all results

```
Map Explorer / Geographic Search
  → select centre point (map click, GPS entry, or address) and radius, or draw a polygon
  → Run Search                      results highlighted on map, count by dataset and geometry type
  → "Export Selected Area as New KMZ"
      filename:       [ Acme_Warehouse_Search_2026-11-24_1432.kmz        ]  [Browse...]
      contents:       (•) All search results (1 842 features, 2 datasets)
                      ( ) Only the 37 features selected in the results list
      geometry:       [x] Export complete original geometries
                          Features that cross the boundary are exported whole (recommended).
                      [ ] Clip geometries to the search area
      [ ] Include dataset and folder structure   (default: on)
      [ ] Tag clipped features with ExtendedData (default: on, only when clipping)
      [ Cancel ]  [ Export KMZ ]
```

Progress reports phase, feature count, byte count, elapsed time, and a Cancel button. On completion a
summary appears with **Validate exported file** result, counts, and buttons: Open folder · Open in
Google Earth · Save report.

### 2.2 Search → individual features → new KMZ

Same dialog with "Only the selected features" enabled when the results list has a selection. Selection
is an explicit set of feature ids; ancestors (folders) and referenced styles/schemas/resources are
pulled in automatically so each feature remains valid and correctly styled.

### 2.3 Clip mode

Opt-in per export (and a remembered default in Settings). Clipped geometry replaces the original
geometry *for that export only*. Names, descriptions, `ExtendedData`, styles, folders, times and
resources are untouched. Clipped features are tagged so a reader in Google Earth can tell (unless
tagging is disabled).

---

## 3. Requirements traceability

| Requirement (verbatim intent) | Design element | Test |
|---|---|---|
| Contains only selected geographic features | whitelist by feature id + ancestor chain (§5.2) | count and id set equality on 3 fixtures |
| Complete original geometry by default, even partial intersections | raw geometry slice copied verbatim; clip is opt-in (§7.1) | vertex-array equality vs source for crossing features |
| Preserve names, descriptions, ExtendedData, styles, folders, nested folders, resources | node-tree assembly + style/schema closure (§5, §6) | structural diff, 12-level nesting fixture |
| Retain original coordinates and feature information | byte-level slice copy, original precision (§7.1) | coordinate text byte equality |
| Include all resources; works independently of original | resource closure + path-preserving layout (§6) | export copied to an empty folder and re-imported with network disabled |
| Opens correctly in Google Earth | container conformance (§4) + compatibility checklist (§10) | manual GE Pro check, documented |
| Standalone, not a reference to the original dataset | no absolute/local paths; no link back to the archive (§4, §8) | grep for archive paths in output = 0 hits |
| Optional clipping setting | clip mode (§7.2) | geometric assertions on known shapes |
| User chooses filename and save location | native save dialog (§9) | manual + path sanitisation tests |
| Does not modify the original KMZ | read-only archive access + hash assertion (§9.4) | mtime/hash before vs after |
| Validate after export via import, report unsupported info | re-import + structural diff (§10) | self-validation on every export; failure injection |
| Works for radius and polygon selections | single result-set abstraction (§4.1) | both search kinds in the test matrix |
| Individual features and all results | id-set vs result-set modes (§2) | both modes in the test matrix |

---

## 4. Output container

### 4.1 Inputs to the writer

The writer consumes an immutable **result set**: `selection_id`, ordered list of feature ids (or the
rule that produced them), dataset ids, geometry mode (whole/clipped), and options. It never re-runs the
spatial query, so an export always matches what the user saw, even if they change the selection
afterwards.

### 4.2 Archive layout

Verified against Google's KMZ guidance and the LOC format description:

* **`doc.kml` at the archive root, written as the first zip entry.** Google Earth scans for the first
  `.kml` entry and ignores later ones; if several exist, which one wins is unspecified. We therefore
  emit exactly one KML file, first, with a deterministic name.
* **Resources mirror their original archive-relative paths** under `files/` when those paths are safe
  (§6.2). Fallback: flat `files/<sha8>_<sanitized-name>` with href rewriting.
* **ZIP method:** Deflate for `doc.kml` and text resources, Stored for already-compressed media
  (`.jpg`, `.png`, `.zip`, `.kmz`) to avoid wasted CPU. Both are ZIP 2.0 methods and are accepted by
  every geobrowser.
* **No directory entries required**; no absolute paths, no `..`, no leading drive letters, no UNC.
* **Encoding:** UTF-8 document with an XML declaration; non-ASCII entry names are UTF-8 flagged where
  the format allows, and rewritten to ASCII when the name would be ambiguous on Windows.
* **Size ceiling:** 4 GiB of uncompressed content triggers a warning and requires confirmation,
  because ZIP64 output is not universally readable. Exceeding 4 GiB per entry is refused.

### 4.3 Minimal document skeleton

```xml
<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2"
     xmlns:gx="http://www.google.com/kml/ext/2.2"
     xmlns:atom="http://www.w3.org/2005/Atom">
  <Document>
    <name>…</name>
    <description>Exported from GeoPoint on … · N features · selection: …</description>
    <!-- namespace declarations required by copied slices but absent here (§5.4) -->
    <!-- referenced <Style>/<StyleMap>/<Schema> nodes, in source order (§5.3) -->
    <!-- reconstructed <Document>/<Folder> tree containing the selected placemarks (§5.2) -->
  </Document>
</kml>
```

The provenance `description` is the only content GeoPoint adds to the document besides the optional
clip tag; a setting turns it off. No `NetworkLink` back to the source archive is ever written.

---

## 5. Document assembly

### 5.1 Principle

Every retained element is emitted from its **raw byte slice** in the original decoded document, so
attribute order, namespace prefixes, CDATA sections, number formatting and vendor extensions survive.
The writer only *splices* the few bytes it must change (href targets, clipped geometry). It never
re-serialises a node it does not have to.

### 5.2 Which nodes are retained

1. Start from the selected feature ids.
2. Walk up to the root, retaining each ancestor container (`Document`, `Folder`) on the path.
3. For each retained folder, retain **all** of its non-container children (name, description,
   `visibility`, `open`, `Snippet`, `styleUrl`, folder-level `ExtendedData`, `TimePrimitive`, `Region`,
   `LookAt`) — metadata is never stripped just because its parent was pruned.
4. Retain only those child containers that have at least one retained descendant. Empty folders from
   the source are not invented, and empty folders in the source are preserved only if a setting asks
   for exact structural echo (default: off, to avoid empty shells in Google Earth).
5. Emit in original document order, preserving sibling ordering of both folders and placemarks.

Result: the exported tree is a *pruned projection* of the source tree with identical local ordering —
which is what makes it recognisable to the user in Google Earth.

### 5.3 Style and schema closure

Any `styleUrl="#id"` or `schemaUrl="#id"` reference in retained content pulls in the referenced node:

* `<Style id>` and `<StyleMap id>`, resolved transitively (`StyleMap/Pair/styleUrl` → `Style`).
* `<Schema id>` for every `<SchemaData schemaUrl>` emitted, emitted at Document level even if the
  source declared it inside a folder that is not otherwise retained.
* Duplicate ids (invalid KML but present in the wild): first definition wins, the conflict is
  reported.
* A reference that cannot be resolved inside the document is reported as a broken style reference and
  left as-is, so the reader sees the same problem the source had rather than a silently restyled
  feature.

### 5.4 Namespace closure

Raw slices may use prefixes declared on ancestors that are not part of the pruned tree (for example a
vendor prefix declared on the source `<Document>`). Before writing, the writer computes the set of
in-scope `prefix → URI` bindings for every retained slice, subtracts the declarations on the skeleton,
and emits the remainder as `xmlns:…` attributes on the root `<kml>` (or on the nearest reconstructed
wrapper when a prefix is also used in a way that must stay local). Without this step the output would
be well-formed XML with unbound prefixes — the most common failure of naive KML subsetting.

### 5.5 Element-order fidelity

The writer preserves the source's child order inside every copied element. It does **not** reorder
children to satisfy the KML schema, because reordering is mutation. If a source document is
schema-invalid in its element order, the export inherits that, and the validation report says so
(§10.3). This is deliberate: a subsetting tool must not "fix" data silently.

### 5.6 Determinism

Given the same result set and options, two exports are byte-identical except for the provenance
timestamp (and the zip mtime fields, which are pinned to a fixed value unless the user asks for real
timestamps). This makes regression testing possible: a golden hash per fixture.

---

## 6. Resources

### 6.1 Closure

Starting from retained nodes, collect every reference that can point into the archive:

* `<Icon><href>` in `IconStyle`, `Overlay`, `GroundOverlay`, `ScreenOverlay`, `PhotoOverlay`
* `<Link><href>` in `NetworkLink`, `Model`, overlays
* `<gx:SoundCue><href>`, `<gx:Tour>` media references
* `<Model><Link><href>` (`.dae`) and, best effort, the texture files that `.dae` names
* relative URLs inside `<description>` CDATA balloon HTML (`<img src>`, `<a href>`) — required because
  Google Earth resolves these against `doc.kml` as well, and a broken icon in a balloon is still a
  broken export
* `<href>` inside any retained `Style`/`StyleMap`

Each reference is classified (§8) and, when it resolves inside the source archive, its bytes are
copied from `originals/<sha256>.kmz` — never from the dataset's extracted copy, so the export is built
from the verified original.

### 6.2 Path preservation, and why it matters

The default layout **keeps each resource's original archive-relative path** (`files/icon.png` stays
`files/icon.png`). This is not cosmetic: it means hrefs — including relative links buried in
`<description>` HTML that we cannot safely re-serialise — keep working without any text substitution.
Rewriting is limited to the cases where the original path is unusable:

| Case | Action |
|---|---|
| Safe relative path inside the archive | copy unchanged, no href edit |
| Absolute path (`/x/y.png`) or `..` escape | relocate under `files/`, rewrite the href, report |
| Windows-reserved name / illegal characters / case-insensitive collision | relocate with a content-hash prefix, rewrite, report |
| Same path, different bytes (source duplicated entries — invalid zip) | keep first, relocate later duplicates, report |
| Missing entry referenced by the KML | record as unresolvable, leave the href text intact, report |
| `http(s)://` or `data:` URL | leave as-is, report as an external dependency (§8) |
| `file:///` or another absolute local path | leave text, report as non-portable (cannot be made standalone) |

### 6.2a Implementation status (2026-11-24)

Shipped: safe relative paths are copied **without** touching the href; `./`, backslashes, percent
escapes (`my%20space.png`) and inner `..` are normalised to the real entry, the markup is rewritten to
that entry, and the report marks those resources `rewritten`. Paths that escape the archive root and
entries missing from the archive are reported and their hrefs left exactly as written, so nothing ever
points at a file that is not there.

**Not shipped yet, from the table above:** relocation under `files/` for absolute or escaping paths,
content-hash prefixes for illegal or colliding names, duplicate-entry handling, per-file and total
resource size caps, and `sha256`/`bytes` in the export report (they are present but zero). External
`http(s)`/`data:`/`file:` URLs are left as they are, as designed.

### 6.3 Integrity and limits

Every copied resource is hashed; the export report lists `entry path → sha256 → bytes`. Per-file and
total resource caps apply (default 512 MB total, 64 MB per file, both configurable) so a malicious
archive cannot turn an export into a disk-filling operation. Resources over the cap are skipped and
reported, never silently dropped.

---

## 7. Geometry

### 7.1 Default: complete original geometry, byte-for-byte

The `<Placemark>` slice is copied with its geometry text untouched. No re-rounding, no precision loss,
no re-wrapping of `MultiGeometry`, no dropping of altitudes, no normalising of `altitudeMode`/
`extrude`/`tessellate`. A feature that crosses the boundary is exported whole, which is the stated
requirement and also what users mean by "the parcel".

Validation asserts **vertex-array equality** between source and re-imported export, not just equal
vertex counts.

### 7.2 Optional: clip to the search boundary

Enabled by the "Clip geometries to the search area" setting (off by default).

| Aspect | Behaviour |
|---|---|
| Boundary | the exact search circle (geodesic) or polygon, including holes if the polygon has them |
| Method | project to a local LAEA projection centred on the selection, planar intersect, inverse-project (ADR-009) |
| Output | `Polygon`/`MultiPolygon` with `outerBoundaryIs` and clipped `innerBoundaryIs`; holes fully outside are dropped, holes partially inside are clipped |
| Parts | degenerate parts (< 3 distinct vertices, zero area, or < 1 cm) are removed and counted in the report |
| Precision | written with 7 decimal places (≈ 1.1 cm) since interpolated vertices have no original precision to preserve; the report states this |
| Altitude | interpolated linearly along the clipped segment; `altitudeMode` preserved; report states that vertical values are approximated |
| Feature metadata | name, description, `ExtendedData`, `styleUrl`, times, ids preserved unchanged |
| Tagging | when enabled (default), adds `<ExtendedData><Data name="GeoPoint:Clipped"><value>true</value>` plus the boundary description, so a Google Earth reader knows this is not the source geometry |
| Area/length effect | clipped geometry changes area and perimeter; the report lists original vs clipped values per feature when measurements exist |

Clipping is a **different output**, never a mutation of stored data: the dataset's geometry is
untouched and a later whole-geometry export reproduces the original bytes.

---

## 8. Standalone policy for non-portable content

"Standalone" means: the file works on another machine, with no access to the original archive. Some
KML constructs can never satisfy that. Policy per construct:

| Construct | Default action | Reported as |
|---|---|---|
| `<NetworkLink>` | **omit** (it is by definition a pointer to content elsewhere) | dropped, with the link's href and name |
| `<NetworkLink>` whose href points inside the same KMZ | inline the referenced KML if it is in the selection, else omit | inlined / dropped |
| `<GroundOverlay>`/`<ScreenOverlay>`/`<PhotoOverlay>` with local image | retain + copy image | preserved |
| Overlay with remote image | retain, flag | external dependency (needs internet) |
| `<Model>` (`.dae`) | retain + copy `.dae` and discoverable textures | preserved, textures unverified |
| `<gx:Tour>` in a retained folder | retain verbatim | may reference removed features |
| `<Region>`/`<Lod>` | retain verbatim | may hide features depending on view |
| `file:///` href | retain text, cannot resolve | non-portable reference |
| `http(s)` href | retain | external dependency |
| Unknown/vendor element | retain verbatim | recognised as opaque, preserved |

Every row produces a line in the export report. The UI shows "12 items could not be made standalone"
with a details view — no silent loss, and no false claim of completeness.

---

## 9. UX, naming and safety

### 9.1 Dialog

Fields: filename (pre-filled, editable), save location (native dialog, remembered), contents (all
results / selected only, with counts), geometry mode, include structure, tag clipped features,
include provenance description. Validation inline: empty name, illegal characters, existing file
(overwrite confirmation from the native dialog), path outside the export area is allowed because the
user chose it.

### 9.2 Default filename

`<dataset-or-selection>_<mode>_<YYYYMMDD-HHmm>.kmz`, sanitised to Windows rules (no `<>:"/\|?*`,
no trailing dot or space, reserved device names rejected, length capped at 120 characters before the
extension). Extension enforced as `.kmz`; the user may change the base name but not silently produce a
`.kml`.

### 9.3 Atomic write

Write to `<target>.part` in the destination directory, `fsync`, then rename over the target. On cancel,
error, or disk-full the `.part` file is removed and the destination is untouched. A crash can leave a
`.part` file, which Settings → Maintenance can clean; the app never presents a partial KMZ as valid.

### 9.4 The original is read-only

The writer opens `originals/<sha256>.kmz` in read-only mode, verifies its size and stored hash before
the job starts, and asserts them again at the end. The dataset's index is opened through a read-only
connection. The export cannot modify the archive, the database, or another dataset — this is a test,
not a convention.

---

## 10. Post-export validation

The requirement is to validate by reopening through GeoPoint's own import/validation path and report
what could not be preserved. Because the importer is ours, this is a genuine end-to-end check rather
than a format sniff.

### 10.1 Pipeline

1. **Container check** — zip opens, exactly one `.kml`, it is the first entry, no absolute/`..` names,
   no duplicate entries, resource count and hashes match the report.
2. **XML check** — `doc.kml` parses with DTDs rejected; no unbound prefixes; no illegal characters;
   the parser reaches EOF (a truncated write is caught here).
3. **Re-import** — the real import pipeline runs against the export into a **temporary validation
   dataset** in a scratch directory, using the same code path as a user import, including all ZIP and
   XML safety limits.
4. **Structural diff** — per retained feature, compared with the source:
   * id / `name` / `description` (hash) / `address` / `Snippet`
   * folder path (full ancestor chain with names)
   * geometry type, part count, **vertex arrays** (exact when unclipped; within boundary tolerance
     when clipped), bbox, altitude presence
   * attribute multiset (`Data`/`SimpleData` keys and values)
   * resolved style id and its presence in the export
   * time primitives, `altitudeMode`, `extrude`, `tessellate`
   * resource hashes for every referenced href
5. **Classify** and report: `preserved`, `intentionally changed` (clipped geometry, precision),
   `dropped` (NetworkLink), `degraded` (external reference), `unverified` (Model textures, opaque
   vendor elements).
6. **Cleanup** — the temporary dataset and scratch store are deleted; only the report survives, with
   a link to save it beside the KMZ as `<name>.kmz.report.txt`.

A validation failure does not delete the export (the user may still want it) but is shown prominently
with the specific feature and reason.

### 10.2 What validation proves and does not prove

* **Proves:** the file is a valid KMZ container, its XML is well-formed and prefix-complete, and
  GeoPoint's own reader recovers the expected features, structure, attributes, styles and resources.
* **Does not prove:** that Google Earth renders it. That is a separate, manual checklist (§11),
  because no automated check substitutes for a geobrowser. The report says so explicitly rather than
  implying more confidence than we have.

### 10.3 Schema validity

Element-order and type conformance against the KML 2.2 XSD is **not** enforced or reordered (ADR-021
consequence). The report distinguishes "well-formed and recoverable" from "schema-valid", and a
development-time `xmllint --schema` run is added to the fixture suite as a check on our own generated
skeleton only.

---

## 11. Google Earth compatibility checklist (manual, Phase 4B)

Run on Google Earth Pro (desktop, current version) for each release candidate, with the results
recorded in the phase report:

1. KMZ opens by double-click; `doc.kml` found; no "file not found" dialogs.
2. Feature count matches the export report; folder tree matches the reconstructed hierarchy.
3. Nested folders expand, and folder names/descriptions are intact.
4. Custom icons render (no broken-image placeholders).
5. Balloon click shows the original description HTML, including its images.
6. `ExtendedData`/`SchemaData` appear in the balloon's table.
7. A polygon that crossed the boundary is complete, not clipped (whole mode).
8. A clipped export shows clipped geometry and the `GeoPoint:Clipped` tag.
9. Times (`TimeStamp`/`TimeSpan`) appear and the time slider behaves.
10. `gx:Track` features animate/render.
11. No NetworkLink errors or "network link" warnings in the places panel.
12. Export copied to a different machine/folder, opened with the internet disabled for local
    resources — still renders (external `http` references excepted and noted).
13. Google Earth Pro's own "Save place as KMZ" of one exported feature can be re-exported by GeoPoint
    without error (sanity that we accept what GE produces).

---

## 12. Performance and limits

| Case | Target (to be measured) |
|---|---|
| 10 000 features, ~30 MB doc.kml | ≤ 5 s |
| 100 000 features, ~300 MB doc.kml | ≤ 60 s, peak RSS ≤ 512 MB |
| 1 000 resources | ≤ 10 s copy + hash |
| Cancel | stops within 250 ms, `.part` removed |

Implementation constraints: stream `doc.kml` into a temporary file (never build the XML in memory as
one `String`); copy resources with a bounded buffer; hash while copying; one export job at a time per
destination; export runs against a read-only snapshot of the result set.

---

## 13. Test matrix

| Fixture | Assertion |
|---|---|
| Points only, 5 000 features | count, ids, names, coordinates byte-equal |
| 12-level nested folders | folder path strings and order identical; only ancestors of retained features present |
| Mixed geometry (point/line/polygon/multigeometry with holes) | geometry type, part count, vertex arrays equal |
| `ExtendedData` + `SchemaData` + `<Schema>` in a pruned folder | attributes and `<Schema>` re-emitted; balloon data intact |
| Inline `Style`, `StyleMap` pairs, shared styles | style closure complete; ids resolve; no orphan `styleUrl` |
| Icons/resources in `files/` | byte-identical copies; hrefs unchanged; export works after moving |
| Description with relative balloon image | renders after export (path preserved) |
| Description with absolute balloon image | relocated + rewritten, reported |
| `gx:Track`, `TimeStamp`, `TimeSpan` | preserved exactly |
| `NetworkLink` (internal and remote) | omitted, reported, no network access at export |
| `file:///` and `http://` hrefs | retained as text, classified |
| Unknown vendor namespace on an ancestor | prefix declared in output, element preserved |
| Crossing polygon, whole mode | complete geometry, vertex-array equality |
| Crossing polygon, clip mode | clipped area within 0.1% of analytic expectation; original untouched |
| Polygon with hole partially outside | hole clipped correctly; no self-intersection |
| Selected individual features | only those features + ancestors + styles |
| Duplicate feature ids / duplicate style ids | reported, output still well-formed |
| Source with schema-invalid element order | preserved, flagged as inherited |
| 4 GiB+ content | warning + confirmation path |
| Malicious: resource bomb, path traversal entry names | caps enforced, no write outside the destination |
| Cancel mid-export | no `.part`, destination unchanged |
| Original archive hash before/after | unchanged |

Every case runs through the §10 validation and asserts the report categories; a golden structural hash
guards against accidental drift between releases.

---

## 14. Acceptance criteria

1. "Export Selected Area as New KMZ" exists for radius and polygon searches, over one or many datasets.
2. Both "all results" and "selected features" produce exactly the expected feature set.
3. Whole-geometry mode exports complete original geometry with **byte-identical coordinate text**,
   proven by test.
4. Clip mode is opt-in, produces valid clipped geometry, tags it (setting), and never mutates the
   dataset.
5. Names, descriptions, `ExtendedData`, `SchemaData`, styles, folder nesting, times, ids and resources
   survive, proven by the structural diff on every fixture in §13.
6. The output is a standalone KMZ: `doc.kml` first, relative paths only, no reference to the original
   archive, verified in a clean directory with networking off for local resources.
7. Filename and location are user-chosen; the write is atomic; cancelling leaves nothing behind.
8. The original archive is provably unmodified (hash asserted before and after).
9. Every export is re-imported through GeoPoint and a report classifies preserved / changed / dropped
   / degraded / unverified items; failures are surfaced, not swallowed.
10. Google Earth Pro checklist (§11) is executed and recorded for the release candidate, with any
    failure listed as a known limitation.

---

## 15. Open questions for sign-off

1. **Default for "include provenance description"** — on (transparent, slightly noisy) or off (clean
   output)? Recommendation: on for exports that clip, off otherwise.
2. **Empty source folders** — echo them for structural fidelity, or drop them? Recommendation: drop.
3. **`<NetworkLink>` inside the same KMZ** — inline the referenced KML (better fidelity, possible
   duplicate content) or omit with a report? Recommendation: inline when the referenced content is
   already in the selection, otherwise omit.
4. **Clip tagging element name** — `GeoPoint:Clipped` is proposed. Any name collision risk with your
   existing exports?
5. **4 GiB warning** — confirm that requiring a second confirmation is acceptable rather than
   splitting the export automatically.
