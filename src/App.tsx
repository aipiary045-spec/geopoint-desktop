import { useCallback, useEffect, useRef, useState } from "react";
import type { ChangeEvent, KeyboardEvent as ReactKeyboardEvent } from "react";
import maplibregl from "maplibre-gl";
import "maplibre-gl/dist/maplibre-gl.css";
import {
  AddressResult,
  AddressSearch,
  AreaSpec,
  Dataset,
  Diagnostics,
  ExplorerFacets,
  ExplorerPage,
  ExplorerSort,
  ExportResult,
  ExportSelection,
  FeatureCollection,
  FeatureDetail,
  Progress,
  SavedArea,
  Session,
  Settings,
  areasAdd,
  areasDelete,
  areasGet,
  askConfirm,
  cancelOperation,
  chooseStorageRoot,
  deleteDataset,
  diagnostics,
  exportArea,
  exportAreaCsv,
  exportAreaPdf,
  exportAreaSummary,
  exportAreaXlsx,
  explorerFacets,
  explorerPage as loadExplorerPage,
  featureDetail,
  formatBytes,
  importKmz,
  isDesktop,
  listDatasets,
  mapShapes,
  onProgress,
  openFile,
  openFolder,
  prepareExport,
  revealFile,
  saveDiagnostics,
  searchAddress,
  searchFeatures,
  sessionGet,
  sessionPut,
  settingsGet,
  storageStats,
  useDefaultStorageRoot,
  SearchHit,
  Storage,
} from "./api";
import { formatCoordinates, parseCoordinates } from "./coords";
import {
  CLICK_SLOP_PX,
  graticuleStep,
  handleHitBox,
  isClick,
  metresBetween,
  scaleBar,
} from "./mapwidgets";
import type { AreaUnit, LengthUnit } from "./units";
import { formatArea, formatLength, lengthFromSi, lengthInSi, radiusPresets } from "./units";

type Mode = "circle" | "draw";
type Basemap = "street" | "satellite" | "offline";

/**
 * The one set of display units: imperial, everywhere.
 *
 * Acres for land and miles for length, which is how a lease, a pad and a
 * pipeline are described on a US field sheet. Nothing else offers a conversion:
 * the index keeps metres and square metres, so these decide only what the
 * preview, the explorer, the inspector and the radius control print.
 */
const LENGTH_UNIT: LengthUnit = "mi";
const AREA_UNIT: AreaUnit = "acre";

/**
 * Where the base maps come from.
 *
 * **Street** is OpenFreeMap's Liberty style: vector tiles, no key, no request
 * limit, commercial use allowed, and its road casing and labels are what make a
 * street map readable at all. It replaces the raw `tile.openstreetmap.org`
 * raster this app used to draw: that server is donated capacity, and its usage
 * policy asks applications to identify themselves with a User-Agent, which a
 * webview cannot set.
 *
 * **Satellite** is the default, and it is two layers: Esri's World Imagery
 * underneath with the World Transportation overlay drawn on top, which is what
 * puts roads and place names on the photograph. Imagery alone was the complaint:
 * a seasonal 10 m composite of farmland is a colour field, and a lease boundary
 * on it cannot be found by eye. This one is about 0.3 m per pixel in settled
 * country, so a pad's fence line is legible from zoom 15 up, and the road
 * overlay is thin grey linework that reads on green fields and red roofs alike.
 *
 * Esri's terms of use are the honest caveat: the ArcGIS basemap services are
 * licensed for use with an ArcGIS subscription and exclude commercial
 * redistribution, the same class of restriction the Sentinel-2 mosaic it
 * replaced carried (CC BY-NC-SA 4.0, non-commercial, and no roads). A
 * commercial rollout wants an ArcGIS, MapTiler or Stadia key; that swap is the
 * two URLs below plus the host in the Tauri CSP, and nothing else changes.
 */
/* Positron, not Liberty: Liberty draws coloured roads, land use and dense
   labels, which is exactly what fights a 1.7 px ink line on top of it. Positron
   keeps roads and labels pale and lets the data be the loudest thing on screen.
   `bright`, `liberty` and `dark` are the same URL with a different last word. */
const STREET_STYLE = "https://tiles.openfreemap.org/styles/positron";

/* Short enough to sit on one line beside the base-map switch at 1366 wide. */
const IMAGERY_ATTRIBUTION = "Imagery: Esri, Vantor, Earthstar Geographics, GIS User Community";
const ROADS_ATTRIBUTION = "Roads: Esri, HERE, Garmin, OpenStreetMap";

/* Glyphs for the map's own text — the labels that run along a pipeline. The
   street style carries this URL itself; the two styles built here have to. */
const GLYPHS = "https://tiles.openfreemap.org/fonts/{fontstack}/{range}.pbf";

const SATELLITE_STYLE: maplibregl.StyleSpecification = {
  version: 8,
  glyphs: GLYPHS,
  sources: {
    imagery: {
      type: "raster",
      // The ArcGIS tile path is {z}/{row}/{col}, i.e. {z}/{y}/{x}.
      tiles: [
        "https://server.arcgisonline.com/ArcGIS/rest/services/World_Imagery/MapServer/tile/{z}/{y}/{x}",
      ],
      tileSize: 256,
      // Past 19 the service hands back the same photograph enlarged, so let
      // MapLibre overzoom its own copy instead of asking for it.
      maxzoom: 19,
      attribution: IMAGERY_ATTRIBUTION,
    },
    roads: {
      type: "raster",
      tiles: [
        "https://server.arcgisonline.com/ArcGIS/rest/services/Reference/World_Transportation/MapServer/tile/{z}/{y}/{x}",
      ],
      tileSize: 256,
      maxzoom: 19,
      attribution: ROADS_ATTRIBUTION,
    },
  },
  layers: [
    { id: "imagery", type: "raster", source: "imagery" },
    // Over the photograph, never under it: the overlay's tiles are mostly
    // transparent, and roads you cannot see are the problem this solved.
    { id: "roads", type: "raster", source: "roads" },
  ],
};

/** Paper, and nothing else: the graticule is drawn as an overlay. */
const OFFLINE_STYLE: maplibregl.StyleSpecification = {
  version: 8,
  glyphs: GLYPHS,
  sources: {},
  layers: [{ id: "bg", type: "background", paint: { "background-color": "#eceee9" } }],
};

function styleFor(basemap: Basemap): maplibregl.StyleSpecification | string {
  if (basemap === "street") return STREET_STYLE;
  if (basemap === "satellite") return SATELLITE_STYLE;
  return OFFLINE_STYLE;
}

/**
 * The base-map switch, drawn on the map rather than in Setup.
 *
 * It lived inside a disclosure on the Library tab, which was three clicks, and
 * once satellite existed this became a control used in the middle of the job —
 * toggle, look, toggle back — not once at the start. The licence that used to be
 * spelled out beside it is on the Satellite button's tooltip and in the map's
 * own attribution, which is where it has to appear anyway.
 */
const BASEMAP_OPTIONS: { id: Basemap; label: string; hint: string }[] = [
  {
    id: "satellite",
    label: "Satellite",
    hint: "Aerial imagery from Esri, with roads and place names drawn on top. Needs a connection.",
  },
  {
    id: "street",
    label: "Street",
    hint: "Roads and labels from OpenFreeMap, drawn from OpenStreetMap data. Needs a connection.",
  },
  {
    id: "offline",
    label: "Offline",
    hint: "A latitude/longitude grid and no network requests.",
  },
];

/**
 * Rows per explorer page: enough to browse, small enough to send in one go.
 *
 * Deliberately paged, not virtualised. A page is 100 rows whatever the dataset,
 * so the table never grows past ~600 elements, and scrolling it is the browser
 * moving pixels of an unchanged DOM — there is no scroll handler to stall. A
 * virtual list would have to estimate the height of wrapped names, break the
 * browser's own find and change nothing about the real 100k cost, which is the
 * index query. Measured by `bench_explorer` (see DEVELOPMENT_PLAN.md).
 */
const EXPLORE_PAGE = 100;

const empty = (): FeatureCollection => ({ type: "FeatureCollection", features: [] });

/** "1 area", "4 areas": a count without its noun is how a readout turns into a puzzle. */
const tally = (n: number, one: string, many: string): string =>
  `${n.toLocaleString()} ${n === 1 ? one : many}`;

/**
 * The geometry names the KML uses, in the words the readouts already use.
 * `Polygon` is a mapping word; the collar says "4 areas / 5 lines / 1 point",
 * and the table, the filter and the inspector should not disagree with it.
 */
const plainType = (kind: string | null | undefined): string => {
  if (!kind) return "—";
  const k = kind.toLowerCase();
  if (k.includes("polygon")) return "Area";
  if (k.includes("line") || k.includes("track")) return "Line";
  if (k.includes("point")) return "Point";
  return kind;
};

/**
 * Area centroid of a closed ring, in the same lon/lat as the ring.
 *
 * A ring's middle vertex is a corner, not its middle: a pad's label would sit
 * on the fence line and an L-shaped pad's dot would sit on the dogleg. The
 * polygon is weighted, so a shape with an uneven vertex spacing still lands in
 * the right place.
 */
const ringCentroid = (ring: number[][]): { point: [number, number]; area: number } | null => {
  if (ring.length < 3) return null;
  let twiceArea = 0;
  let cx = 0;
  let cy = 0;
  for (let i = 0, j = ring.length - 1; i < ring.length; j = i++) {
    const [x0, y0] = ring[j];
    const [x1, y1] = ring[i];
    const cross = x0 * y1 - x1 * y0;
    twiceArea += cross;
    cx += (x0 + x1) * cross;
    cy += (y0 + y1) * cross;
  }
  if (twiceArea === 0) return null;
  return { point: [cx / (3 * twiceArea), cy / (3 * twiceArea)], area: Math.abs(twiceArea / 2) };
};

/** Where a line or a polygon should carry its mark, in lon/lat. */
const geometryAnchor = (
  geometry: { type?: string; coordinates?: unknown },
): [number, number] | null => {
  if (geometry.type === "LineString") {
    const coords = geometry.coordinates as number[][] | undefined;
    return coords && coords.length > 0 ? (coords[Math.floor(coords.length / 2)] as [number, number]) : null;
  }
  if (geometry.type === "Polygon") {
    const rings = geometry.coordinates as number[][][] | undefined;
    return rings?.[0] ? (ringCentroid(rings[0])?.point ?? null) : null;
  }
  if (geometry.type === "MultiPolygon") {
    // The largest part, so a pad drawn as one big block plus a sliver is
    // labelled on the block.
    const parts = geometry.coordinates as number[][][][] | undefined;
    let best: { point: [number, number]; area: number } | null = null;
    for (const part of parts ?? []) {
      const found = part[0] ? ringCentroid(part[0]) : null;
      if (found && (best === null || found.area > best.area)) best = found;
    }
    return best?.point ?? null;
  }
  return null;
};

/**
 * One mark at the middle of every line and every polygon: its name if it has
 * one, a hollow dot if it does not.
 *
 * Text laid along a line (`symbol-placement: line`) follows every dogleg, and a
 * zigzagging pipe has names running at every angle and some of them upside
 * down. A horizontal label at one place on the feature is what a route map
 * actually does, and it gives an unnamed feature somewhere to be clicked.
 *
 * The mark carries the feature's id, so clicking it opens that feature's own
 * inspector rather than a marker's.
 */
const featureMarks = (collection: FeatureCollection): FeatureCollection => {
  const features: unknown[] = [];
  for (const raw of collection.features) {
    const feature = raw as {
      properties?: Record<string, unknown>;
      geometry?: { type?: string; coordinates?: unknown };
    };
    if (!feature.geometry) continue;
    const anchor = geometryAnchor(feature.geometry);
    if (anchor === null) continue;
    const name = typeof feature.properties?.name === "string" ? feature.properties.name.trim() : "";
    features.push({
      type: "Feature",
      geometry: { type: "Point", coordinates: anchor },
      properties: { id: feature.properties?.id ?? null, name },
    });
  }
  return { type: "FeatureCollection", features };
};

/**
 * A lat/lon grid for the offline base map, generated only where it is seen.
 *
 * Without a network there are no tiles, and a blank canvas makes it impossible
 * to tell where you are or how big the area is. The grid costs no requests and
 * every data layer, the drawn area and the export keep working over it.
 */
function graticule(bounds: maplibregl.LngLatBounds, step: number): FeatureCollection {
  if (!(step > 0)) return { type: "FeatureCollection", features: [] };
  const west = Math.max(-180, Math.floor(bounds.getWest() / step) * step);
  const east = Math.min(180, Math.ceil(bounds.getEast() / step) * step);
  const south = Math.max(-85, Math.floor(bounds.getSouth() / step) * step);
  const north = Math.min(85, Math.ceil(bounds.getNorth() / step) * step);
  const features: unknown[] = [];
  // A guarded loop: a wild zoom or a NaN bound must not spin here.
  const columns = Math.min(200, Math.round((east - west) / step));
  const rows = Math.min(200, Math.round((north - south) / step));
  for (let i = 0; i <= columns; i++) {
    const lon = west + i * step;
    features.push({
      type: "Feature",
      properties: {},
      geometry: {
        type: "LineString",
        coordinates: [
          [lon, south],
          [lon, north],
        ],
      },
    });
  }
  for (let j = 0; j <= rows; j++) {
    const lat = south + j * step;
    features.push({
      type: "Feature",
      properties: {},
      geometry: {
        type: "LineString",
        coordinates: [
          [west, lat],
          [east, lat],
        ],
      },
    });
  }
  return { type: "FeatureCollection", features };
}

/**
 * A round scale bar for the current zoom.
 *
 * Measured from the map's own projection rather than from a tile-size formula,
 * so it stays right whatever the tile size or projection is. The choosing is
 * in `mapwidgets.ts`, where it can be tested without a map.
 */
function scaleFor(m: maplibregl.Map): { px: number; label: string } {
  const y = Math.round((m.getCanvas().clientHeight || 600) / 2);
  const a = m.unproject([120, y]);
  const b = m.unproject([220, y]);
  return scaleBar(metresBetween([a.lng, a.lat], [b.lng, b.lat]) / 100);
}

function progressLabel(p: Progress): string {
  switch (p.phase) {
    case "reading":
      return `Reading ${formatBytes(p.done)} of ${formatBytes(p.total)}`;
    case "copying":
      return `Copying ${formatBytes(p.done)} of ${formatBytes(p.total)}`;
    case "indexing":
      return `${p.features.toLocaleString()} features indexed · ${formatBytes(p.done)} of ${formatBytes(p.total)} KML read`;
    case "verifying":
      return "Checking the stored copy…";
    case "selecting":
      return "Finding features in the area…";
    case "writing":
      return p.total > 0
        ? `Writing ${p.done.toLocaleString()} of ${p.total.toLocaleString()} features…`
        : "Writing the file…";
    case "validating":
      return "Validating by re-importing the export…";
    default:
      return p.phase;
  }
}

function progressPercent(p: Progress): number | null {
  if (p.total <= 0) return null;
  return Math.min(100, Math.round((p.done / p.total) * 100));
}

/** Screen distance between traced points; keeps a freehand outline affordable. */
const TRACE_STEP_PX = 6;
const MAX_TRACE_POINTS = 2_000;

/** The radius control's own range, in metres, enforced everywhere it is set. */
const RADIUS_MIN_M = 100;
const RADIUS_MAX_M = 50_000;

/** A radius from any source, kept inside the range the slider and label describe. */
const clampRadius = (metres: number): number =>
  Math.min(RADIUS_MAX_M, Math.max(RADIUS_MIN_M, metres));

/** Anything past these is off the map as well as outside the usual range. */
const clampLon = (lon: number): number => Math.min(180, Math.max(-180, lon));
const clampLat = (lat: number): number => Math.min(85, Math.max(-85, lat));

/**
 * The feature id under a hit-test result, or null.
 *
 * `Number(null)` and `Number(undefined)` are 0 and NaN, and only the second of
 * those fails `Number.isInteger`. A rendered feature whose id is null would
 * otherwise be opened as feature 0.
 */
function hitFeatureId(hit: unknown[]): number | null {
  const raw = (hit[0] as { properties?: { id?: unknown } } | undefined)?.properties?.id;
  return typeof raw === "number" && Number.isInteger(raw) && raw >= 0 ? raw : null;
}

/**
 * A number input whose text may pass through states that are not a number yet.
 *
 * Emptying one of these fields used to mean `Number("") === 0`: clearing the
 * radius box collapsed the area to zero metres, and clearing a centre field
 * moved the map to longitude 0, both without a word. Here the field keeps what
 * was typed, reports only finite values, and shows the real value again once it
 * loses focus.
 */
function useNumberField(
  value: number,
  commit: (next: number) => void,
  decimals = 2,
): {
  value: string;
  onChange: (event: ChangeEvent<HTMLInputElement>) => void;
  onBlur: () => void;
} {
  const [draft, setDraft] = useState<string | null>(null);
  return {
    value: draft ?? String(Number(value.toFixed(decimals))),
    onChange: (event) => {
      const text = event.target.value;
      setDraft(text);
      const next = Number(text);
      if (text.trim() !== "" && Number.isFinite(next)) commit(next);
    },
    onBlur: () => setDraft(null),
  };
}



/**
 * What to say when the address half of the search cannot answer.
 *
 * The address lookup is the only part of this window that needs a connection;
 * the names in the open KMZ are read from disk. So the message names the part
 * that failed and the part that still works, because "request failed: error
 * sending request for url" tells a reader nothing and hides the fact that their
 * search can still succeed.
 */
function addressNotice(raw: string, kmzHits: number): string {
  // The provider's reasons are worth telling apart: busy is not offline. And a
  // sentence may only say "without one" if it has mentioned a connection — the
  // busy wording never does, so that branch states the offline half in full.
  const busy = /\b429\b|rate.?limit|too many|busy/i.test(raw);
  const unaffected = " The names found in this KMZ, above, are unaffected.";
  if (kmzHits > 0) {
    return busy
      ? `The address service did not answer this time — try again in a moment.${unaffected}`
      : `Addresses need a connection, and that lookup did not go through.${unaffected}`;
  }
  return busy
    ? "The address service did not answer this time — try again in a moment. Searching names in the open KMZ needs no connection: clear this box and search for a pad, pipeline or site."
    : "Addresses need a connection, and that lookup did not go through. Names in the open KMZ still work without one: clear this box and search for a pad, pipeline or site.";
}

/** The corner handle under a point, in a box wide enough for a trackpad. */
function vertexAt(m: maplibregl.Map, point: maplibregl.Point): number | null {
  if (!m.getLayer("vertices")) return null;
  const hits = m.queryRenderedFeatures(handleHitBox(point), { layers: ["vertices"] });
  const index = Number(hits[0]?.properties?.index);
  return hits.length > 0 && Number.isInteger(index) ? index : null;
}

function ringOf(lon: number, lat: number, radiusM: number): [number, number][] {
  const dLat = radiusM / 111_320;
  const dLon = radiusM / (111_320 * Math.max(Math.cos((lat * Math.PI) / 180), 1e-6));
  const ring: [number, number][] = [];
  for (let i = 0; i <= 72; i++) {
    const a = (i / 72) * Math.PI * 2;
    ring.push([lon + dLon * Math.cos(a), lat + dLat * Math.sin(a)]);
  }
  return ring;
}

function polygonOf(ring: [number, number][]): FeatureCollection | null {
  if (ring.length < 3) return null;
  return {
    type: "FeatureCollection",
    features: [
      {
        type: "Feature",
        properties: {},
        geometry: { type: "Polygon", coordinates: [[...ring, ring[0]]] },
      },
    ],
  };
}

export default function App() {
  const container = useRef<HTMLDivElement | null>(null);
  const map = useRef<maplibregl.Map | null>(null);
  const selectedRef = useRef<number | null>(null);
  const modeRef = useRef<Mode>("circle");
  const tracing = useRef(false);
  const traceAdded = useRef(false);
  // Read inside map handlers, which are created once, so the panel's toggle
  // reaches them through a ref rather than a dependency that rebuilds the map.
  const traceArmedRef = useRef(false);
  const draggingVertex = useRef<number | null>(null);
  const lastTracePoint = useRef<maplibregl.Point | null>(null);
  // Where the current press landed, so a pan that ends in a click cannot leave
  // a corner behind. Only the click handler and a new press clear it.
  const pressPoint = useRef<maplibregl.Point | null>(null);
  // Map chrome is written straight into the DOM: the cursor readout changes on
  // every pointer move, and a 60 Hz React update would re-render the panel.
  const scaleLine = useRef<HTMLSpanElement | null>(null);
  const scaleLabel = useRef<HTMLSpanElement | null>(null);
  const cursorCoords = useRef<HTMLSpanElement | null>(null);
  const gridStep = useRef(graticuleStep(6));
  // Read by `style.load`, which is not re-created when the base map changes.
  const basemapRef = useRef<Basemap>("satellite");
  const appliedStyle = useRef<Basemap | null>(null);

  // Two panes. The panel was nine sections in one 340 px column: a scroll
  // strip where the job (shape an area, write it) sat between datasets and a
  // setup disclosure, and a sticky reading bar covered its own instructions.
  const [tab, setTab] = useState<"area" | "files">("area");
  // A pane keeps its own scroll position; a reader changing tabs expects the top
  // of the one they arrive at, not wherever the last visit was left.
  useEffect(() => {
    document.getElementById(`pane-${tab}`)?.scrollTo({ top: 0 });
  }, [tab]);
  const [datasets, setDatasets] = useState<Dataset[]>([]);
  const [selected, setSelected] = useState<number | null>(null);
  const [center, setCenter] = useState<[number, number]>([-1.5, 53.4]);
  // The same point for effects that must not re-run as the pointer moves it:
  // opening a file is allowed to ask whether the circle is anywhere near it.
  const centerRef = useRef<[number, number]>([-1.5, 53.4]);
  // The export readout, which is below the fold of a short window.
  const resultRef = useRef<HTMLElement>(null);
  // One mile, so the panel opens on a round number in the units it reads.
  const [radius, setRadius] = useState(1_609.344);
  const [mode, setMode] = useState<Mode>("circle");
  // Tracing used to need Shift held during the drag, which is awkward with a
  // trackpad in one hand. The panel arms the pen instead, for one outline.
  const [traceArmed, setTraceArmed] = useState(false);
  const [ring, setRing] = useState<[number, number][]>([]);
  // The export-ready selection the preview shows: the same object the KMZ,
  // CSV, workbook and summary writers consume.
  const [preview, setPreview] = useState<ExportSelection | null>(null);
  const [result, setResult] = useState<ExportResult | null>(null);
  const [clip, setClip] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  // Outlives the toast: a failed export should still be readable after nine
  // seconds. Memory only, and capped — this is not a log file.
  const [log, setLog] = useState<{ at: string; text: string }[]>([]);
  // Coordinates typed or pasted into the Area panel. Kept beside the centre
  // rather than inside it so a half-typed pair never becomes a map position.
  const [coordText, setCoordText] = useState("");
  const [coordError, setCoordError] = useState<string | null>(null);
  // Address lookup: one request per press, never per keystroke, so the text
  // lives here and only the button or Enter calls the provider.
  const [addrText, setAddrText] = useState("");
  const [addrResults, setAddrResults] = useState<AddressResult[]>([]);
  // Features in the loaded KMZ that match the same text. Kept beside the
  // addresses because one press of Find answers both questions.
  const [featureHits, setFeatureHits] = useState<SearchHit[]>([]);
  // The text that found nothing anywhere, so the panel can say so instead of
  // staying silent; null until a search has come up empty.
  const [addrEmpty, setAddrEmpty] = useState<string | null>(null);
  // Why the address half could not answer, in words a person can act on rather
  // than the provider's own error text.
  const [addrNotice, setAddrNotice] = useState<string | null>(null);
  const [addrAttribution, setAddrAttribution] = useState<string | null>(null);
  const [addrError, setAddrError] = useState<string | null>(null);
  const [addrBusy, setAddrBusy] = useState(false);
  // The text the in-flight search belongs to. A late answer for an older
  // question must not land in a list that has since been cleared.
  const searchText = useRef("");

  /**
   * Drop every search result from the panel.
   *
   * A result belongs to one text in one dataset, so it is cleared when either
   * changes underneath it: the box emptied, another KMZ chosen, or the chosen
   * one deleted. Bumping `searchText` as well means an answer still in flight
   * is discarded instead of reappearing a second later.
   */
  const clearSearch = useCallback(() => {
    searchText.current = "";
    setFeatureHits([]);
    setAddrResults([]);
    setAddrAttribution(null);
    setAddrEmpty(null);
    setAddrError(null);
    setAddrNotice(null);
  }, []);
  const [storage, setStorage] = useState<Storage | null>(null);
  const [progress, setProgress] = useState<Progress | null>(null);
  const [viewInfo, setViewInfo] = useState<{
    matched: number;
    returned: number;
    truncated: boolean;
  } | null>(null);
  // Sources and layers only exist after the style loads, so anything that
  // writes to them has to wait for this flag.
  const [mapReady, setMapReady] = useState(false);
  const [detail, setDetail] = useState<FeatureDetail | null>(null);
  const [savedAreas, setSavedAreas] = useState<SavedArea[]>([]);
  const [areaName, setAreaName] = useState("");
  // Imagery with roads on it, first: the job is finding a pad or a pipeline in
  // country the reader knows from the air. Street and the offline grid stay one
  // click away, for a slow connection and for none at all.
  const [basemap, setBasemap] = useState<Basemap>("satellite");
  // Bumped whenever a style finishes loading, so the data layers are refilled
  // after a base-map switch has thrown them away with the old style.
  const [styleEpoch, setStyleEpoch] = useState(0);
  // Read inside map callbacks, which are created once.
  basemapRef.current = basemap;
  // No unit switch: the people this is for read acres and miles, and a picker is
  // one more thing to get wrong. The index still stores metres and square
  // metres, so the constants above only decide what gets printed.

  const [settings, setSettings] = useState<Settings | null>(null);
  const [showSettings, setShowSettings] = useState(false);
  const [diag, setDiag] = useState<Diagnostics | null>(null);
  const [diagBusy, setDiagBusy] = useState(false);
  const [exploreOpen, setExploreOpen] = useState(false);
  const [exploreText, setExploreText] = useState("");
  const [exploreType, setExploreType] = useState("");
  const [exploreFolder, setExploreFolder] = useState("");
  const [exploreSort, setExploreSort] = useState<ExplorerSort>("name");
  const [exploreDesc, setExploreDesc] = useState(false);
  const [exploreOffset, setExploreOffset] = useState(0);
  const [explorePage, setExplorePage] = useState<ExplorerPage | null>(null);
  const [facets, setFacets] = useState<ExplorerFacets | null>(null);
  // The saved view, waiting for the map: it is created after the session has
  // been read. Applying it once is what makes the window reopen where it was.
  const [restoredView, setRestoredView] = useState<{
    center: [number, number] | null;
    zoom: number | null;
  } | null>(null);
  // The map's own zoom. While this is null the map has not reported one, and a
  // session must not be written: it would erase the view being restored.
  const [zoom, setZoom] = useState<number | null>(null);
  // The dataset the map was last fitted to. The dataset list is re-read after
  // every import and delete; only a change of selection should move the map.
  const lastSelected = useRef<number | null>(null);
  // Which measurement the collar is waiting for, so a slow one cannot overwrite
  // the answer to a newer area.
  const previewToken = useRef(0);

  const setSource = useCallback((id: string, data: FeatureCollection) => {
    const source = map.current?.getSource(id);
    if (source && "setData" in source) {
      (source as maplibregl.GeoJSONSource).setData(data as never);
    }
  }, []);

  // The features and the dots for unnamed lines travel together: the dots are
  // derived from what was just loaded, so they cannot drift from it.
  const setFeatureData = useCallback(
    (collection: FeatureCollection) => {
      setSource("features", collection);
      setSource("feature-marks", featureMarks(collection));
    },
    [setSource],
  );

  /**
   * The data layers, added to whatever style is showing.
   *
   * A base-map switch replaces the style, and that takes every source and layer
   * with it, so this runs on every `style.load` rather than once at start-up.
   *
   * Every stroke gets a paper casing underneath. The ink below it changes with
   * the base map — a 1 px green line disappears into a park on street tiles and
   * a magenta ring disappearing into red roofs on imagery is exactly the "hard
   * to read" problem — so the casing, not the base map, is what the line is read
   * against.
   */
  const addOverlays = useCallback((m: maplibregl.Map) => {
    if (m.getSource("grid")) return;

    m.addSource("grid", { type: "geojson", data: empty() as never });
    m.addLayer({
      id: "grid",
      type: "line",
      source: "grid",
      layout: { visibility: "none" },
      paint: { "line-color": "#8b958d", "line-width": 1, "line-opacity": 0.55 },
    });

    // `promoteId` lets a feature be told apart from its neighbours for hover:
    // the KMZ ids come through as `properties.id`, and without promotion
    // MapLibre has no handle to set state on.
    m.addSource("features", { type: "geojson", data: empty() as never, promoteId: "id" });
    m.addLayer({
      id: "features-fill",
      type: "fill",
      source: "features",
      filter: ["==", ["geometry-type"], "Polygon"],
      paint: { "fill-color": "#1f7a57", "fill-opacity": 0.2 },
    });
    // Polygon outlines: the edge of an area, drawn light. A line feature and a
    // polygon edge used to share one 1.7 px stroke, which is why a network of
    // pipelines read as grey texture rather than as infrastructure.
    m.addLayer({
      id: "features-casing",
      type: "line",
      source: "features",
      filter: ["==", ["geometry-type"], "Polygon"],
      // Just wide enough to separate the ink from the base map: much wider and
      // the casing reads as a white outline with a thin line inside it.
      paint: { "line-color": "#f6f7f3", "line-width": 3, "line-opacity": 0.85 },
    });
    m.addLayer({
      id: "features-edge",
      type: "line",
      source: "features",
      filter: ["==", ["geometry-type"], "Polygon"],
      paint: {
        "line-color": "#101a16",
        "line-width": ["case", ["boolean", ["feature-state", "hover"], false], 3, 1.7],
        "line-opacity": 0.95,
      },
    });
    // Lines are the reason an oil company cuts a KMZ up, so they are drawn
    // heavier than a polygon's edge: a 3 px stroke over a 6 px paper casing
    // holds up against pale streets, imagery and a hundred neighbours.
    m.addLayer({
      id: "features-line-casing",
      type: "line",
      source: "features",
      filter: ["==", ["geometry-type"], "LineString"],
      layout: { "line-join": "round", "line-cap": "round" },
      paint: {
        "line-color": "#f6f7f3",
        "line-width": ["case", ["boolean", ["feature-state", "hover"], false], 10, 6],
        "line-opacity": 0.92,
      },
    });
    m.addLayer({
      id: "features-line",
      type: "line",
      source: "features",
      filter: ["==", ["geometry-type"], "LineString"],
      layout: { "line-join": "round", "line-cap": "round" },
      paint: {
        "line-color": "#101a16",
        // 3 px normally, 6 px under the pointer: picking one line out of a
        // hundred needs the pointer to change the line, not just the cursor.
        "line-width": ["case", ["boolean", ["feature-state", "hover"], false], 6, 3],
        "line-opacity": 1,
      },
    });
    m.addLayer({
      id: "features-points",
      type: "circle",
      source: "features",
      filter: ["==", ["geometry-type"], "Point"],
      paint: {
        "circle-radius": ["case", ["boolean", ["feature-state", "hover"], false], 7, 3.5],
        "circle-color": "#101a16",
        "circle-opacity": 0.95,
        "circle-stroke-width": 1.5,
        "circle-stroke-color": "#f6f7f3",
      },
    });

    // One mark per line and per polygon. A named one gets its name; an unnamed
    // one gets a hollow dot, which reads as something to click rather than as a
    // placemark.
    m.addSource("feature-marks", { type: "geojson", data: empty() as never });
    m.addLayer({
      id: "mark-dot",
      type: "circle",
      source: "feature-marks",
      filter: ["==", ["get", "name"], ""],
      paint: {
        "circle-radius": 5,
        "circle-color": "#f6f7f3",
        "circle-stroke-width": 2,
        "circle-stroke-color": "#101a16",
      },
    });
    m.addLayer({
      id: "mark-name",
      type: "symbol",
      source: "feature-marks",
      filter: ["!=", ["get", "name"], ""],
      // Below this the whole network is on screen and every label is a collision.
      minzoom: 10,
      layout: {
        "text-field": ["coalesce", ["get", "name"], ""],
        "text-font": ["Noto Sans Regular"],
        "text-size": 12.5,
        "text-anchor": "bottom",
        "text-offset": [0, -0.6],
        "text-padding": 6,
      },
      paint: {
        "text-color": "#101a16",
        "text-halo-color": "#f6f7f3",
        "text-halo-width": 2,
      },
    });

    m.addSource("area", { type: "geojson", data: empty() as never });
    m.addLayer({
      id: "area-fill",
      type: "fill",
      source: "area",
      // 7 %: enough to say "inside" on imagery, light enough that the street
      // map underneath is still a street map. It was fogging every label.
      paint: { "fill-color": "#b02063", "fill-opacity": 0.07 },
    });
    m.addLayer({
      id: "area-casing",
      type: "line",
      source: "area",
      paint: { "line-color": "#f6f7f3", "line-width": 4.5, "line-opacity": 0.85 },
    });
    m.addLayer({
      id: "area-line",
      type: "line",
      source: "area",
      // Solid, not dashed: a traced ring has many short segments and MapLibre
      // draws a dash per segment, which turns the outline into chevrons.
      paint: { "line-color": "#b02063", "line-width": 2, "line-opacity": 0.95 },
    });

    m.addSource("vertices", { type: "geojson", data: empty() as never });
    m.addLayer({
      id: "vertices",
      type: "circle",
      source: "vertices",
      paint: {
        // 11 px across: big enough to aim at from a trackpad, still small
        // next to the ~24 handles a traced ring keeps.
        "circle-radius": 5.5,
        "circle-color": "#f6f7f3",
        "circle-stroke-width": 2,
        "circle-stroke-color": "#b02063",
      },
    });
  }, []);

  const loadShapes = useCallback(async () => {
    const m = map.current;
    const datasetId = selectedRef.current;
    if (!m || datasetId === null) return;
    const b = m.getBounds();
    try {
      const view = await mapShapes(
        datasetId,
        [b.getWest(), b.getSouth(), b.getEast(), b.getNorth()],
        m.getZoom(),
      );
      setFeatureData(view.collection);
      setViewInfo({
        matched: view.matched,
        returned: view.returned,
        truncated: view.truncated,
      });
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    }
  }, [setFeatureData]);

  const openFeature = useCallback(async (featureId: number) => {
    try {
      setDetail(await featureDetail(featureId));
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    }
  }, []);

  useEffect(() => {
    if (!container.current || map.current) return;
    const m = new maplibregl.Map({
      container: container.current,
      center: [-1.5, 53.4],
      zoom: 6,
      attributionControl: { compact: true },
      // Shift+drag traces the drawn outline, so MapLibre's Shift+drag box zoom
      // would sit on the same gesture. Nothing here needs a box zoom.
      boxZoom: false,
      // A trackpad click drifts a few pixels, and MapLibre's 3 px default turns
      // that into a pan, which moves the map out from under the corner the click
      // was meant to place. The map's tolerance matches the click test, so the
      // same press is a click on both sides of the gesture.
      clickTolerance: CLICK_SLOP_PX,
      // A base map is a whole style here, so the first one comes from the same
      // place every switch does.
      style: styleFor(basemapRef.current),
    });
    map.current = m;
    appliedStyle.current = basemapRef.current;

    // The canvas is the map's keyboard surface. MapLibre already pans with the
    // arrow keys and zooms with +/- once it has focus; it just had no name and
    // no focus ring of its own.
    const canvas = m.getCanvas();
    canvas.setAttribute("tabindex", "0");
    canvas.setAttribute(
      "aria-label",
      "Area map. Use the arrow keys to pan and plus or minus to zoom.",
    );

    // Every style load, including the first and every base-map switch: the
    // sources a style owns went with the style that owned them.
    m.on("style.load", () => {
      addOverlays(m);
      // Here, not on `load`: that waits for a complete first frame, which a slow
      // or offline start can postpone past the first session write, and then the
      // zoom is never recorded at all. The transform has a zoom as soon as the
      // style is parsed.
      setZoom(m.getZoom());
      const step = graticuleStep(m.getZoom());
      gridStep.current = step;
      (m.getSource("grid") as maplibregl.GeoJSONSource | undefined)?.setData(
        graticule(m.getBounds(), step) as never,
      );
      if (basemapRef.current === "offline") {
        m.setLayoutProperty("grid", "visibility", "visible");
      }
      setMapReady(true);
      setStyleEpoch((n) => n + 1);
    });

    // Survey chrome: a scale bar, the pointer's position and a graticule that
    // follows the zoom. All three answer "where am I and how big is this?",
    // which is the question an area export starts with.
    let frame = 0;
    const paintChrome = () => {
      frame = 0;
      const scale = scaleFor(m);
      if (scaleLine.current) scaleLine.current.style.width = `${scale.px}px`;
      if (scaleLabel.current) scaleLabel.current.textContent = scale.label;
      const step = graticuleStep(m.getZoom());
      if (step !== gridStep.current) {
        gridStep.current = step;
        const grid = m.getSource("grid") as maplibregl.GeoJSONSource | undefined;
        grid?.setData(graticule(m.getBounds(), step) as never);
      }
    };
    const scheduleChrome = () => {
      if (frame === 0) frame = requestAnimationFrame(paintChrome);
    };
    m.on("load", () => {
      const grid = m.getSource("grid") as maplibregl.GeoJSONSource | undefined;
      grid?.setData(graticule(m.getBounds(), gridStep.current) as never);
      scheduleChrome();
    });
    m.on("move", scheduleChrome);
    m.on("zoom", scheduleChrome);
    // The end of a zoom, not every frame of one: this is what the session file
    // needs, and it costs one render per gesture.
    m.on("zoomend", () => setZoom(m.getZoom()));
    m.on("mousemove", (e) => {
      if (cursorCoords.current) {
        cursorCoords.current.textContent = formatCoordinates({
          lat: e.lngLat.lat,
          lon: e.lngLat.lng,
        });
      }
    });
    m.on("mouseout", () => {
      if (cursorCoords.current) cursorCoords.current.textContent = "—";
    });
    scheduleChrome();

    // Drawing shares the left button with the map, so a plain drag stays
    // MapLibre's and pans. A press on a corner handle picks that corner up,
    // Shift+drag traces the outline, and a click that never moved leaves one
    // corner. Both borrowed gestures hand the drag straight back.
    m.on("mousedown", (e) => {
      if (modeRef.current !== "draw" || e.originalEvent.button !== 0) return;
      const handle = vertexAt(m, e.point);
      if (handle !== null) {
        draggingVertex.current = handle;
        m.dragPan.disable();
        return;
      }
      // The panel arms tracing, because holding Shift while dragging is awkward
      // on a trackpad; Shift still works for a quick one-off outline.
      if (!traceArmedRef.current && !e.originalEvent.shiftKey) {
        // Left alone the press pans; the click that ends it may leave a corner.
        pressPoint.current = e.point;
        return;
      }
      tracing.current = true;
      traceAdded.current = false;
      // An armed press that never moves is still a click, so it leaves one corner.
      pressPoint.current = e.point;
      lastTracePoint.current = e.point;
      m.dragPan.disable();
    });

    m.on("mousemove", (e) => {
      if (modeRef.current !== "draw") return;
      const vertex = draggingVertex.current;
      if (vertex !== null) {
        setRing((r) => r.map((p, i) => (i === vertex ? [e.lngLat.lng, e.lngLat.lat] : p)));
        return;
      }
      if (tracing.current) {
        const last = lastTracePoint.current;
        if (last !== null && last.dist(e.point) < TRACE_STEP_PX) return;
        lastTracePoint.current = e.point;
        traceAdded.current = true;
        setRing((r) =>
          r.length >= MAX_TRACE_POINTS ? r : [...r, [e.lngLat.lng, e.lngLat.lat]],
        );
        return;
      }
      // The cursor belongs to the hover handler below, which has to test the
      // corner handles as well as the features.
    });

    // A placemark under the pointer opens the inspector, and nothing said so —
    // the cursor stayed a grab hand right up to the click. `queryRenderedFeatures`
    // at a point only tests the tiles already drawn, so this is the same cost as
    // the click it advertises. It runs in draw mode too: clicking a pipe is how
    // you read it mid-outline, and the pointer says so before the click.
    let hoverId: number | null = null;
    const clearHover = () => {
      if (hoverId !== null) {
        m.setFeatureState({ source: "features", id: hoverId }, { hover: false });
      }
      hoverId = null;
    };
    m.on("mousemove", (e) => {
      // Mid-drag the map owns the cursor: it is grabbing, not offering a click.
      if (e.originalEvent.buttons !== 0) return;
      if (!m.getLayer("features-fill")) return;
      const hit = m.queryRenderedFeatures(e.point, {
        layers: ["features-points", "features-line", "features-edge", "mark-dot", "mark-name"],
      });
      // A corner handle outranks a feature: dragging it moves a corner, which is
      // a different gesture from the click that would open the feature.
      const overHandle = modeRef.current === "draw" && vertexAt(m, e.point) !== null;
      m.getCanvas().style.cursor = hit.length > 0 || overHandle ? "pointer" : "";
      // Only radius mode highlights a feature on hover; in draw mode the click
      // is what opens it, and a highlighted pipe under the pen is a distraction.
      if (modeRef.current === "draw") return;
      const id = hitFeatureId(hit);
      if (id === hoverId) return;
      if (hoverId !== null) {
        m.setFeatureState({ source: "features", id: hoverId }, { hover: false });
      }
      hoverId = id;
      if (id !== null) {
        m.setFeatureState({ source: "features", id }, { hover: true });
      }
    });
    m.on("mouseout", clearHover);

    // A corner drag and a trace both borrow the drag, so whichever ends them
    // hands panning back. A release outside the window must do the same, or the
    // map would stay unpannable until the mode changed.
    const endGesture = () => {
      const wasTracing = tracing.current;
      const traced = traceAdded.current;
      if (draggingVertex.current === null && !wasTracing) return;
      draggingVertex.current = null;
      tracing.current = false;
      traceAdded.current = false;
      if (!wasTracing || traced) pressPoint.current = null;
      m.dragPan.enable();
      // The armed pen draws one outline and then hands the drag back to the map.
      if (wasTracing) setTraceArmed(false);
    };
    m.on("mouseup", endGesture);
    window.addEventListener("mouseup", endGesture);

    // A placemark under the click opens the inspector, in **either** mode; empty
    // ground moves the area centre (radius) or leaves a corner (draw).
    //
    // Draw mode used to swallow every click as a corner, so a pipe's details
    // could only be read by leaving draw mode and losing the outline. The
    // features that are hit-tested here are thin: lines, their names and dots,
    // and polygon edges. A pad's interior is not one of them, so drawing across
    // a pad still adds corners and only a deliberate click on a pipe, a name or
    // a dot opens it.
    //
    // A pan or a handle drag can also end in a click, so in draw mode only a
    // press that stayed inside the slop counts. That keeps a drag from leaving
    // corners behind.
    m.on("click", (e) => {
      const pressed = pressPoint.current;
      pressPoint.current = null;
      const hit = m.queryRenderedFeatures(e.point, {
        layers: ["features-points", "features-line", "features-edge", "mark-dot", "mark-name"],
      });
      const feature = hitFeatureId(hit);

      if (modeRef.current === "draw") {
        if (pressed === null || !isClick(pressed, e.point)) return;
        if (feature !== null) {
          void openFeature(feature);
          return;
        }
        setRing((r) => [...r, [e.lngLat.lng, e.lngLat.lat]]);
        return;
      }
      if (feature !== null) {
        void openFeature(feature);
        return;
      }
      setCenter([e.lngLat.lng, e.lngLat.lat]);
    });
    m.on("moveend", () => void loadShapes());

    return () => {
      if (frame !== 0) cancelAnimationFrame(frame);
      window.removeEventListener("mouseup", endGesture);
      m.remove();
      map.current = null;
    };
  }, [loadShapes, openFeature]);

  useEffect(() => {
    modeRef.current = mode;
    if (mode === "circle") {
      setRing([]);
      setTraceArmed(false);
    }
  }, [mode]);

  useEffect(() => {
    centerRef.current = center;
  }, [center]);

  useEffect(() => {
    traceArmedRef.current = traceArmed;
  }, [traceArmed]);

  // Panning is never disabled: in draw mode a plain drag pans, a click leaves a
  // corner and Shift+drag traces, so switching modes cannot leave the map
  // stuck. Leaving draw mode clears any cursor a corner handle set.
  useEffect(() => {
    const m = map.current;
    if (!m || !mapReady) return;
    m.dragPan.enable();
    if (mode !== "draw") m.getCanvas().style.cursor = "";
  }, [mode, mapReady]);

  // A base map here is a whole style, not a layer on top of one: switching
  // replaces the style, and with it every source and layer we added. That is
  // why the overlays are re-added on `style.load` and the data is re-applied
  // from `styleEpoch` rather than from the state that has not changed.
  useEffect(() => {
    const m = map.current;
    if (!m || !mapReady) return;
    if (appliedStyle.current !== basemap) {
      appliedStyle.current = basemap;
      m.setStyle(styleFor(basemap));
    }
    // The grid is ours in every style; only the offline base map shows it.
    if (m.getLayer("grid")) {
      m.setLayoutProperty("grid", "visibility", basemap === "offline" ? "visible" : "none");
    }
  }, [basemap, mapReady]);

  // Corner handles, so a placed point can be picked up and moved.
  useEffect(() => {
    if (!mapReady) return;
    // A traced ring can hold hundreds of points; drawing a handle for each one
    // collapses them into a chain, so handles are thinned to about two dozen.
    // The handle still carries its real index, so it moves that exact vertex.
    const stride = Math.max(1, Math.ceil(ring.length / 24));
    setSource("vertices", {
      type: "FeatureCollection",
      features:
        mode === "draw"
          ? ring.flatMap((p, index) =>
              index % stride === 0
                ? [
                    {
                      type: "Feature",
                      properties: { index },
                      geometry: { type: "Point", coordinates: p },
                    },
                  ]
                : [],
            )
          : [],
    });
  }, [ring, mode, mapReady, styleEpoch, setSource]);

  // The selection outline follows the fields, the slider and the drawn ring.
  useEffect(() => {
    if (!mapReady) return;
    const shape =
      mode === "draw"
        ? polygonOf(ring)
        : {
            type: "FeatureCollection" as const,
            features: [
              {
                type: "Feature",
                properties: {},
                geometry: {
                  type: "Polygon",
                  coordinates: [ringOf(center[0], center[1], radius)],
                },
              },
            ],
          };
    setSource("area", shape ?? empty());
  }, [mode, ring, center, radius, mapReady, styleEpoch, setSource]);

  // Features belong to the style that holds their layer, so a base-map switch
  // has to ask for them again.
  useEffect(() => {
    if (!mapReady) return;
    void loadShapes();
  }, [styleEpoch, mapReady, loadShapes]);

  useEffect(() => {
    if (selected === null) {
      lastSelected.current = null;
      // A table of a file that is no longer open has nothing to show, and
      // re-appearing when another file is opened was never asked for.
      setExploreOpen(false);
      return;
    }
    selectedRef.current = selected;
    // A re-read of the dataset list (after an import or a delete) is not a
    // reason to move the map; only a new selection is.
    const fresh = lastSelected.current !== selected;
    lastSelected.current = selected;
    if (fresh) {
      setDetail(null);
      const dataset = datasets.find((d) => d.id === selected);
      const m = map.current;
      // A saved view outranks the dataset's bounds: fitting here is what used to
      // throw away the zoom the session had just restored.
      if (dataset?.bounds && m && restoredView === null) {
        const [w, s, e, n] = dataset.bounds;
        m.fitBounds(
          [
            [w, s],
            [e, n],
          ],
          { padding: 60, duration: 0 },
        );
        // A circle left over the last file measures nothing in this one, and a
        // readout saying "0 features" on a file full of them reads as broken.
        // Opening a file puts the area on its ground.
        const [lon, lat] = centerRef.current;
        if (lon < w || lon > e || lat < s || lat > n) {
          setCenter([(w + e) / 2, (s + n) / 2]);
        }
      }
    }
    void loadShapes();
  }, [selected, datasets, loadShapes, restoredView]);

  const area: AreaSpec =
    mode === "draw"
      ? { kind: "polygon", ring }
      : { kind: "circle", lon: center[0], lat: center[1], radiusM: radius };

  const areaReady =
    mode === "circle" || (ring.length >= 3 && area.kind === "polygon");

  // Preview is the whole point: know before writing.
  useEffect(() => {
    if (selected === null || !areaReady) {
      previewToken.current += 1;
      setPreview(null);
      return;
    }
    const id = selected;
    const spec = area;
    const token = ++previewToken.current;
    const timer = window.setTimeout(async () => {
      try {
        const next = await prepareExport(id, spec);
        // A newer area has been measured since: this count describes a shape
        // that is no longer on the map.
        if (previewToken.current === token) setPreview(next);
      } catch (e) {
        if (previewToken.current === token) {
          setPreview(null);
          setStatus(e instanceof Error ? e.message : String(e));
        }
      }
    }, 250);
    return () => window.clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selected, areaReady, mode, center, radius, ring]);

  // Only one long operation runs at a time, so both kinds share one bar.
  useEffect(() => {
    const subscription = onProgress(setProgress);
    return () => {
      void subscription.then((unlisten) => unlisten?.());
    };
  }, []);

  // Pick up where the last run left off. A failed read is silent: defaults are
  // a perfectly good start.
  useEffect(() => {
    void (async () => {
      if (!isDesktop) return;
      try {
        const [s, list, currentSettings] = await Promise.all([
          sessionGet(),
          areasGet(),
          settingsGet(),
        ]);
        setSavedAreas(list);
        setSettings(currentSettings);
        if (!s) return;
        // Restored, not fitted: the map exists later, and applies this once.
        if (s.zoom !== null || s.center !== null) {
          setRestoredView({ center: s.center, zoom: s.zoom });
        }
        if (s.center) setCenter(s.center);
        if (s.radius_m !== null) setRadius(s.radius_m);
        if (s.mode === "circle" || s.mode === "draw") setMode(s.mode);
        if (s.ring.length >= 3) setRing(s.ring);
        setClip(s.clip);
        if (s.basemap === "street" || s.basemap === "satellite" || s.basemap === "offline") {
          setBasemap(s.basemap);
        }
        if (s.dataset_id !== null) setSelected(s.dataset_id);
      } catch (e) {
        setStatus(e instanceof Error ? e.message : String(e));
      }
    })();
  }, []);

  // The saved view lands once, when the map exists: the zoom and the centre
  // together, because the map is created at its default position.
  useEffect(() => {
    if (!mapReady || restoredView === null) return;
    const m = map.current;
    if (m) {
      m.jumpTo({
        center: restoredView.center ?? (m.getCenter().toArray() as [number, number]),
        zoom: restoredView.zoom ?? m.getZoom(),
      });
      setZoom(m.getZoom());
    }
    setRestoredView(null);
  }, [mapReady, restoredView]);

  // Write the session as the user moves, debounced so a drag is one write.
  useEffect(() => {
    if (!isDesktop || !mapReady || zoom === null) return;
    const session: Session = {
      dataset_id: selected,
      center,
      zoom,
      radius_m: radius,
      mode,
      ring,
      clip,
      basemap,
      // Written so an older session file still reads, though nothing reads them
      // back any more: the units are fixed.
      length_unit: LENGTH_UNIT,
      area_unit: AREA_UNIT,
    };
    const timer = window.setTimeout(() => {
      void sessionPut(session).catch((e) =>
        setStatus(e instanceof Error ? e.message : String(e)),
      );
    }, 700);
    return () => window.clearTimeout(timer);
  }, [selected, center, radius, mode, ring, clip, basemap, mapReady, zoom]);

  const onSaveArea = async () => {
    if (selected === null || !areaReady) return;
    try {
      const list = await areasAdd(
        areaName,
        selected,
        datasets.find((d) => d.id === selected)?.name ?? null,
        area,
      );
      setSavedAreas(list);
      setAreaName("");
      setStatus(`Saved area "${list[0]?.name ?? "area"}".`);
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    }
  };

  const applyArea = (saved: SavedArea) => {
    const shape = saved.shape;
    if (saved.dataset_id !== null && datasets.some((d) => d.id === saved.dataset_id)) {
      setSelected(saved.dataset_id);
    }
    if (shape.kind === "polygon" && shape.ring.length >= 3) {
      setMode("draw");
      setRing(shape.ring);
    } else {
      setMode("circle");
      setCenter([shape.lon, shape.lat]);
      setRadius(clampRadius(shape.radius_m > 0 ? shape.radius_m : 2_000));
      map.current?.flyTo({ center: [shape.lon, shape.lat], zoom: 14, duration: 500 });
    }
  };

  const removeArea = async (id: string) => {
    try {
      setSavedAreas(await areasDelete(id));
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    }
  };

  const onChangeRoot = async () => {
    try {
      const next = await chooseStorageRoot();
      if (next) {
        setSettings(next);
        setStatus("Library location saved — restart GeoPoint to open it.");
      }
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    }
  };

  const onDefaultRoot = async () => {
    try {
      const next = await useDefaultStorageRoot();
      if (next) {
        setSettings(next);
        setStatus("Library location reset to the default — restart GeoPoint to apply.");
      }
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    }
  };

  const onDiagnose = async () => {
    setDiagBusy(true);
    setStatus(null);
    try {
      setDiag(await diagnostics());
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    } finally {
      setDiagBusy(false);
    }
  };

  const onSaveDiagnostics = async () => {
    setDiagBusy(true);
    try {
      setDiag(await saveDiagnostics());
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    } finally {
      setDiagBusy(false);
    }
  };

  const onCopyDiagnostics = async () => {
    if (!diag) return;
    try {
      await navigator.clipboard.writeText(diag.report);
      setStatus("Diagnostics copied to the clipboard.");
    } catch {
      setStatus("Could not copy — save the report file instead.");
    }
  };

  const onOpenFolder = async (which: "data" | "logs") => {
    try {
      const path = await openFolder(which);
      if (path) setStatus(`Opened ${path}`);
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    }
  };

  const onCsv = async () => {
    if (selected === null) return;
    setBusy("Preparing the table…");
    setStatus(null);
    try {
      const out = await exportAreaCsv(selected, area);
      if (out) setStatus(`Wrote ${out.rows.toLocaleString()} rows to ${out.output}`);
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(null);
    }
  };

  const onSummary = async () => {
    if (selected === null) return;
    setBusy("Writing the summary…");
    setStatus(null);
    try {
      const out = await exportAreaSummary(selected, area);
      if (out) {
        setStatus(
          `Wrote a summary of ${out.features.toLocaleString()} features to ${out.output}`,
        );
      }
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(null);
    }
  };

  const onPdf = async () => {
    if (selected === null) return;
    setBusy("Writing the PDF report…");
    setStatus(null);
    try {
      const out = await exportAreaPdf(selected, area);
      if (out) {
        setStatus(
          `Wrote a ${out.pages}-page report of ${out.features.toLocaleString()} features to ${out.output}`,
        );
      }
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(null);
    }
  };

  const onXlsx = async () => {
    if (selected === null) return;
    setBusy("Writing the workbook…");
    setStatus(null);
    try {
      const out = await exportAreaXlsx(selected, area);
      if (out) {
        setStatus(
          `Wrote ${out.features.toLocaleString()} features, ${out.attributes.toLocaleString()} attributes and ${out.folders.toLocaleString()} folders across ${out.sheets.length} sheets to ${out.output}`,
        );
      }
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(null);
    }
  };

  const zoomToFeature = (d: FeatureDetail) => {
    const m = map.current;
    if (!m) return;
    if (d.bbox) {
      const [w, s, e, n] = d.bbox;
      if (Math.abs(e - w) < 1e-9 && Math.abs(n - s) < 1e-9) {
        m.flyTo({ center: [w, s], zoom: 17, duration: 500 });
      } else {
        m.fitBounds(
          [
            [w, s],
            [e, n],
          ],
          { padding: 80, duration: 500, maxZoom: 18 },
        );
      }
    } else if (d.centroid) {
      m.flyTo({ center: d.centroid, zoom: 15, duration: 500 });
    }
  };

  /** Open a feature from the explorer: same inspector, plus a fly-to. */
  // The clipboard is a convenience, not a promise: say so when it is refused.
  const copyCoordinates = async (point: [number, number]) => {
    try {
      await navigator.clipboard.writeText(
        formatCoordinates({ lat: point[1], lon: point[0] }),
      );
      setStatus("Coordinates copied.");
    } catch {
      setStatus("This window does not allow clipboard access.");
    }
  };

  const openFromExplorer = async (id: number) => {
    try {
      const d = await featureDetail(id);
      setDetail(d);
      zoomToFeature(d);
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    }
  };

  // A new dataset has different folders and types, so the filters that named
  // the old ones cannot stay applied. Search results are bound to the dataset
  // they were found in — including one that has just been deleted — so they go
  // at the same moment.
  useEffect(() => {
    setExploreOffset(0);
    setExploreType("");
    setExploreFolder("");
    clearSearch();
  }, [selected, clearSearch]);

  // The explorer reads one page at a time from the index, so browsing a 100k
  // dataset costs the same as a small one. Typing waits, as name search does.
  useEffect(() => {
    if (!exploreOpen || selected === null) {
      setExplorePage(null);
      return;
    }
    const id = selected;
    const timer = window.setTimeout(async () => {
      try {
        setExplorePage(
          await loadExplorerPage({
            datasetId: id,
            text: exploreText.trim() || null,
            geomType: exploreType || null,
            folder: exploreFolder || null,
            sort: exploreSort,
            descending: exploreDesc,
            limit: EXPLORE_PAGE,
            offset: exploreOffset,
          }),
        );
      } catch (e) {
        setStatus(e instanceof Error ? e.message : String(e));
      }
    }, 150);
    return () => window.clearTimeout(timer);
  }, [
    exploreOpen,
    selected,
    exploreText,
    exploreType,
    exploreFolder,
    exploreSort,
    exploreDesc,
    exploreOffset,
  ]);

  // Only values the dataset really has are offered, so no filter can be a
  // guess that returns nothing.
  useEffect(() => {
    if (!exploreOpen || selected === null) return;
    let live = true;
    void explorerFacets(selected)
      .then((found) => {
        if (live) setFacets(found);
      })
      .catch((e) => setStatus(e instanceof Error ? e.message : String(e)));
    return () => {
      live = false;
    };
  }, [exploreOpen, selected]);

  // Typed coordinates set exactly the centre a click sets, so the preview and
  // the export cannot describe two different areas.
  const applyCoordinates = () => {
    const found = parseCoordinates(coordText);
    if (!found.ok) {
      setCoordError(found.error);
      return;
    }
    setCoordError(null);
    setMode("circle");
    setCenter([found.value.lon, found.value.lat]);
    map.current?.flyTo({
      center: [found.value.lon, found.value.lat],
      zoom: 14,
      duration: 500,
    });
  };

  // The radius slider runs on exact metres so a preset can sit on its own
  // value; with step="any" its arrow keys would otherwise jump (max−min)/100,
  // about 499 m, so keep the familiar 100 m nudge.
  const nudgeRadius = (event: ReactKeyboardEvent<HTMLInputElement>) => {
    const delta =
      event.key === "ArrowLeft" || event.key === "ArrowDown"
        ? -100
        : event.key === "ArrowRight" || event.key === "ArrowUp"
          ? 100
          : 0;
    if (delta === 0) return;
    event.preventDefault();
    setRadius((r) => clampRadius(r + delta));
  };

  // The three typed numbers in the Area panel, each clamped to the range the
  // control beside it describes.
  const radiusField = useNumberField(lengthFromSi(radius, LENGTH_UNIT), (miles) =>
    setRadius(clampRadius(lengthInSi(miles, LENGTH_UNIT))),
  );
  const lonField = useNumberField(center[0], (lon) => setCenter([clampLon(lon), center[1]]), 6);
  const latField = useNumberField(center[1], (lat) => setCenter([center[0], clampLat(lat)]), 6);

  // One deliberate search. The provider is rate-limited and cached in Rust, so
  // repeating a result set costs nothing and two presses cannot exceed 1 req/s.
  /**
   * One search for the box at the top of the Area panel: the loaded KMZ first,
   * then the address service.
   *
   * It used to be address-only, so typing the name of a pad or a pipeline — the
   * thing this window is about — answered "no place found" even when that
   * feature was already on the map. The KMZ answer comes first because it is
   * local, instant, and needs no network at all.
   */
  const findPlace = async () => {
    const text = addrText.trim();
    if (text === "" || addrBusy) return;
    searchText.current = text;
    setAddrBusy(true);
    setAddrError(null);
    setAddrEmpty(null);
    setAddrNotice(null);
    setFeatureHits([]);
    setAddrResults([]);
    setAddrAttribution(null);
    try {
      let inKmz: SearchHit[] = [];
      if (selected !== null) {
        try {
          inKmz = await searchFeatures(selected, text, 8);
        } catch (e) {
          if (searchText.current === text) {
            setAddrError(e instanceof Error ? e.message : String(e));
          }
        }
        // The box was emptied, retyped or the dataset changed while the index
        // was being read: this answer is no longer wanted.
        if (searchText.current !== text) return;
        setFeatureHits(inKmz);
      }
      // The browser demo has no address service behind it.
      if (!isDesktop) {
        setAddrEmpty(inKmz.length === 0 ? text : null);
        return;
      }
      // The address half is the only part of this that needs a connection, so
      // its failure cannot be allowed to take the KMZ results with it — and the
      // provider's own text is not something a reader can do anything with.
      let found: AddressSearch | null = null;
      try {
        found = await searchAddress(text, 5);
      } catch (e) {
        if (searchText.current !== text) return;
        const raw = e instanceof Error ? e.message : String(e);
        setAddrNotice(addressNotice(raw, inKmz.length));
        // The sentence is for the reader; what the provider actually said goes
        // to the session log, where someone fixing it can still find it.
        const at = new Date().toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
        setLog((prev) => [{ at, text: `Address lookup failed: ${raw}` }, ...prev].slice(0, 20));
      }
      if (found === null) return;
      if (searchText.current !== text) return;
      setAddrResults(found.results);
      setAddrAttribution(found.attribution);
      setAddrEmpty(inKmz.length === 0 && found.results.length === 0 ? text : null);
    } catch (e) {
      if (searchText.current === text) {
        setAddrError(e instanceof Error ? e.message : String(e));
      }
    } finally {
      setAddrBusy(false);
    }
  };

  // A found place becomes the same centre a map click sets — in radius mode.
  // It used to switch modes first, so picking an address threw away an outline
  // being drawn, which is the bug the feature hits had.
  const goToAddress = (place: AddressResult) => {
    if (modeRef.current === "circle") setCenter([place.lon, place.lat]);
    map.current?.flyTo({ center: [place.lon, place.lat], zoom: 14, duration: 600 });
  };

  /**
   * A search hit becomes the map's subject: the inspector opens on it and the
   * map goes to it, whether or not it has a centroid.
   *
   * This used to switch to radius mode first, so looking a feature up threw away
   * a drawn outline — the opposite of what a search should cost.
   */
  const goToHit = (hit: SearchHit) => {
    void openFeature(hit.id);
    if (hit.lon === null || hit.lat === null) return;
    if (modeRef.current === "circle") setCenter([hit.lon, hit.lat]);
    map.current?.flyTo({ center: [hit.lon, hit.lat], zoom: 14, duration: 600 });
  };

  const refreshDatasets = async () => {
    try {
      const list = await listDatasets();
      setDatasets(list);
      setStorage(await storageStats());
      setSelected((current) => {
        if (list.length === 0) return null;
        if (current !== null && list.some((d) => d.id === current)) return current;
        return list[0].id;
      });
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    }
  };

  useEffect(() => {
    void refreshDatasets();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const onImport = async () => {
    setBusy("Importing…");
    setProgress(null);
    setStatus(null);
    try {
      const imported = await importKmz();
      if (imported) {
        setStatus(
          `${imported.deduplicated ? "Already imported" : "Imported"} ${imported.name}: ` +
            `${imported.features.toLocaleString()} features in ${imported.folders} folders`,
        );
        await refreshDatasets();
        setSelected(imported.dataset_id);
      }
    } catch (e) {
      const message = e instanceof Error ? e.message : String(e);
      setStatus(message === "cancelled" ? "Import cancelled." : message);
    } finally {
      setBusy(null);
      setProgress(null);
    }
  };

  const onDelete = async (dataset: Dataset) => {
    if (!isDesktop || busy !== null) return;
    const proceed = await askConfirm(
      `Remove "${dataset.name}" from the library?\n\n` +
        "The stored original KMZ is kept, so it can be indexed again later.",
      "Remove from library",
    );
    if (!proceed) return;
    const dropOriginal =
      dataset.archive_bytes > 0 &&
      (await askConfirm(
        `Also delete the stored original (${formatBytes(dataset.archive_bytes)})?\n\n` +
          "Cancel keeps it, and that is the safer choice.",
        "Delete the stored copy too?",
      ));
    setBusy("Removing…");
    setStatus(null);
    try {
      await deleteDataset(dataset.id, dropOriginal);
      if (selected === dataset.id) {
        selectedRef.current = null;
        setSelected(null);
        setPreview(null);
        setResult(null);
        setDetail(null);
        setViewInfo(null);
        setFeatureData(empty());
      }
      setStatus(
        `Removed ${dataset.name}` +
          (dropOriginal
            ? " and its stored original."
            : "; the stored original is still there."),
      );
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    } finally {
      // The list is re-read whatever happened, so a failed delete puts the row
      // back instead of leaving the panel claiming something that is not true.
      await refreshDatasets();
      setBusy(null);
    }
  };

  const onExport = async () => {
    if (selected === null) return;
    setBusy("Exporting…");
    setProgress(null);
    setStatus(null);
    setResult(null);
    try {
      const out = await exportArea(selected, area, clip);
      if (out) {
        setResult(out);
        setStatus(
          `Saved ${tally(out.features, "feature", "features")} to ${out.output}` +
            (out.validation_ok ? "" : " — but it could not be re-opened"),
        );
      }
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(null);
      setProgress(null);
    }
  };

  // One way to order the explorer, whether the pointer is on a column header
  // or the sort picker: a click on the active column flips the direction.
  const sortBy = (key: ExplorerSort) => {
    setExploreOffset(0);
    if (exploreSort === key) {
      setExploreDesc((v) => !v);
    } else {
      setExploreSort(key);
      setExploreDesc(false);
    }
  };
  const sortMark = (key: ExplorerSort) =>
    exploreSort === key ? (exploreDesc ? " \u2193" : " \u2191") : "";
  const ariaSort = (key: ExplorerSort): "ascending" | "descending" | "none" =>
    exploreSort === key ? (exploreDesc ? "descending" : "ascending") : "none";

  // A message that never clears is a message nobody reads twice.
  useEffect(() => {
    if (!status) return;
    const timer = setTimeout(() => setStatus(null), 9_000);
    return () => clearTimeout(timer);
  }, [status]);

  // Every message is kept for the session, newest first, skipping repeats.
  useEffect(() => {
    if (!status) return;
    const at = new Date().toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
    setLog((prev) =>
      prev[0]?.text === status ? prev : [{ at, text: status }, ...prev].slice(0, 20),
    );
  }, [status]);

  // The export section sits below the fold of a 768 px window, so the answer to
  // "where did my file go" is scrolled to the moment there is one.
  useEffect(() => {
    if (!result) return;
    resultRef.current?.scrollIntoView({ block: "nearest", behavior: "smooth" });
  }, [result]);

  // Escape closes whatever is covering the map, newest first.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      if (detail) setDetail(null);
      else if (exploreOpen) setExploreOpen(false);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [detail, exploreOpen]);

  const current = datasets.find((d) => d.id === selected);
  // One short, true sentence under the readout when there is no count yet.
  const noAreaReason = !current
    ? "Import a KMZ to begin"
    : !areaReady
      ? "Add at least three corners"
      : "Measuring the area…";
  const percent = progress ? progressPercent(progress) : null;

  return (
    <div className="app">
      <aside className="panel">
        <header className="brand">
          <div>
            <h1>GeoPoint</h1>
            <p>Export the KMZ for an area</p>
          </div>
          {/* With nothing open the start panel below carries the import: one
              control per state, and the filled one is always the next thing to
              do. */}
          {current && (
            <button
              className="ghost small"
              onClick={onImport}
              disabled={!isDesktop || busy !== null}
            >
              Import KMZ…
            </button>
          )}
        </header>

        <nav className="tabs" role="tablist" aria-label="Panel">
          <button
            role="tab"
            id="tab-area"
            aria-selected={tab === "area"}
            aria-controls="pane-area"
            className={tab === "area" ? "tab on" : "tab"}
            onClick={() => setTab("area")}
          >
            Area
          </button>
          <button
            role="tab"
            id="tab-files"
            aria-selected={tab === "files"}
            aria-controls="pane-files"
            className={tab === "files" ? "tab on" : "tab"}
            onClick={() => setTab("files")}
          >
            Files
          </button>
        </nav>

        {/* Which KMZ the area is being cut from. It decides everything on both
            tabs and used to be readable only on the second one, so it sits
            under the tabs, belonging to neither.

            With nothing open it becomes the first-run panel instead: the four
            steps of the job in the order they happen, and the filled button
            that starts it. It leaves with the first import — after that the
            panel's own controls say what to do, and a standing checklist would
            be a tutorial nobody asked for. */}
        {!current ? (
          <section className="start">
            <h2>No KMZ open yet</h2>
            <ol className="steps">
              <li>
                <strong>Import the KMZ</strong> you were sent — every feature in it lands on
                the map.
              </li>
              <li>
                <strong>Find the place</strong> by name or address, or click the map.
              </li>
              <li>
                <strong>Shape the area</strong> with a radius, or draw round it.
              </li>
              <li>
                <strong>Export</strong> a KMZ holding only what is inside the area.
              </li>
            </ol>
            {isDesktop ? (
              <button className="primary" onClick={onImport} disabled={busy !== null}>
                Import KMZ…
              </button>
            ) : (
              <p className="hint">Import and export need the desktop app.</p>
            )}
          </section>
        ) : (
          <div className="context">
            <div className="context-what">
              <span>Working in</span>
              <strong className="break">{current.name}</strong>
              <span className="context-meta">
                {current.features.toLocaleString()} features · {current.folders} folders
              </span>
            </div>
            {tab === "area" && (
              <button className="link" onClick={() => setTab("files")} title="Open the KMZ files tab">
                Change
              </button>
            )}
          </div>
        )}

        <div
          className="pane"
          id="pane-area"
          role="tabpanel"
          aria-labelledby="tab-area"
          hidden={tab !== "area"}
        >
        <section>
          <h2>Find a place</h2>
          {/* One search, above the mode switch: it behaves the same whether a
              radius is being placed or an outline drawn, so it belongs to
              neither branch. It is the only search in the window. */}
          <label>
            Search
            <div className="search-row">
              <input
                type="search"
                placeholder="Pipeline, pad or address"
                value={addrText}
                onChange={(e) => {
                  const text = e.target.value;
                  setAddrText(text);
                  // An emptied box has no result to show: the list is about the
                  // text that produced it.
                  if (text.trim() === "") {
                    clearSearch();
                  } else {
                    // A message about the old text is about the old text.
                    setAddrEmpty(null);
                    setAddrNotice(null);
                  }
                }}
                onKeyDown={(e) => {
                  if (e.key === "Enter") void findPlace();
                }}
                disabled={addrBusy}
              />
              <button
                className="ghost"
                onClick={() => void findPlace()}
                disabled={addrBusy || addrText.trim() === ""}
              >
                {addrBusy ? "…" : "Find"}
              </button>
              {(addrText.trim() !== "" ||
                featureHits.length > 0 ||
                addrResults.length > 0 ||
                addrEmpty !== null ||
                addrNotice !== null) && (
                <button
                  className="ghost"
                  onClick={() => {
                    setAddrText("");
                    clearSearch();
                  }}
                  title="Empty the search box and its results"
                >
                  Clear
                </button>
              )}
            </div>
          </label>
          <p className="hint">
            {current
              ? "Looks in this KMZ first, then in addresses."
              : "No KMZ is open, so this looks in addresses only."}
          </p>
          {addrError !== null && (
            <p className="coord-error" role="alert">
              {addrError}
            </p>
          )}
          {addrEmpty !== null && (
            <p className="coord-error" role="alert">
              Nothing in this KMZ and no address matches “{addrEmpty}”. Check the spelling, or click
              the place on the map.
            </p>
          )}
          {addrNotice !== null && (
            <p className="coord-error" role="status">
              {addrNotice}
            </p>
          )}
          {featureHits.length > 0 && (
            <div className="addr-results">
              <p className="hint">In this KMZ</p>
              <ul className="hits">
                {featureHits.map((hit) => (
                  <li key={`feature-${hit.id}`}>
                    <button className="hit" onClick={() => goToHit(hit)}>
                      <strong>{hit.name ?? "(no name)"}</strong>
                      <span>{hit.folder ?? "feature"} — click to open it</span>
                    </button>
                  </li>
                ))}
              </ul>
            </div>
          )}
          {addrResults.length > 0 && (
            <div className="addr-results">
              {featureHits.length > 0 && <p className="hint">Addresses</p>}
              <ul className="hits">
                {addrResults.map((place) => (
                  <li key={`${place.lat},${place.lon},${place.display_name}`}>
                    <button className="hit" onClick={() => goToAddress(place)}>
                      {place.display_name}
                      <span>{place.kind ?? "place"} — click to centre here</span>
                    </button>
                  </li>
                ))}
              </ul>
            </div>
          )}
          {addrAttribution !== null && <p className="attribution">{addrAttribution}</p>}
        </section>

        {/* Hidden with nothing open: a slider and four sizes that cannot measure
            anything are not a preview, they are a puzzle. The section arrives
            with the file it measures. */}
        {current && (
        <section>
          {/* The second half of the job, behind its own rule: a reader scanning
              the panel should not have to work out where searching stops and
              sizing starts. */}
          <div className="section-head">
            <h2>Shape the area</h2>
            {preview && (
              <span className="hint">{preview.features.toLocaleString()} features</span>
            )}
          </div>
          {/* Two shapes, named as shapes. The first used to be called
              `Radius`, which is the size of it — and `Radius` then appeared
              again as the label of the size control right underneath. */}
          <div className="segmented" role="group" aria-label="How to shape the area">
            <button
              className={mode === "circle" ? "seg on" : "seg"}
              onClick={() => setMode("circle")}
            >
              Circle
            </button>
            <button
              className={mode === "draw" ? "seg on" : "seg"}
              onClick={() => setMode("draw")}
            >
              Draw area
            </button>
          </div>

          {mode === "circle" ? (
            <>
              {/* One disclosure holds every typed-centre field, so the panel is
                  the click-and-go path an occasional user needs: search or
                  click the map, pick a size, export. The numbers a surveyor
                  wants live here, one click away, still reading the centre
                  out in the summary. */}
              <details className="exact">
                <summary>
                  Type the centre — {center[1].toFixed(5)}, {center[0].toFixed(5)}
                </summary>
              <label>
                Latitude, longitude
                <div className="coord-row">
                  <input
                    type="text"
                    // The current centre, in the form the field accepts.
                    placeholder={formatCoordinates({ lat: center[1], lon: center[0] })}
                    value={coordText}
                    onChange={(e) => setCoordText(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") applyCoordinates();
                    }}
                    aria-invalid={coordError !== null}
                    aria-describedby={coordError === null ? undefined : "coord-error"}
                  />
                  <button
                    className="ghost"
                    onClick={applyCoordinates}
                    disabled={coordText.trim() === ""}
                  >
                    Go
                  </button>
                </div>
              </label>
              {coordError !== null && (
                <p className="coord-error" id="coord-error" role="alert">
                  {coordError}
                </p>
              )}
                <div className="grid2">
                  <label>
                    Longitude (°)
                    <input type="number" step="0.0001" {...lonField} />
                  </label>
                  <label>
                    Latitude (°)
                    <input type="number" step="0.0001" {...latField} />
                  </label>
                </div>
              </details>
              {/* Four sizes worth one click, round in whatever unit is being
                  read: a quarter mile for an imperial reader, 250 m for a
                  metric one. The slider stays for everything in between. */}
              <div className="presets" role="group" aria-label="Radius presets">
                {radiusPresets(LENGTH_UNIT).map((metres) => (
                  <button
                    key={metres}
                    className={Math.abs(radius - metres) < 1e-6 ? "chip on" : "chip"}
                    aria-pressed={Math.abs(radius - metres) < 1e-6}
                    onClick={() => setRadius(metres)}
                  >
                    {formatLength(metres, LENGTH_UNIT)}
                  </button>
                ))}
              </div>
              <label>
                Radius <span className="label-value">{formatLength(radius, LENGTH_UNIT)}</span>
                <div className="radius">
                  {/* Exact metres, not a 100 m grid: a mile is 1,609.344 m, and
                      a fixed step pulled the thumb to 1,600 and dropped the
                      chip that had just set it. Dragging still lands on a
                      tenth of a metre, which is all the readout shows. */}
                  <input
                    type="range"
                    min={RADIUS_MIN_M}
                    max={RADIUS_MAX_M}
                    step="any"
                    value={radius}
                    onKeyDown={nudgeRadius}
                    onChange={(e) => setRadius(Math.round(Number(e.target.value) * 10) / 10)}
                  />
                  {/* The same unit as the label above, for the first time: the
                      slider counts metres because the index does, and this box
                      converts so nothing in the panel has to be read in two
                      systems at once. Two decimals is a 32 m step, which is as
                      fine as the slider's own readout. */}
                  <input
                    type="number"
                    min={lengthFromSi(RADIUS_MIN_M, LENGTH_UNIT)}
                    max={lengthFromSi(RADIUS_MAX_M, LENGTH_UNIT)}
                    step="0.01"
                    aria-label="Radius in miles"
                    {...radiusField}
                  />
                  <span className="unit">mi</span>
                </div>
              </label>
              <p className="hint">Click the map to move the centre.</p>
            </>
          ) : (
            <>
              <button
                className={traceArmed ? "seg trace-arm on" : "seg trace-arm"}
                aria-pressed={traceArmed}
                onClick={() => setTraceArmed((armed) => !armed)}
              >
                {traceArmed ? "Tracing — drag the map" : "Trace with drag"}
              </button>
              <p className="hint">
                Click empty ground to add a corner — three corners close the outline.
                Shift+drag draws it freehand instead.
              </p>
              <p className="hint">
                Clicking a feature opens it without losing the outline. Drag a corner to move
                it.
              </p>
              <p className="hint">
                {ring.length} point
                {ring.length === 1 ? "" : "s"} so far
                {ring.length < 3 ? " — 3 corners close the outline." : "."}
              </p>
              <div className="row2">
                <button
                  className="ghost"
                  onClick={() => setRing((r) => r.slice(0, -1))}
                  disabled={ring.length === 0}
                >
                  Undo point
                </button>
                <button className="ghost" onClick={() => setRing([])} disabled={ring.length === 0}>
                  Clear
                </button>
              </div>
            </>
          )}

          {/* An option of the export, not of the drawing, but this is the only
              place the area is described, so it sits at the end of it. */}
          {/* Both outcomes are on screen before the box is touched. It used to
              explain itself only once ticked, which is the one moment a reader
              has already had to guess. */}
          <label className="check">
            <input type="checkbox" checked={clip} onChange={(e) => setClip(e.target.checked)} />
            Leave out what crosses the edge
          </label>
          <p className="hint">
            {clip
              ? "Checked, anything crossing the edge is cut off at the line."
              : "Unchecked, anything crossing the edge is kept whole, so the KMZ holds more than the area."}
            {clip && mode === "draw" ? " A drawn outline has to bulge outward all the way round." : ""}
          </p>
        </section>
        )}

        {busy && (
          <section className="progress">
            <div className="progress-head">
              <span>{busy}</span>
              {isDesktop && busy !== null && busy !== "Removing…" && (
                <button
                  type="button"
                  className="link"
                  onClick={() => void cancelOperation()}
                >
                  Cancel
                </button>
              )}
            </div>
            <div className={percent === null ? "bar indeterminate" : "bar"}>
              <div className="fill" style={{ width: `${percent ?? 0}%` }} />
            </div>
            {progress && <span className="hint">{progressLabel(progress)}</span>}
          </section>
        )}
        {result && (
          <section className="result" ref={resultRef}>
            <h2>Last export</h2>
            <p className="hint">
              {tally(result.features, "feature", "features")} ·{" "}
              {tally(result.resources, "linked file", "linked files")} ·{" "}
              {result.validation_ok ? "checked by re-opening it" : "could not be re-opened"}
            </p>
            <p className="hint break">{result.output}</p>
            <div className="row2">
              <button className="ghost" onClick={() => void revealFile(result.output)}>
                Show in folder
              </button>
              <button className="ghost" onClick={() => void openFile(result.output)}>
                Open in Google Earth
              </button>
            </div>
            {/* The KMZ is the job; these are copies of it in other shapes.
                Four Save buttons made a finished export read as a menu, so
                they wait behind one line that says what they are for. */}
            <details className="more-saves">
              <summary>Save a table or report as well…</summary>
              <div className="saves">
                <button
                  className="ghost"
                  onClick={() => void onCsv()}
                  disabled={busy !== null || !areaReady}
                >
                  Spreadsheet (CSV)
                </button>
                <button
                  className="ghost"
                  onClick={() => void onXlsx()}
                  disabled={busy !== null || !areaReady}
                >
                  Excel workbook
                </button>
                <button
                  className="ghost"
                  onClick={() => void onPdf()}
                  disabled={busy !== null || !areaReady}
                >
                  PDF report
                </button>
                <button
                  className="ghost"
                  onClick={() => void onSummary()}
                  disabled={busy !== null || !areaReady}
                >
                  One-page summary
                </button>
              </div>
            </details>
          </section>
        )}
        {result && !result.validation_ok && (
          <ul className="problems">
            {result.mismatches.slice(0, 5).map((m) => (
              <li key={m}>{m}</li>
            ))}
          </ul>
        )}
        {result && result.warnings.length > 0 && (
          <ul className="warnings">
            {result.warnings.slice(0, 5).map((w) => (
              <li key={w}>{w}</li>
            ))}
          </ul>
        )}

        {/* The sheet's key, at the foot of the area tab. Nothing open means no
            features to key. */}
        {current && (
        <p className="legend">
          <span>
            <i className="swatch data" />
            Features in the KMZ
          </span>
          <span>
            <i className="swatch area" />
            Area being exported
          </span>
        </p>
        )}
        </div>

        <div
          className="pane"
          id="pane-files"
          role="tabpanel"
          aria-labelledby="tab-files"
          hidden={tab !== "files"}
        >
        {datasets.length === 0 && (
          <section>
            <h2>KMZ files</h2>
            <p className="hint">
              KMZ files you import are kept here, so opening one again is a click rather than
              a search through folders.
            </p>
          </section>
        )}
        {datasets.length > 0 && (
          <section>
            <h2>KMZ files</h2>
            {storage && (
              <p className="hint">
                Search data {formatBytes(storage.index_bytes)} · saved KMZ files{" "}
                {formatBytes(storage.originals_bytes)}
              </p>
            )}
            <ul className="datasets">
              {datasets.map((d) => (
                <li key={d.id} className="dataset-row">
                  <button
                    className={d.id === selected ? "row active" : "row"}
                    onClick={() => setSelected(d.id)}
                  >
                    <strong>{d.name}</strong>
                    <span>
                      {d.features.toLocaleString()} features · {d.folders} folders
                      {d.archive_bytes > 0 && ` · ${formatBytes(d.archive_bytes)}`}
                      {d.unsupported.length > 0 && ` · ${d.unsupported.length} not read`}
                    </span>
                  </button>
                  {isDesktop && (
                    <button
                      className="danger"
                      onClick={() => void onDelete(d)}
                      disabled={busy !== null}
                      title={`Remove ${d.name} from the library`}
                      aria-label={`Remove ${d.name} from the library`}
                    >
                      ×
                    </button>
                  )}
                </li>
              ))}
            </ul>
          </section>
        )}

        <section>
          <h2>Saved areas</h2>
          <div className="row2">
            <input
              type="text"
              className="area-name"
              placeholder="Name this area…"
              value={areaName}
              onChange={(e) => setAreaName(e.target.value)}
            />
            <button
              className="ghost"
              onClick={() => void onSaveArea()}
              disabled={!isDesktop || selected === null || !areaReady}
              title={
                selected === null
                  ? "Open a KMZ first."
                  : !areaReady
                    ? "Add at least three corners to the outline first."
                    : "Keep this area so it can be reopened in one click."
              }
            >
              Save area
            </button>
          </div>
          {savedAreas.length === 0 ? (
            <p className="hint">
              A saved area reopens in one click, with its file and size.
            </p>
          ) : (
            <ul className="datasets">
              {savedAreas.map((saved) => (
                <li key={saved.id} className="dataset-row">
                  <button className="row" onClick={() => applyArea(saved)}>
                    <strong>{saved.name}</strong>
                    <span>
                      {saved.shape.kind === "polygon"
                        ? `${saved.shape.ring.length} corners`
                        : `${formatLength(saved.shape.radius_m, LENGTH_UNIT)} radius`}
                      {saved.dataset_name ? ` · ${saved.dataset_name}` : ""}
                    </span>
                  </button>
                  <button
                    className="danger"
                    onClick={() => void removeArea(saved.id)}
                    aria-label={`Delete saved area ${saved.name}`}
                  >
                    ×
                  </button>
                </li>
              ))}
            </ul>
          )}
        </section>

        {/* Configuration, not the job: one disclosure keeps the panel short
            enough that the area controls and the export readout fit a
            1366×768 window without scrolling past them. It is named for what
            is actually inside it rather than for one of the three. */}
        <details className="setup">
          <summary>Settings, messages, health check</summary>

        <section>
          <div className="section-head">
            <h2>Settings</h2>
            <button className="link" onClick={() => setShowSettings((v) => !v)}>
              {showSettings ? "Hide" : "Show"}
            </button>
          </div>
          {showSettings && (
            <>
              <p className="hint break">
                Library: {settings?.library_root ?? "the app data folder"}
              </p>
              {isDesktop && (
                <div className="row2">
                  <button className="ghost" onClick={() => void onChangeRoot()}>
                    Change location…
                  </button>
                  <button className="ghost" onClick={() => void onDefaultRoot()}>
                    Use default
                  </button>
                </div>
              )}
              <p className="hint">
                A new location is used from the next start; the open library keeps working
                until then. Everything stays on this computer, and only one window can run
                at a time.
              </p>
            </>
          )}
        </section>

        <section>
          <div className="section-head">
            <h2>Messages</h2>
            {log.length > 0 && (
              <button className="link" onClick={() => setLog([])}>
                Clear
              </button>
            )}
          </div>
          <p className="hint">
            The last things GeoPoint said, in case one disappeared before you read it.
            Kept in memory for this session only.
          </p>
          {log.length === 0 ? (
            <p className="hint">Nothing yet this session.</p>
          ) : (
            <ol className="loglist">
              {log.map((entry, index) => (
                <li key={`${entry.at}-${index}`}>
                  <time>{entry.at}</time>
                  <span>{entry.text}</span>
                </li>
              ))}
            </ol>
          )}
        </section>

        {isDesktop && (
          <section>
            <div className="section-head">
              <h2>Health check</h2>
              <button
                className="link"
                onClick={() => void onDiagnose()}
                disabled={diagBusy}
              >
                {diagBusy ? "Checking…" : diag ? "Again" : "Run"}
              </button>
            </div>
            <p className="hint">
              The built-in browser, whether GeoPoint can write to its folders, and free space.
              Nothing leaves this computer.
            </p>
            <div className="row2">
              <button className="ghost" onClick={() => void onOpenFolder("data")}>
                Data folder
              </button>
              <button className="ghost" onClick={() => void onOpenFolder("logs")}>
                Crash logs
              </button>
            </div>
            {diag && (
              <>
                <ul className="checks">
                  {diag.checks.map((c) => (
                    <li key={c.label} className={`check-row ${c.level}`}>
                      <span className="mark" aria-hidden="true">
                        {c.level === "ok" ? "✓" : c.level === "warn" ? "!" : "×"}
                      </span>
                      <div>
                        <strong>{c.label}</strong>
                        <p className="hint">{c.detail}</p>
                      </div>
                    </li>
                  ))}
                </ul>
                <details className="diag">
                  <summary className="hint">The report</summary>
                  <pre className="diag-report">{diag.report}</pre>
                </details>
                <div className="row2">
                  <button
                    className="ghost"
                    onClick={() => void onSaveDiagnostics()}
                    disabled={diagBusy}
                  >
                    Save report file
                  </button>
                  <button className="ghost" onClick={() => void onCopyDiagnostics()}>
                    Copy
                  </button>
                </div>
                {diag.report_path && <p className="hint break">{diag.report_path}</p>}
              </>
            )}
          </section>
        )}


        </details>

        </div>
      </aside>

      <main className="stage">
        {/* The sheet's collar: the reading and the one filled button in the
            window. It used to be a sticky strip at the bottom of the panel,
            floating over the panel's own instructions. */}
        <div className="collar collar-top">
          <p className="reading">
            <span className={preview ? "count" : "count empty"}>
              {preview ? preview.features.toLocaleString() : "—"}
            </span>
            <span className="caption">{preview ? "features in this area" : noAreaReason}</span>
          </p>
          <div className="reading-detail">
            {preview && (
              <p className="figures">
                {formatArea(preview.totals.area_m2, AREA_UNIT)} of land
                <i>·</i>
                {formatLength(preview.totals.length_m, LENGTH_UNIT)} of road
                <i>·</i>
                {tally(preview.totals.polygons, "area", "areas")} /{" "}
                {tally(preview.totals.lines, "line", "lines")} /{" "}
                {tally(preview.totals.points, "point", "points")}
              </p>
            )}
            {preview && preview.sample.length > 0 && (
              <p className="sample">{preview.sample.join(" · ")}</p>
            )}
            {preview && preview.unnamed > 0 && (
              <p className="sample">{preview.unnamed} of them have no name.</p>
            )}
          </div>
          <button
            className="primary"
            onClick={onExport}
            disabled={!isDesktop || selected === null || !areaReady || busy !== null}
          >
            Export KMZ…
          </button>
        </div>

        {/* The modifiers are what the layout rules use to keep the floating
            panels from landing on each other: there is no way to ask "is the
            inspector open" in CSS otherwise. */}
        <div
          className={[
            "map",
            busy ? "locked" : "",
            detail ? "with-inspector" : "",
            exploreOpen && selected !== null ? "with-explorer" : "",
          ]
            .filter(Boolean)
            .join(" ")}
        >
        <div className="map-canvas" ref={container} />
        {exploreOpen && selected !== null && (
          <section className="explorer" id="feature-explorer" aria-label="Feature list">
            <header className="explorer-head">
              <input
                type="search"
                placeholder="Filter by name"
                aria-label="Filter by name"
                value={exploreText}
                onChange={(e) => {
                  setExploreOffset(0);
                  setExploreText(e.target.value);
                }}
              />
              <select
                aria-label="Type"
                value={exploreType}
                onChange={(e) => {
                  setExploreOffset(0);
                  setExploreType(e.target.value);
                }}
              >
                <option value="">All types</option>
                {(facets?.types ?? []).map(([kind, count]) => (
                  <option key={kind} value={kind}>
                    {plainType(kind)} ({count.toLocaleString()})
                  </option>
                ))}
              </select>
              <select
                aria-label="Folder"
                value={exploreFolder}
                onChange={(e) => {
                  setExploreOffset(0);
                  setExploreFolder(e.target.value);
                }}
              >
                <option value="">All folders</option>
                {(facets?.folders ?? []).map((path) => (
                  <option key={path} value={path}>
                    {path}
                  </option>
                ))}
              </select>
              <select
                aria-label="Sort by"
                value={exploreSort}
                onChange={(e) => {
                  setExploreOffset(0);
                  setExploreSort(e.target.value as ExplorerSort);
                }}
              >
                <option value="name">Name</option>
                <option value="folder">Folder</option>
                <option value="type">Type</option>
                <option value="area">Area</option>
                <option value="length">Length</option>
                <option value="id">As in the file</option>
              </select>
              <button
                className="ghost"
                onClick={() => {
                  setExploreOffset(0);
                  setExploreDesc((v) => !v);
                }}
                title={exploreDesc ? "Descending" : "Ascending"}
                aria-label={exploreDesc ? "Sort descending" : "Sort ascending"}
              >
                {exploreDesc ? "↓" : "↑"}
              </button>
              <button
                className="danger"
                onClick={() => setExploreOpen(false)}
                aria-label="Close the feature list"
              >
                ×
              </button>
            </header>
            {explorePage === null ? (
              <p className="hint">Reading the list…</p>
            ) : explorePage.rows.length === 0 ? (
              <p className="hint">Nothing in this KMZ matches. Clear a filter or the search.</p>
            ) : (
              <div className="explorer-scroll">
                <table className="explorer-table">
                  <thead>
                    <tr>
                      <th aria-sort={ariaSort("name")}>
                        <button className="sort" onClick={() => sortBy("name")}>
                          Name{sortMark("name")}
                        </button>
                      </th>
                      <th aria-sort={ariaSort("folder")}>
                        <button className="sort" onClick={() => sortBy("folder")}>
                          Folder{sortMark("folder")}
                        </button>
                      </th>
                      <th aria-sort={ariaSort("type")}>
                        <button className="sort" onClick={() => sortBy("type")}>
                          Type{sortMark("type")}
                        </button>
                      </th>
                      <th className="num" aria-sort={ariaSort("area")}>
                        <button className="sort" onClick={() => sortBy("area")}>
                          Land{sortMark("area")}
                        </button>
                      </th>
                      <th className="num" aria-sort={ariaSort("length")}>
                        <button className="sort" onClick={() => sortBy("length")}>
                          Length{sortMark("length")}
                        </button>
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {explorePage.rows.map((row) => (
                      <tr
                        key={row.id}
                        tabIndex={0}
                        onClick={() => void openFromExplorer(row.id)}
                        onKeyDown={(e) => {
                          if (e.key === "Enter" || e.key === " ") {
                            e.preventDefault();
                            void openFromExplorer(row.id);
                          }
                        }}
                      >
                        <td className="name">{row.name ?? "(no name)"}</td>
                        <td className="dim">{row.folder ?? "—"}</td>
                        <td className="dim">{plainType(row.geom_type)}</td>
                        <td className="num">{formatArea(row.area_m2, AREA_UNIT)}</td>
                        <td className="num">{formatLength(row.length_m, LENGTH_UNIT)}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
            <footer className="explorer-foot">
              <span>
                {explorePage && explorePage.total > 0
                  ? `${(explorePage.offset + 1).toLocaleString()}–${(
                      explorePage.offset + explorePage.rows.length
                    ).toLocaleString()} of ${explorePage.total.toLocaleString()}`
                  : "0 of 0"}
              </span>
              <span className="explorer-paging">
                <button
                  className="ghost"
                  disabled={exploreOffset === 0}
                  onClick={() => setExploreOffset((o) => Math.max(0, o - EXPLORE_PAGE))}
                >
                  Previous
                </button>
                <button
                  className="ghost"
                  disabled={!explorePage || exploreOffset + EXPLORE_PAGE >= explorePage.total}
                  onClick={() => setExploreOffset((o) => o + EXPLORE_PAGE)}
                >
                  Next
                </button>
              </span>
            </footer>
          </section>
        )}
        {detail && (
          <aside className="inspector">
            <div className="inspector-head">
              <div>
                <h2>Selected</h2>
                <strong>{detail.name ?? "(no name)"}</strong>
                {detail.folder && <p className="hint">{detail.folder}</p>}
              </div>
              <button
                className="danger"
                onClick={() => setDetail(null)}
                aria-label="Close the details"
              >
                ×
              </button>
            </div>
            <dl>
              <div>
                <dt>Type</dt>
                <dd>{plainType(detail.geom_type)}</dd>
              </div>
              <div>
                <dt>Land</dt>
                <dd>{formatArea(detail.area_m2, AREA_UNIT)}</dd>
              </div>
              <div>
                <dt>Length</dt>
                <dd>{formatLength(detail.length_m, LENGTH_UNIT)}</dd>
              </div>
              {detail.centroid && (
                <div>
                  <dt>Centre</dt>
                  {/* Latitude first, as every other readout in the window
                      writes a point: the panel's own "Type the centre" line
                      above is in that order, and this one used to be
                      reversed. */}
                  <dd>
                    {detail.centroid[1].toFixed(5)}, {detail.centroid[0].toFixed(5)}
                  </dd>
                </div>
              )}
              {(detail.time_begin || detail.time_end) && (
                <div>
                  <dt>Time</dt>
                  <dd>{detail.time_begin ?? detail.time_end}</dd>
                </div>
              )}
              {detail.source_id && (
                <div>
                  <dt>ID in the file</dt>
                  <dd>{detail.source_id}</dd>
                </div>
              )}
            </dl>
            {detail.attributes.length > 0 && (
              <>
                <h2>Details from the file</h2>
                <table className="attrs">
                  <tbody>
                    {detail.attributes.map(([key, value]) => (
                      <tr key={key}>
                        <th>{key}</th>
                        <td>{value}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </>
            )}
            {detail.description && (
              <>
                <h2>Description</h2>
                <p className="prose">{detail.description}</p>
              </>
            )}
            <div className="row3">
              <button className="ghost" onClick={() => zoomToFeature(detail)}>
                Zoom to
              </button>
              <button
                className="ghost"
                onClick={() => {
                  if (!detail.centroid) return;
                  setCenter(detail.centroid);
                  map.current?.flyTo({ center: detail.centroid, zoom: 14, duration: 500 });
                }}
                disabled={!detail.centroid}
              >
                Centre here
              </button>
              <button
                className="ghost"
                onClick={() => detail.centroid && void copyCoordinates(detail.centroid)}
                disabled={!detail.centroid}
              >
                Copy
              </button>
            </div>
            {detail.raw_xml && (
              <details>
                <summary>
                  The KML text for this place{detail.raw_xml_truncated ? " (first 20 KB)" : ""}
                </summary>
                <p className="hint">What Google Earth reads to draw it.</p>
                <pre className="markup">{detail.raw_xml}</pre>
              </details>
            )}
          </aside>
        )}
        {status && (
          <div className="toast" role="status" aria-live="polite">
            <span>{status}</span>
            <button
              className="toast-close"
              onClick={() => setStatus(null)}
              aria-label="Dismiss message"
            >
              ×
            </button>
          </div>
        )}
        {/* On the map, because switching base maps is now part of looking at an
            area. Bottom-left keeps it clear of the inspector (top right), the
            explorer (bottom, which sits above it) and the corner you place a
            first point in. */}
        <div className="basemap-switch" role="group" aria-label="Map controls">
          {/* The table of every feature is about the map, so its switch rides on
              the map. It used to be an "Open" link on the Files tab, two steps
              away from the panel it draws.

              It is an action, not a base map, so it gets its own chip beside
              the pill: as a segment inside it, with the same dark fill when
              open, it read as a fourth base map being selected. */}
          <button
            className={exploreOpen && selected !== null ? "map-action on" : "map-action"}
            aria-expanded={exploreOpen && selected !== null}
            aria-controls="feature-explorer"
            disabled={selected === null}
            title={
              selected === null
                ? "Open a KMZ first: this lists the features in the file that is open."
                : exploreOpen
                  ? "Put the table away and go back to the map."
                  : "Every feature in this KMZ, in a table over the map. Browsing never writes anything."
            }
            onClick={() => setExploreOpen((open) => !open)}
          >
            <svg
              className="map-action-mark"
              viewBox="0 0 14 14"
              aria-hidden="true"
              focusable="false"
            >
              <circle cx="2" cy="3" r="1.1" />
              <circle cx="2" cy="7" r="1.1" />
              <circle cx="2" cy="11" r="1.1" />
              <rect x="5.5" y="2.3" width="8.5" height="1.4" rx="0.7" />
              <rect x="5.5" y="6.3" width="8.5" height="1.4" rx="0.7" />
              <rect x="5.5" y="10.3" width="8.5" height="1.4" rx="0.7" />
            </svg>
            Feature list
            <span className="map-action-caret" aria-hidden="true" />
          </button>
          <div className="map-pill" role="group" aria-label="Base map and zoom">
            <div className="map-seg-set" role="group" aria-label="Base map">
              {BASEMAP_OPTIONS.map((option) => (
                <button
                  key={option.id}
                  className={basemap === option.id ? "map-seg on" : "map-seg"}
                  aria-pressed={basemap === option.id}
                  title={option.hint}
                  onClick={() => setBasemap(option.id)}
                >
                  {option.label}
                </button>
              ))}
            </div>
            {/* Wheel and pinch zoom are invisible affordances. Two buttons are
                not, and they ride in this cluster so they inherit its placement
                rather than needing a corner of their own. */}
            <span className="chip-rule" aria-hidden="true" />
            <button
              className="map-seg zoom"
              aria-label="Zoom in"
              title="Zoom in"
              onClick={() => map.current?.zoomIn({ duration: 250 })}
            >
              +
            </button>
            <button
              className="map-seg zoom"
              aria-label="Zoom out"
              title="Zoom out"
              onClick={() => map.current?.zoomOut({ duration: 250 })}
            >
              −
            </button>
          </div>
        </div>
        {!isDesktop && (
          <div className="map-notes">
            <p className="map-note">
              Demo mode — a made-up file to try the panel on. Import and export need the
              desktop app.
            </p>
          </div>
        )}
        </div>

        {/* Bottom collar: what a printed sheet carries in its margin — the
            scale, the pointer's grid position and which base map is being
            read. Written through refs, never React state. */}
        <div className="collar collar-bottom">
          <span className="scale-line" ref={scaleLine} />
          <span className="scale-label" ref={scaleLabel}>
            —
          </span>
          <span className="hud-gap" />
          <span className="coords" ref={cursorCoords} aria-hidden="true">
            —
          </span>
          <span className="collar-spacer" />
          {viewInfo?.truncated && (
            <span className="collar-warn">
              {viewInfo.returned.toLocaleString()} of {viewInfo.matched.toLocaleString()} in view
            </span>
          )}
          <span className="collar-base">
            {basemap === "offline"
              ? "Offline grid · no tiles"
              : basemap === "satellite"
                ? "Esri World Imagery · roads"
                : "OpenFreeMap · OpenStreetMap data"}
          </span>
        </div>
      </main>
    </div>
  );
}
