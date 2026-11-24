import { useCallback, useEffect, useRef, useState } from "react";
import maplibregl from "maplibre-gl";
import "maplibre-gl/dist/maplibre-gl.css";
import {
  AreaSpec,
  Dataset,
  ExportResult,
  FeatureCollection,
  Preview,
  Progress,
  cancelOperation,
  exportArea,
  formatArea,
  formatLength,
  importKmz,
  isDesktop,
  listDatasets,
  SearchHit,
  Storage,
  deleteDataset,
  formatBytes,
  mapShapes,
  onExportProgress,
  onImportProgress,
  previewArea,
  searchFeatures,
  storageStats,
} from "./api";

type Mode = "circle" | "draw";

const empty = (): FeatureCollection => ({ type: "FeatureCollection", features: [] });

function progressLabel(p: Progress): string {
  switch (p.phase) {
    case "reading":
      return `Reading ${formatBytes(p.done)} of ${formatBytes(p.total)}`;
    case "copying":
      return `Copying ${formatBytes(p.done)} of ${formatBytes(p.total)}`;
    case "indexing":
      return `${p.features.toLocaleString()} features indexed · ${formatBytes(p.done)} of ${formatBytes(p.total)} read`;
    case "verifying":
      return `Checking the stored copy · ${formatBytes(p.done)} of ${formatBytes(p.total)}`;
    case "selecting":
      return "Finding features in the area…";
    case "writing":
      return "Writing the KMZ…";
    case "validating":
      return "Validating by re-importing the export…";
    case "done":
      return "Done";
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
  const [preview, setPreview] = useState<Preview | null>(null);
  const [result, setResult] = useState<ExportResult | null>(null);
  const [clip, setClip] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<SearchHit[]>([]);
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
        },
        layers: [{ id: "osm", type: "raster", source: "osm" }],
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

    m.on("click", (e) => {
      if (modeRef.current === "circle") setCenter([e.lngLat.lng, e.lngLat.lat]);
    });
    m.on("moveend", () => void loadShapes());

    return () => {
      m.remove();
      map.current = null;
    };
  }, [loadShapes]);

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
        setPreview(await previewArea(id, spec));
      } catch (e) {
        setStatus(e instanceof Error ? e.message : String(e));
      }
    }, 250);
    return () => window.clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selected, areaReady, mode, center, radius, ring]);

  // The shell emits progress on two channels; both feed the same bar because
  // only one long operation can run at a time.
  useEffect(() => {
    let disposed = false;
    const stop: (() => void)[] = [];
    void (async () => {
      const unlisten = await Promise.all([
        onImportProgress(setProgress),
        onExportProgress(setProgress),
      ]);
      if (disposed) {
        for (const fn of unlisten) fn?.();
      } else {
        for (const fn of unlisten) if (fn) stop.push(fn);
      }
    })();
    return () => {
      disposed = true;
      for (const fn of stop) fn();
    };
  }, []);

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
      if (list.length === 0) setSelected(null);
      else if (selected === null) setSelected(list[0].id);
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
              <p className="hint">Click the map to move the centre.</p>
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
              <p className="big">{preview.count.toLocaleString()}</p>
              <p className="hint">features would be exported</p>
              <dl>
                <div>
                  <dt>Land</dt>
                  <dd>{formatArea(preview.totals.area_m2)}</dd>
                </div>
                <div>
                  <dt>Road</dt>
                  <dd>{formatLength(preview.totals.length_m)}</dd>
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
              {isDesktop && busy === "Importing…" && (
                <button
                  type="button"
                  className="link"
                  onClick={() => void cancelOperation()}
                >
                  Cancel
                </button>
              )}
            </div>
            <div
              className={
                progressPercent(progress ?? { phase: "", done: 0, total: 0, features: 0 }) === null
                  ? "bar indeterminate"
                  : "bar"
              }
            >
              <div
                className="fill"
                style={{
                  width: `${progressPercent(progress ?? { phase: "", done: 0, total: 0, features: 0 }) ?? 30}%`,
                }}
              />
            </div>
            {progress && <span className="hint">{progressLabel(progress)}</span>}
          </section>
        )}
        {status && <p className="status">{status}</p>}
        {result && !result.validation_ok && (
          <ul className="problems">
            {result.mismatches.slice(0, 5).map((m) => (
              <li key={m}>{m}</li>
            ))}
          </ul>
        )}
      </aside>

      <div className={busy ? "map locked" : "map"}>
        <div className="map-canvas" ref={container} />
        {viewInfo?.truncated && (
          <p className="map-note">
            Showing {viewInfo.returned.toLocaleString()} of{" "}
            {viewInfo.matched.toLocaleString()} features in view — zoom in for the rest.
          </p>
        )}
      </div>
    </div>
  );
}
