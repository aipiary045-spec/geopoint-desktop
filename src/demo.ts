/**
 * Browser demo backend.
 *
 * The desktop app answers every question from the SQLite index the Rust core
 * builds. A plain browser has no core, so this module answers the same
 * questions from a small fictional dataset, using exactly the shapes the Tauri
 * commands return. It is only reachable when `isDesktop` is false, so the demo
 * path never runs inside the packaged app.
 */
import type {
  AreaSpec,
  Dataset,
  ExplorerFacets,
  ExplorerPage,
  ExplorerQuery,
  FeatureCollection,
  FeatureDetail,
  ExportSelection,
  MapView,
  SearchHit,
} from "./api";
import { matchesType } from "./geometry";

type Position = [number, number];
type Geometry =
  | { type: "Point"; coordinates: Position }
  | { type: "LineString"; coordinates: Position[] }
  | { type: "Polygon"; coordinates: Position[][] };

interface DemoFeature {
  id: number;
  name: string;
  description: string;
  folder: string;
  geometry: Geometry;
}

const EARTH_R = 6_371_008.8;
const toRad = (deg: number) => (deg * Math.PI) / 180;

function metresBetween(a: Position, b: Position): number {
  const dLat = toRad(b[1] - a[1]);
  const dLon = toRad(b[0] - a[0]);
  const lat1 = toRad(a[1]);
  const lat2 = toRad(b[1]);
  const h =
    Math.sin(dLat / 2) ** 2 + Math.cos(lat1) * Math.cos(lat2) * Math.sin(dLon / 2) ** 2;
  return 2 * EARTH_R * Math.asin(Math.min(1, Math.sqrt(h)));
}

/** Ring area on the sphere, via a local equirectangular projection. */
function ringArea(ring: Position[]): number {
  if (ring.length < 3) return 0;
  const lat0 = toRad(ring.reduce((sum, p) => sum + p[1], 0) / ring.length);
  const mx = toRad(1) * EARTH_R * Math.cos(lat0);
  const my = toRad(1) * EARTH_R;
  let sum = 0;
  for (let i = 0; i < ring.length; i++) {
    const [x1, y1] = ring[i];
    const [x2, y2] = ring[(i + 1) % ring.length];
    sum += x1 * mx * (y2 * my) - x2 * mx * (y1 * my);
  }
  return Math.abs(sum / 2);
}

function lineLength(line: Position[]): number {
  let total = 0;
  for (let i = 1; i < line.length; i++) total += metresBetween(line[i - 1], line[i]);
  return total;
}

/** Small deterministic PRNG so the sample shapes are identical on every load. */
function rng(seed: number): () => number {
  let s = seed >>> 0;
  return () => {
    s = (s * 1_664_525 + 1_013_904_223) >>> 0;
    return s / 2 ** 32;
  };
}

function offset(lon: number, lat: number, east: number, north: number): Position {
  const latRad = toRad(lat);
  return [lon + east / (111_320 * Math.max(Math.cos(latRad), 1e-6)), lat + north / 111_320];
}

/** A lumpy closed ring, so the sample areas do not look like compass circles. */
function ringAround(lon: number, lat: number, radiusM: number, seed: number): Position[] {
  const random = rng(seed);
  const ring: Position[] = [];
  for (let i = 0; i <= 20; i++) {
    const angle = (i / 20) * Math.PI * 2;
    const wobble = 0.82 + random() * 0.36;
    ring.push(
      offset(lon, lat, Math.cos(angle) * radiusM * wobble, Math.sin(angle) * radiusM * wobble),
    );
  }
  return ring;
}

/** A meandering path between two features, not a ruled line. */
function pathBetween(a: Position, b: Position, seed: number): Position[] {
  const random = rng(seed);
  const line: Position[] = [];
  const steps = 16;
  const dLon = b[0] - a[0];
  const dLat = b[1] - a[1];
  const length = Math.hypot(dLon, dLat) || 1e-9;
  // Perpendicular, in degrees, so the path drifts across its own direction.
  const nx = -dLat / length;
  const ny = dLon / length;
  for (let i = 0; i <= steps; i++) {
    const t = i / steps;
    const drift = Math.sin(t * Math.PI) * (random() - 0.5) * 0.006;
    line.push([a[0] + dLon * t + nx * drift, a[1] + dLat * t + ny * drift]);
  }
  return line;
}

function bboxOf(positions: Position[]): [number, number, number, number] {
  let minLon = Infinity;
  let minLat = Infinity;
  let maxLon = -Infinity;
  let maxLat = -Infinity;
  for (const [lon, lat] of positions) {
    minLon = Math.min(minLon, lon);
    minLat = Math.min(minLat, lat);
    maxLon = Math.max(maxLon, lon);
    maxLat = Math.max(maxLat, lat);
  }
  return [minLon, minLat, maxLon, maxLat];
}

function positionsOf(geometry: Geometry): Position[] {
  if (geometry.type === "Point") return [geometry.coordinates];
  if (geometry.type === "LineString") return geometry.coordinates;
  return geometry.coordinates.flat();
}

function boxesOverlap(
  a: [number, number, number, number],
  b: [number, number, number, number],
): boolean {
  return a[0] <= b[2] && a[2] >= b[0] && a[1] <= b[3] && a[3] >= b[1];
}

/** Ray casting on lon/lat; good enough at these sizes. */
function pointInRing(point: Position, ring: Position[]): boolean {
  let inside = false;
  for (let i = 0, j = ring.length - 1; i < ring.length; j = i++) {
    const [xi, yi] = ring[i];
    const [xj, yj] = ring[j];
    const straddles = yi > point[1] !== yj > point[1];
    if (straddles && point[0] < ((xj - xi) * (point[1] - yi)) / (yj - yi) + xi) {
      inside = !inside;
    }
  }
  return inside;
}

function cross(o: Position, a: Position, b: Position): number {
  return (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
}

function onSegment(a: Position, b: Position, p: Position): boolean {
  return (
    p[0] >= Math.min(a[0], b[0]) &&
    p[0] <= Math.max(a[0], b[0]) &&
    p[1] >= Math.min(a[1], b[1]) &&
    p[1] <= Math.max(a[1], b[1])
  );
}

/** True when two segments cross or touch. */
function segmentsCross(a: Position, b: Position, c: Position, d: Position): boolean {
  const d1 = cross(c, d, a);
  const d2 = cross(c, d, b);
  const d3 = cross(a, b, c);
  const d4 = cross(a, b, d);
  if (
    ((d1 > 0 && d2 < 0) || (d1 < 0 && d2 > 0)) &&
    ((d3 > 0 && d4 < 0) || (d3 < 0 && d4 > 0))
  ) {
    return true;
  }
  return (
    (d1 === 0 && onSegment(c, d, a)) ||
    (d2 === 0 && onSegment(c, d, b)) ||
    (d3 === 0 && onSegment(a, b, c)) ||
    (d4 === 0 && onSegment(a, b, d))
  );
}

/** Metres from a point to a segment, on a local tangent plane. */
function metresToSegment(a: Position, b: Position, p: Position): number {
  const lat0 = ((a[1] + b[1]) / 2 + p[1]) / 2;
  const kx = 111_320 * Math.max(Math.abs(Math.cos(toRad(lat0))), 1e-6);
  const ky = 111_320;
  const ax = (a[0] - p[0]) * kx;
  const ay = (a[1] - p[1]) * ky;
  const bx = (b[0] - p[0]) * kx;
  const by = (b[1] - p[1]) * ky;
  const dx = bx - ax;
  const dy = by - ay;
  const len2 = dx * dx + dy * dy;
  if (len2 === 0) return Math.hypot(ax, ay);
  const t = Math.min(1, Math.max(0, -(ax * dx + ay * dy) / len2));
  return Math.hypot(ax + t * dx, ay + t * dy);
}

/** The drawn ring, closed; null when it is not a usable polygon. */
function areaRing(spec: AreaSpec): Position[] | null {
  if (spec.kind !== "polygon" || spec.ring.length < 3) return null;
  return [...spec.ring, spec.ring[0]];
}

function pointInArea(point: Position, spec: AreaSpec): boolean {
  if (spec.kind === "circle") {
    if (!Number.isFinite(spec.radiusM) || spec.radiusM <= 0) return false;
    return metresBetween([spec.lon, spec.lat], point) <= spec.radiusM;
  }
  const ring = areaRing(spec);
  return ring ? pointInRing(point, ring) : false;
}

function segmentHitsArea(a: Position, b: Position, spec: AreaSpec): boolean {
  if (spec.kind === "circle") {
    if (!Number.isFinite(spec.radiusM) || spec.radiusM <= 0) return false;
    return metresToSegment(a, b, [spec.lon, spec.lat]) <= spec.radiusM;
  }
  const ring = areaRing(spec);
  if (!ring) return false;
  for (let i = 1; i < ring.length; i++) {
    if (segmentsCross(a, b, ring[i - 1], ring[i])) return true;
  }
  return false;
}

/** Mirrors the core: any overlap counts, including a segment that crosses with
 * both endpoints outside. */
function pathTouchesArea(path: Position[], spec: AreaSpec): boolean {
  if (path.some((point) => pointInArea(point, spec))) return true;
  for (let i = 1; i < path.length; i++) {
    if (segmentHitsArea(path[i - 1], path[i], spec)) return true;
  }
  const first = path[0];
  const last = path[path.length - 1];
  if (path.length > 2 && (first[0] !== last[0] || first[1] !== last[1])) {
    if (segmentHitsArea(last, first, spec)) return true;
  }
  return false;
}

function areaAnchor(spec: AreaSpec): Position {
  return spec.kind === "circle" ? [spec.lon, spec.lat] : spec.ring[0];
}

function featureTouchesArea(feature: DemoFeature, spec: AreaSpec): boolean {
  if (feature.geometry.type === "Point") return pointInArea(feature.geometry.coordinates, spec);
  if (feature.geometry.type === "LineString") {
    return pathTouchesArea(feature.geometry.coordinates, spec);
  }
  const [outer, ...holes] = feature.geometry.coordinates;
  if (!outer) return false;
  if (pathTouchesArea(outer, spec)) return true;
  // The area can sit entirely inside the polygon without its outline touching
  // anything.
  const anchor = areaAnchor(spec);
  return pointInRing(anchor, outer) && !holes.some((hole) => pointInRing(anchor, hole));
}

const features: DemoFeature[] = [];
let nextId = 1;

function addPoint(
  name: string,
  [lon, lat]: Position,
  folder: string,
  description: string,
): void {
  features.push({
    id: nextId++,
    name,
    description,
    folder,
    geometry: { type: "Point", coordinates: [lon, lat] },
  });
}

function addPath(
  name: string,
  from: Position,
  to: Position,
  folder: string,
  description: string,
  seed: number,
): void {
  features.push({
    id: nextId++,
    name,
    description,
    folder,
    geometry: { type: "LineString", coordinates: pathBetween(from, to, seed) },
  });
}

function addArea(
  name: string,
  [lon, lat]: Position,
  radiusM: number,
  folder: string,
  description: string,
  seed: number,
): void {
  features.push({
    id: nextId++,
    name,
    description,
    folder,
    geometry: { type: "Polygon", coordinates: [ringAround(lon, lat, radiusM, seed)] },
  });
}

const MILLBROOK: Position = [-1.5, 53.4];
const ASHFORD_BRIDGE: Position = [-1.523, 53.411];
const STONEWELL: Position = [-1.4715, 53.3945];
const CRAGSIDE: Position = [-1.532, 53.3805];
const FERN_MOOR_GATE: Position = [-1.456, 53.421];
const HIGH_TOR: Position = [-1.4805, 53.4145];
const BEACON_HILL: Position = [-1.545, 53.425];
const LOW_FELL: Position = [-1.511, 53.3845];

addPoint("Millbrook", MILLBROOK, "Villages", "Village on the river, stone bridge and a pub.");
addPoint("Ashford Bridge", ASHFORD_BRIDGE, "Villages", "Hamlet at the packhorse bridge.");
addPoint("Stonewell", STONEWELL, "Villages", "Gritstone cottages above the valley.");
addPoint("Cragside", CRAGSIDE, "Villages", "Farmstead under the crags, bridleway access.");
addPoint("Fern Moor Gate", FERN_MOOR_GATE, "Villages", "Northern gate onto the open moor.");
addPoint("High Tor", HIGH_TOR, "Summits", "Gritstone tor looking over the reservoir.");
addPoint("Beacon Hill", BEACON_HILL, "Summits", "Trig point on the moorland skyline.");
addPoint("Low Fell", LOW_FELL, "Summits", "Heather shoulder above the reservoir.");

addPoint("Old lead mine", [-1.5365, 53.4185], "Heritage", "Fenced shaft and spoil heap.");
addPoint("Packhorse bridge", [-1.5225, 53.4108], "Heritage", "Seventeenth-century stone bridge.");
addPoint("Boundary stone", [-1.46, 53.409], "Heritage", "Weathered marker on the moor edge.");

addPath(
  "Riverside trail",
  MILLBROOK,
  ASHFORD_BRIDGE,
  "Paths",
  "Easy riverside walking, muddy after rain.",
  11,
);
addPath(
  "Millbrook to Stonewell lane",
  MILLBROOK,
  STONEWELL,
  "Paths",
  "Tarmac lane climbing out of the valley.",
  12,
);
addPath("High Tor ridge walk", MILLBROOK, HIGH_TOR, "Paths", "Exposed ridge, care in wind.", 13);
addPath(
  "Moorland bridleway",
  CRAGSIDE,
  FERN_MOOR_GATE,
  "Paths",
  "Bridleway across open access land.",
  14,
);
addPath("Low Fell circuit", LOW_FELL, HIGH_TOR, "Paths", "Loop over the heather and back.", 15);

addArea("Millbrook Common", [-1.507, 53.404], 520, "Areas", "Open common grazed by sheep.", 21);
addArea("Fern Moor plantation", [-1.466, 53.416], 430, "Areas", "Fenced conifer plantation.", 22);
addArea("Beacon Hill quarry", [-1.54, 53.4225], 260, "Areas", "Disused gritstone quarry.", 23);
addArea("Riverside meadows", [-1.512, 53.402], 340, "Areas", "Wet meadows beside the river.", 24);
addArea("High Tor crags", [-1.4825, 53.4135], 300, "Areas", "Crag band above the valley.", 25);
addArea(
  "Low Fell reservoir",
  [-1.5145, 53.3875],
  380,
  "Areas",
  "Drinking water reservoir, no swimming.",
  26,
);

const DEMO_FEATURES: readonly DemoFeature[] = features;
const DEMO_BOUNDS = bboxOf(DEMO_FEATURES.flatMap((f) => positionsOf(f.geometry)));

export const demoDatasetName = "Sample KMZ (fictional)";
export const demoDatasetId = 1;

export function demoDatasets(): Dataset[] {
  return [
    {
      id: demoDatasetId,
      name: demoDatasetName,
      features: DEMO_FEATURES.length,
      folders: new Set(DEMO_FEATURES.map((f) => f.folder)).size,
      styles: 0,
      bounds: DEMO_BOUNDS,
      unsupported: [],
      archive_bytes: 0,
    },
  ];
}

function toGeoJson(f: DemoFeature): unknown {
  return {
    type: "Feature",
    geometry: f.geometry,
    // `id` is what the inspector asks the backend for; the desktop shell puts
    // the same field on every part it returns.
    properties: { id: f.id, name: f.name, folder: f.folder },
  };
}

/** The demo's answer to a map click, mirroring the desktop command's shape. */
/** Land area of a demo feature, the same way the core measures it. */
function demoArea(f: DemoFeature): number {
  return f.geometry.type === "Polygon" ? ringArea(f.geometry.coordinates[0]) : 0;
}

/** Outline length of a demo feature: a line, or every ring of a polygon. */
function demoLength(f: DemoFeature): number {
  if (f.geometry.type === "LineString") return lineLength(f.geometry.coordinates);
  if (f.geometry.type === "Polygon") {
    return f.geometry.coordinates.reduce((sum, ring) => sum + lineLength(ring), 0);
  }
  return 0;
}

export function demoFeatureDetail(id: number): FeatureDetail {
  const f = DEMO_FEATURES.find((x) => x.id === id);
  if (!f) throw new Error(`feature ${id} does not exist`);
  const positions = positionsOf(f.geometry);
  const [w, s, e, n] = bboxOf(positions);
  const area_m2 = demoArea(f);
  const length_m = demoLength(f);
  return {
    id: f.id,
    dataset_id: demoDatasetId,
    name: f.name,
    description: f.description,
    geom_type: f.geometry.type,
    folder: f.folder,
    source_id: null,
    bbox: [w, s, e, n],
    centroid: [(w + e) / 2, (s + n) / 2],
    time_begin: null,
    time_end: null,
    area_m2,
    length_m,
    attributes: [],
    raw_xml: null,
    raw_xml_truncated: false,
  };
}

export function demoMapShapes(
  bbox: [number, number, number, number],
  _zoom: number,
): MapView {
  const visible = DEMO_FEATURES.filter((f) => boxesOverlap(bboxOf(positionsOf(f.geometry)), bbox));
  const collection: FeatureCollection = {
    type: "FeatureCollection",
    features: visible.map(toGeoJson),
  };
  return { collection, matched: visible.length, returned: visible.length, truncated: false };
}

export function demoSelection(datasetId: number, spec: AreaSpec): ExportSelection {
  const empty: ExportSelection = {
    dataset_id: datasetId,
    dataset_name: demoDatasetName,
    features: 0,
    sample: [],
    unnamed: 0,
    // The demo has no placemark without a location, so nothing is left out.
    unplaced: 0,
    totals: { area_m2: 0, length_m: 0, polygons: 0, lines: 0, points: 0 },
  };
  if (spec.kind === "polygon" && spec.ring.length < 3) return empty;
  const selected = DEMO_FEATURES.filter((feature) => featureTouchesArea(feature, spec));

  const totals = { area_m2: 0, length_m: 0, polygons: 0, lines: 0, points: 0 };
  for (const f of selected) {
    if (f.geometry.type === "Polygon") {
      totals.polygons += 1;
      totals.area_m2 += ringArea(f.geometry.coordinates[0]);
    } else if (f.geometry.type === "LineString") {
      totals.lines += 1;
      totals.length_m += lineLength(f.geometry.coordinates);
    } else {
      totals.points += 1;
    }
  }

  return {
    ...empty,
    features: selected.length,
    // Sorted, as the core sorts them, so the demo shows the same five names.
    sample: selected
      .map((f) => f.name)
      .sort()
      .slice(0, 5),
    totals,
  };
}

export function demoExplorerFacets(_datasetId: number): ExplorerFacets {
  const types = new Map<string, number>();
  for (const f of DEMO_FEATURES) {
    types.set(f.geometry.type, (types.get(f.geometry.type) ?? 0) + 1);
  }
  return {
    total: DEMO_FEATURES.length,
    types: [...types.entries()].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0])),
    folders: [...new Set(DEMO_FEATURES.map((f) => f.folder))].sort(),
  };
}

/** The demo's answer to a page request, mirroring the SQL filter and order. */
export function demoExplorerPage(query: ExplorerQuery): ExplorerPage {
  const words = (query.text ?? "").toLowerCase().split(/\s+/).filter(Boolean);
  const folder = query.folder ?? "";
  const matches = DEMO_FEATURES.filter((f) => {
    const haystack = `${f.name} ${f.description} ${f.folder}`.toLowerCase();
    if (!words.every((word) => haystack.includes(word))) return false;
    if (query.geomType && !matchesType(f.geometry.type, query.geomType)) return false;
    if (folder && f.folder !== folder && !f.folder.startsWith(`${folder} / `)) return false;
    return true;
  }).map((f) => ({
    id: f.id,
    name: f.name,
    folder: f.folder,
    geom_type: f.geometry.type as string,
    area_m2: demoArea(f),
    length_m: demoLength(f),
  }));
  const sign = query.descending ? -1 : 1;
  matches.sort((a, b) => {
    const cmp =
      query.sort === "area"
        ? a.area_m2 - b.area_m2
        : query.sort === "length"
          ? a.length_m - b.length_m
          : query.sort === "folder"
            ? (a.folder ?? "").localeCompare(b.folder ?? "")
            : query.sort === "type"
              ? (a.geom_type ?? "").localeCompare(b.geom_type ?? "")
              : query.sort === "id"
                ? a.id - b.id
                : (a.name ?? "").localeCompare(b.name ?? "");
    return cmp === 0 ? a.id - b.id : sign * cmp;
  });
  const limit = Math.min(query.limit, 500);
  return {
    total: matches.length,
    offset: query.offset,
    rows: matches.slice(query.offset, query.offset + limit),
  };
}

export function demoSearch(query: string, limit: number): SearchHit[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return [];
  const hits: SearchHit[] = [];
  for (const f of DEMO_FEATURES) {
    const haystack = `${f.name} ${f.description} ${f.folder}`.toLowerCase();
    if (!words.every((word) => haystack.includes(word))) continue;
    const [minLon, minLat, maxLon, maxLat] = bboxOf(positionsOf(f.geometry));
    hits.push({
      id: f.id,
      name: f.name,
      folder: f.folder,
      lon: (minLon + maxLon) / 2,
      lat: (minLat + maxLat) / 2,
    });
    if (hits.length >= limit) break;
  }
  return hits;
}
