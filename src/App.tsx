import { useCallback, useEffect, useRef, useState } from "react";
import maplibregl from "maplibre-gl";
import "maplibre-gl/dist/maplibre-gl.css";
import {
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
import type { AreaUnit, LengthUnit } from "./units";
import {
  AREA_UNITS,
  LENGTH_UNITS,
  areaUnitLabel,
  formatArea,
  formatLength,
  isAreaUnit,
  isLengthUnit,
  lengthUnitLabel,
} from "./units";

type Mode = "circle" | "draw";
type Basemap = "street" | "offline";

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

/**
 * A plain lat/lon grid for the offline base map.
 *
 * Without a network there are no tiles, and a blank canvas makes it impossible
 * to tell where you are or which way is north. The grid costs no requests and
 * every data layer, the drawn area and the export keep working over it.
 */
function graticule(): FeatureCollection {
  const features: unknown[] = [];
  for (let lon = -180; lon <= 180; lon += 10) {
    const line: [number, number][] = [];
    for (let lat = -80; lat <= 80; lat += 10) line.push([lon, lat]);
    features.push({
      type: "Feature",
      properties: {},
      geometry: { type: "LineString", coordinates: line },
    });
  }
  for (let lat = -80; lat <= 80; lat += 10) {
    const line: [number, number][] = [];
    for (let lon = -180; lon <= 180; lon += 10) line.push([lon, lat]);
    features.push({
      type: "Feature",
      properties: {},
      geometry: { type: "LineString", coordinates: line },
    });
  }
  return { type: "FeatureCollection", features };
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

function hitVertex(m: maplibregl.Map, point: maplibregl.Point): boolean {
  if (!m.getLayer("vertices")) return false;
  return m.queryRenderedFeatures(point, { layers: ["vertices"] }).length > 0;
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
  const traced = useRef(false);
  const draggingVertex = useRef<number | null>(null);
  const lastTracePoint = useRef<maplibregl.Point | null>(null);

  const [datasets, setDatasets] = useState<Dataset[]>([]);
  const [selected, setSelected] = useState<number | null>(null);
  const [center, setCenter] = useState<[number, number]>([-1.5, 53.4]);
  const [radius, setRadius] = useState(2000);
  const [mode, setMode] = useState<Mode>("circle");
  const [ring, setRing] = useState<[number, number][]>([]);
  // The export-ready selection the preview shows: the same object the KMZ,
  // CSV, workbook and summary writers consume.
  const [preview, setPreview] = useState<ExportSelection | null>(null);
  const [result, setResult] = useState<ExportResult | null>(null);
  const [clip, setClip] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<SearchHit[]>([]);
  // Coordinates typed or pasted into the Area panel. Kept beside the centre
  // rather than inside it so a half-typed pair never becomes a map position.
  const [coordText, setCoordText] = useState("");
  const [coordError, setCoordError] = useState<string | null>(null);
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
  // The offline grid is the default so a normal run makes no network requests.
  // Street tiles are opt-in and everything else works without a connection.
  const [basemap, setBasemap] = useState<Basemap>("offline");
  // Display units only: the index keeps square metres and metres, so changing
  // these rewrites no measurement and no saved area.
  const [lengthUnit, setLengthUnit] = useState<LengthUnit>("km");
  const [areaUnit, setAreaUnit] = useState<AreaUnit>("ha");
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
  // The map is created after the session loads, so the saved zoom waits here.
  const restoredZoom = useRef<number | null>(null);

  const setSource = useCallback((id: string, data: FeatureCollection) => {
    const source = map.current?.getSource(id);
    if (source && "setData" in source) {
      (source as maplibregl.GeoJSONSource).setData(data as never);
    }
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
      setSource("features", view.collection);
      setViewInfo({
        matched: view.matched,
        returned: view.returned,
        truncated: view.truncated,
      });
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    }
  }, [setSource]);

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
      style: {
        version: 8,
        sources: {
          osm: {
            type: "raster",
            tiles: ["https://tile.openstreetmap.org/{z}/{x}/{y}.png"],
            tileSize: 256,
            attribution: "© OpenStreetMap contributors",
          },
          grid: { type: "geojson", data: graticule() as never },
        },
        layers: [
          { id: "bg", type: "background", paint: { "background-color": "#0b1017" } },
          // Hidden in the style itself so nothing is fetched before the
          // visibility effect runs; MapLibre only loads tiles for visible layers.
          { id: "osm", type: "raster", source: "osm", layout: { visibility: "none" } },
          {
            id: "grid",
            type: "line",
            source: "grid",
            layout: { visibility: "none" },
            paint: { "line-color": "#233242", "line-width": 1 },
          },
        ],
      },
    });
    map.current = m;

    m.on("load", () => {
      m.addSource("features", { type: "geojson", data: empty() as never });
      m.addLayer({
        id: "features-fill",
        type: "fill",
        source: "features",
        filter: ["==", ["geometry-type"], "Polygon"],
        paint: { "fill-color": "#2dd4bf", "fill-opacity": 0.18 },
      });
      m.addLayer({
        id: "features-line",
        type: "line",
        source: "features",
        filter: ["in", ["geometry-type"], ["literal", ["LineString", "Polygon"]]],
        paint: { "line-color": "#2dd4bf", "line-width": 1.2, "line-opacity": 0.85 },
      });
      m.addLayer({
        id: "features-points",
        type: "circle",
        source: "features",
        filter: ["==", ["geometry-type"], "Point"],
        paint: {
          "circle-radius": 3.5,
          "circle-color": "#2dd4bf",
          "circle-opacity": 0.85,
          "circle-stroke-width": 1,
          "circle-stroke-color": "#0b1017",
        },
      });

      m.addSource("vertices", { type: "geojson", data: empty() as never });
      m.addLayer({
        id: "vertices",
        type: "circle",
        source: "vertices",
        paint: {
          "circle-radius": 4.5,
          "circle-color": "#0b1017",
          "circle-stroke-width": 1.5,
          "circle-stroke-color": "#fbbf24",
        },
      });

      m.addSource("area", { type: "geojson", data: empty() as never });
      m.addLayer({
        id: "area-fill",
        type: "fill",
        source: "area",
        paint: { "fill-color": "#fbbf24", "fill-opacity": 0.1 },
      });
      m.addLayer({
        id: "area-line",
        type: "line",
        source: "area",
        // Solid, not dashed: a traced ring has many short segments and MapLibre
        // draws a dash per segment, which turns the outline into chevrons.
        paint: { "line-color": "#fbbf24", "line-width": 2, "line-opacity": 0.9 },
      });
      void loadShapes();
      setMapReady(true);
    });

    // Drawing uses mousedown/mousemove/mouseup so a traced drag is not also
    // counted as a click. A press that never moves is a single corner.
    m.on("mousedown", (e) => {
      if (modeRef.current !== "draw" || e.originalEvent.button !== 0) return;
      const hit = m.queryRenderedFeatures(e.point, { layers: ["vertices"] });
      const index = Number(hit[0]?.properties?.index);
      if (hit.length > 0 && Number.isInteger(index)) {
        draggingVertex.current = index;
        return;
      }
      tracing.current = true;
      traced.current = false;
      lastTracePoint.current = e.point;
    });

    m.on("mousemove", (e) => {
      if (modeRef.current !== "draw") return;
      const vertex = draggingVertex.current;
      if (vertex !== null) {
        setRing((r) => r.map((p, i) => (i === vertex ? [e.lngLat.lng, e.lngLat.lat] : p)));
        return;
      }
      if (!tracing.current) {
        m.getCanvas().style.cursor = hitVertex(m, e.point) ? "pointer" : "crosshair";
        return;
      }
      const last = lastTracePoint.current;
      if (last !== null && last.dist(e.point) < TRACE_STEP_PX) return;
      lastTracePoint.current = e.point;
      traced.current = true;
      setRing((r) =>
        r.length >= MAX_TRACE_POINTS ? r : [...r, [e.lngLat.lng, e.lngLat.lat]],
      );
    });

    m.on("mouseup", (e) => {
      if (draggingVertex.current !== null) {
        draggingVertex.current = null;
        return;
      }
      if (!tracing.current) return;
      tracing.current = false;
      if (!traced.current) setRing((r) => [...r, [e.lngLat.lng, e.lngLat.lat]]);
    });

    // A placemark under the pointer opens the inspector; empty map moves the
    // area centre. Drawing has its own gesture, so a click there does neither.
    m.on("click", (e) => {
      if (modeRef.current === "draw") return;
      const hit = m.queryRenderedFeatures(e.point, {
        layers: ["features-points", "features-line", "features-fill"],
      });
      const id = Number(hit[0]?.properties?.id);
      if (hit.length > 0 && Number.isInteger(id)) {
        void openFeature(id);
        return;
      }
      setCenter([e.lngLat.lng, e.lngLat.lat]);
    });
    m.on("moveend", () => void loadShapes());

    return () => {
      m.remove();
      map.current = null;
    };
  }, [loadShapes, openFeature]);

  useEffect(() => {
    modeRef.current = mode;
    if (mode === "circle") setRing([]);
  }, [mode]);

  // Dragging the map would fight the trace gesture, so panning is off while the
  // draw tool is active. Wheel zoom and the arrow keys still work.
  useEffect(() => {
    const m = map.current;
    if (!m || !mapReady) return;
    if (mode === "draw") m.dragPan.disable();
    else m.dragPan.enable();
    m.getCanvas().style.cursor = mode === "draw" ? "crosshair" : "";
  }, [mode, mapReady]);

  // Switching base maps only toggles two layers, so the data, the drawn area
  // and the selection all survive the switch.
  useEffect(() => {
    const m = map.current;
    if (!m || !mapReady) return;
    m.setLayoutProperty("osm", "visibility", basemap === "street" ? "visible" : "none");
    m.setLayoutProperty("grid", "visibility", basemap === "offline" ? "visible" : "none");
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
  }, [ring, mode, mapReady, setSource]);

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
  }, [mode, ring, center, radius, mapReady, setSource]);

  useEffect(() => {
    if (selected === null) return;
    selectedRef.current = selected;
    setDetail(null);
    const dataset = datasets.find((d) => d.id === selected);
    const m = map.current;
    if (dataset?.bounds && m) {
      const [w, s, e, n] = dataset.bounds;
      m.fitBounds(
        [
          [w, s],
          [e, n],
        ],
        { padding: 60, duration: 0 },
      );
    }
    void loadShapes();
  }, [selected, datasets, loadShapes]);

  const area: AreaSpec =
    mode === "draw"
      ? { kind: "polygon", ring }
      : { kind: "circle", lon: center[0], lat: center[1], radiusM: radius };

  const areaReady =
    mode === "circle" || (ring.length >= 3 && area.kind === "polygon");

  // Preview is the whole point: know before writing.
  useEffect(() => {
    if (selected === null || !areaReady) {
      setPreview(null);
      return;
    }
    const id = selected;
    const spec = area;
    const timer = window.setTimeout(async () => {
      try {
        setPreview(await prepareExport(id, spec));
      } catch (e) {
        setStatus(e instanceof Error ? e.message : String(e));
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
        restoredZoom.current = s.zoom;
        if (s.center) setCenter(s.center);
        if (s.radius_m !== null) setRadius(s.radius_m);
        if (s.mode === "circle" || s.mode === "draw") setMode(s.mode);
        if (s.ring.length >= 3) setRing(s.ring);
        setClip(s.clip);
        if (s.basemap === "street" || s.basemap === "offline") setBasemap(s.basemap);
        if (isLengthUnit(s.length_unit)) setLengthUnit(s.length_unit);
        if (isAreaUnit(s.area_unit)) setAreaUnit(s.area_unit);
        if (s.dataset_id !== null) setSelected(s.dataset_id);
      } catch (e) {
        setStatus(e instanceof Error ? e.message : String(e));
      }
    })();
  }, []);

  // The saved zoom has to wait for the map, which is created later.
  useEffect(() => {
    if (!mapReady || restoredZoom.current === null) return;
    map.current?.setZoom(restoredZoom.current);
    restoredZoom.current = null;
  }, [mapReady]);

  // Write the session as the user moves, debounced so a drag is one write.
  useEffect(() => {
    if (!isDesktop || !mapReady) return;
    const session: Session = {
      dataset_id: selected,
      center,
      zoom: map.current?.getZoom() ?? null,
      radius_m: radius,
      mode,
      ring,
      clip,
      basemap,
      length_unit: lengthUnit,
      area_unit: areaUnit,
    };
    const timer = window.setTimeout(() => {
      void sessionPut(session).catch((e) =>
        setStatus(e instanceof Error ? e.message : String(e)),
      );
    }, 700);
    return () => window.clearTimeout(timer);
  }, [selected, center, radius, mode, ring, clip, basemap, lengthUnit, areaUnit, mapReady]);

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
      setRadius(shape.radius_m > 0 ? shape.radius_m : 2_000);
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

  // Names are searched as you type, with a short pause so a 100k index is not
  // queried once per keystroke.
  useEffect(() => {
    if (selected === null || query.trim().length < 2) {
      setHits([]);
      return;
    }
    const id = selected;
    const timer = window.setTimeout(async () => {
      try {
        setHits(await searchFeatures(id, query, 20));
      } catch (e) {
        setStatus(e instanceof Error ? e.message : String(e));
      }
    }, 200);
    return () => window.clearTimeout(timer);
  }, [selected, query]);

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
  // the old ones cannot stay applied.
  useEffect(() => {
    setExploreOffset(0);
    setExploreType("");
    setExploreFolder("");
  }, [selected]);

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

  const goToHit = (hit: SearchHit) => {
    if (hit.lon === null || hit.lat === null) return;
    setMode("circle");
    setCenter([hit.lon, hit.lat]);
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
    const proceed = window.confirm(
      `Remove "${dataset.name}" from the library?\n\n` +
        "The stored original KMZ is kept, so it can be indexed again later.",
    );
    if (!proceed) return;
    const dropOriginal =
      dataset.archive_bytes > 0 &&
      window.confirm(
        `Also delete the stored original (${formatBytes(dataset.archive_bytes)})?\n\n` +
          "Cancel keeps it, and that is the safer choice.",
      );
    setBusy("Removing…");
    setStatus(null);
    try {
      await deleteDataset(dataset.id, dropOriginal);
      if (selected === dataset.id) {
        selectedRef.current = null;
        setSelected(null);
        setPreview(null);
        setResult(null);
        setHits([]);
        setDetail(null);
        setViewInfo(null);
        setSource("features", empty());
      }
      await refreshDatasets();
      setStatus(
        `Removed ${dataset.name}` +
          (dropOriginal
            ? " and its stored original."
            : "; the stored original is still there."),
      );
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    } finally {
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
          `Wrote ${out.features.toLocaleString()} features to ${out.output}` +
            (out.validation_ok ? " — validated" : " — VALIDATION FAILED"),
        );
      }
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(null);
      setProgress(null);
    }
  };

  const current = datasets.find((d) => d.id === selected);
  const percent = progress ? progressPercent(progress) : null;

  return (
    <div className="app">
      <aside className="panel">
        <header className="brand">
          <span className="dot" />
          <div>
            <h1>GeoPoint</h1>
            <p>Export the KMZ for an area</p>
          </div>
        </header>

        {!isDesktop && (
          <p className="notice">
            Demo mode: a small fictional dataset is loaded, so the map, area preview
            and search all work. Importing and exporting need the desktop app (
            <code>npm run tauri dev</code>).
          </p>
        )}

        <button className="primary" onClick={onImport} disabled={!isDesktop || busy !== null}>
          Import KMZ…
        </button>

        <section>
          <h2>Find a place</h2>
          <input
            type="search"
            placeholder="Name or description…"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            disabled={selected === null}
          />
          {query.trim().length >= 2 && hits.length === 0 && (
            <p className="hint">No matching features in this dataset.</p>
          )}
          {hits.length > 0 && (
            <ul className="hits">
              {hits.map((hit) => (
                <li key={hit.id}>
                  <button className="hit" onClick={() => goToHit(hit)}>
                    <strong>{hit.name ?? "(no name)"}</strong>
                    {hit.folder && <span>{hit.folder}</span>}
                  </button>
                </li>
              ))}
            </ul>
          )}
        </section>

        {datasets.length > 0 && (
          <section>
            <h2>Datasets</h2>
            {storage && (
              <p className="hint">
                Index {formatBytes(storage.index_bytes)} · stored originals{" "}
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
                      {d.unsupported.length > 0 && ` · ${d.unsupported.length} unsupported`}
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
          <h2>Area</h2>
          <div className="segmented">
            <button
              className={mode === "circle" ? "seg on" : "seg"}
              onClick={() => setMode("circle")}
            >
              Radius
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
              <label>
                Paste coordinates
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
                  Longitude
                  <input
                    type="number"
                    step="0.0001"
                    value={center[0]}
                    onChange={(e) => setCenter([Number(e.target.value), center[1]])}
                  />
                </label>
                <label>
                  Latitude
                  <input
                    type="number"
                    step="0.0001"
                    value={center[1]}
                    onChange={(e) => setCenter([center[0], Number(e.target.value)])}
                  />
                </label>
              </div>
              <label>
                Radius
                <div className="radius">
                  <input
                    type="range"
                    min={100}
                    max={50000}
                    step={100}
                    value={radius}
                    onChange={(e) => setRadius(Number(e.target.value))}
                  />
                  <input
                    type="number"
                    min={10}
                    step={100}
                    value={radius}
                    onChange={(e) => setRadius(Number(e.target.value))}
                  />
                </div>
              </label>
              <p className="hint">
                Click empty map to move the centre, or click a feature to read it.
              </p>
            </>
          ) : (
            <>
              <p className="hint">
                Click to add a corner, or drag to trace the outline and close the loop back at
                your start. Drag a corner handle to move it. {ring.length} point
                {ring.length === 1 ? "" : "s"} so far
                {ring.length < 3 ? " — at least 3 needed." : "."}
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
        </section>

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
            >
              Save area
            </button>
          </div>
          {savedAreas.length === 0 ? (
            <p className="hint">
              A saved area reopens in one click, with its dataset and radius.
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
                        : `${Math.round(saved.shape.radius_m).toLocaleString()} m radius`}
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

        <section>
          <div className="section-head">
            <h2>Data explorer</h2>
            <button
              className="link"
              onClick={() => setExploreOpen((v) => !v)}
              disabled={selected === null}
            >
              {exploreOpen ? "Hide" : "Open"}
            </button>
          </div>
          <p className="hint">
            Filter, sort and page through every feature in this dataset. Click a row to open
            it on the map. Browsing never writes anything.
          </p>
        </section>

        <section>
          <h2>Base map</h2>
          <div className="segmented">
            <button
              className={basemap === "street" ? "seg on" : "seg"}
              onClick={() => setBasemap("street")}
            >
              Street map
            </button>
            <button
              className={basemap === "offline" ? "seg on" : "seg"}
              onClick={() => setBasemap("offline")}
            >
              Offline grid
            </button>
          </div>
          <p className="hint">
            {basemap === "street"
              ? "Tiles come from OpenStreetMap, so this view needs a connection. Switch back to the offline grid to stay local."
              : "A plain lat/lon grid and no requests. The app needs no internet: import, drawing, preview and export all run on this computer."}
          </p>
        </section>

        <section>
          <h2>Units</h2>
          <div className="row2">
            <label>
              Land
              <select
                value={areaUnit}
                onChange={(e) => setAreaUnit(e.target.value as AreaUnit)}
              >
                {AREA_UNITS.map((unit) => (
                  <option key={unit} value={unit}>
                    {areaUnitLabel(unit)}
                  </option>
                ))}
              </select>
            </label>
            <label>
              Length
              <select
                value={lengthUnit}
                onChange={(e) => setLengthUnit(e.target.value as LengthUnit)}
              >
                {LENGTH_UNITS.map((unit) => (
                  <option key={unit} value={unit}>
                    {lengthUnitLabel(unit)}
                  </option>
                ))}
              </select>
            </label>
          </div>
          <p className="hint">
            Used by the preview, the explorer and the inspector. The index always stores
            square metres and metres, so switching a unit never rewrites a measurement.
          </p>
        </section>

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

        {isDesktop && (
          <section>
            <div className="section-head">
              <h2>First-run check</h2>
              <button
                className="link"
                onClick={() => void onDiagnose()}
                disabled={diagBusy}
              >
                {diagBusy ? "Checking…" : diag ? "Again" : "Run"}
              </button>
            </div>
            <p className="hint">
              WebView2, whether GeoPoint can write to its folders, and free space.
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

        <section className="preview">
          <h2>In this area</h2>
          {!current ? (
            <p className="hint">Import a KMZ to begin.</p>
          ) : !areaReady ? (
            <p className="hint">Add at least three corners to see a preview.</p>
          ) : preview === null ? (
            <p className="hint">Measuring…</p>
          ) : (
            <>
              <p className="big">{preview.features.toLocaleString()}</p>
              <p className="hint">features would be exported</p>
              <dl>
                <div>
                  <dt>Land</dt>
                  <dd>{formatArea(preview.totals.area_m2, areaUnit)}</dd>
                </div>
                <div>
                  <dt>Road</dt>
                  <dd>{formatLength(preview.totals.length_m, lengthUnit)}</dd>
                </div>
                <div>
                  <dt>Polygons / lines / points</dt>
                  <dd>
                    {preview.totals.polygons} / {preview.totals.lines} /{" "}
                    {preview.totals.points}
                  </dd>
                </div>
              </dl>
              {preview.sample.length > 0 && (
                <p className="sample">{preview.sample.join(" · ")}</p>
              )}
              {preview.unnamed > 0 && (
                <p className="hint">{preview.unnamed} selected features have no name.</p>
              )}
            </>
          )}
        </section>

        <section>
          <label className="check">
            <input type="checkbox" checked={clip} onChange={(e) => setClip(e.target.checked)} />
            Cut geometry to the area
          </label>
          <p className="hint">
            Off: features that cross the edge arrive complete, so nothing is lost.
            {mode === "draw" && clip && " The drawn area must be convex."}
          </p>
          <button
            className="primary"
            onClick={onExport}
            disabled={!isDesktop || selected === null || !areaReady || busy !== null}
          >
            Export area as KMZ…
          </button>
        </section>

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
        {status && <p className="status">{status}</p>}
        {result && (
          <section className="result">
            <h2>Last export</h2>
            <p className="hint">
              {result.features.toLocaleString()} features · {result.resources} resources ·{" "}
              {result.validation_ok ? "re-imported and matched" : "validation failed"}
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
            <div className="row2">
              <button
                className="ghost"
                onClick={() => void onCsv()}
                disabled={busy !== null || !areaReady}
              >
                Save CSV…
              </button>
              <button
                className="ghost"
                onClick={() => void onXlsx()}
                disabled={busy !== null || !areaReady}
              >
                Save workbook…
              </button>
              <button
                className="ghost"
                onClick={() => void onPdf()}
                disabled={busy !== null || !areaReady}
              >
                Save PDF report…
              </button>
              <button
                className="ghost"
                onClick={() => void onSummary()}
                disabled={busy !== null || !areaReady}
              >
                Save summary…
              </button>
            </div>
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
      </aside>

      <div className={busy ? "map locked" : "map"}>
        <div className="map-canvas" ref={container} />
        {exploreOpen && selected !== null && (
          <section className="explorer" aria-label="Data explorer">
            <header className="explorer-head">
              <input
                type="search"
                placeholder="Filter name, description or folder"
                aria-label="Filter features"
                value={exploreText}
                onChange={(e) => {
                  setExploreOffset(0);
                  setExploreText(e.target.value);
                }}
              />
              <select
                aria-label="Geometry type"
                value={exploreType}
                onChange={(e) => {
                  setExploreOffset(0);
                  setExploreType(e.target.value);
                }}
              >
                <option value="">All types</option>
                {(facets?.types ?? []).map(([kind, count]) => (
                  <option key={kind} value={kind}>
                    {kind} ({count.toLocaleString()})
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
                <option value="id">Document order</option>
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
                aria-label="Close the explorer"
              >
                ×
              </button>
            </header>
            {explorePage === null ? (
              <p className="hint">Reading the index…</p>
            ) : explorePage.rows.length === 0 ? (
              <p className="hint">No feature matches these filters.</p>
            ) : (
              <div className="explorer-scroll">
                <table className="explorer-table">
                  <thead>
                    <tr>
                      <th>Name</th>
                      <th>Folder</th>
                      <th>Type</th>
                      <th className="num">Land</th>
                      <th className="num">Length</th>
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
                        <td className="dim">{row.geom_type ?? "—"}</td>
                        <td className="num">{formatArea(row.area_m2, areaUnit)}</td>
                        <td className="num">{formatLength(row.length_m, lengthUnit)}</td>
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
                <h2>Feature</h2>
                <strong>{detail.name ?? "(no name)"}</strong>
                {detail.folder && <p className="hint">{detail.folder}</p>}
              </div>
              <button
                className="danger"
                onClick={() => setDetail(null)}
                aria-label="Close the inspector"
              >
                ×
              </button>
            </div>
            <dl>
              <div>
                <dt>Type</dt>
                <dd>{detail.geom_type ?? "—"}</dd>
              </div>
              <div>
                <dt>Land</dt>
                <dd>{formatArea(detail.area_m2, areaUnit)}</dd>
              </div>
              <div>
                <dt>Length</dt>
                <dd>{formatLength(detail.length_m, lengthUnit)}</dd>
              </div>
              {detail.centroid && (
                <div>
                  <dt>Centre</dt>
                  <dd>
                    {detail.centroid[0].toFixed(5)}, {detail.centroid[1].toFixed(5)}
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
                  <dt>KML id</dt>
                  <dd>{detail.source_id}</dd>
                </div>
              )}
            </dl>
            {detail.attributes.length > 0 && (
              <>
                <h2>Attributes</h2>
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
            <div className="row2">
              <button className="ghost" onClick={() => zoomToFeature(detail)}>
                Zoom to
              </button>
              <button
                className="ghost"
                onClick={() => detail.centroid && setCenter(detail.centroid)}
                disabled={!detail.centroid}
              >
                Centre here
              </button>
            </div>
            {detail.raw_xml && (
              <details>
                <summary>
                  Original markup{detail.raw_xml_truncated ? " (first 20 KB)" : ""}
                </summary>
                <pre className="markup">{detail.raw_xml}</pre>
              </details>
            )}
          </aside>
        )}
        {viewInfo?.truncated && (
          <p className="map-note">
            Showing {viewInfo.returned.toLocaleString()} of{" "}
            {viewInfo.matched.toLocaleString()} features in view — zoom in for the rest.
          </p>
        )}
        {basemap === "offline" && !exploreOpen && (
          <p className="map-note bottom">
            Offline grid — no tiles are requested. Drawing, preview and export work normally.
          </p>
        )}
      </div>
    </div>
  );
}
