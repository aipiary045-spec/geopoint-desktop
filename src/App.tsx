import { useCallback, useEffect, useRef, useState } from "react";
import maplibregl from "maplibre-gl";
import "maplibre-gl/dist/maplibre-gl.css";
import {
  Dataset,
  ExportResult,
  Preview,
  exportArea,
  formatArea,
  formatLength,
  importKmz,
  isDesktop,
  listDatasets,
  mapPoints,
  previewArea,
} from "./api";

type Collection = { type: "FeatureCollection"; features: unknown[] };
const empty = (): Collection => ({ type: "FeatureCollection", features: [] });

function circleFeature(lon: number, lat: number, radiusM: number): Collection {
  const dLat = radiusM / 111_320;
  const dLon = radiusM / (111_320 * Math.max(Math.cos((lat * Math.PI) / 180), 1e-6));
  const ring: [number, number][] = [];
  for (let i = 0; i <= 72; i++) {
    const a = (i / 72) * Math.PI * 2;
    ring.push([lon + dLon * Math.cos(a), lat + dLat * Math.sin(a)]);
  }
  return {
    type: "FeatureCollection",
    features: [
      { type: "Feature", properties: {}, geometry: { type: "Polygon", coordinates: [ring] } },
    ],
  };
}

export default function App() {
  const container = useRef<HTMLDivElement | null>(null);
  const map = useRef<maplibregl.Map | null>(null);
  const selectedRef = useRef<number | null>(null);

  const [datasets, setDatasets] = useState<Dataset[]>([]);
  const [selected, setSelected] = useState<number | null>(null);
  const [center, setCenter] = useState<[number, number]>([-1.5, 53.4]);
  const [radius, setRadius] = useState(2000);
  const [preview, setPreview] = useState<Preview | null>(null);
  const [result, setResult] = useState<ExportResult | null>(null);
  const [clip, setClip] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);

  const setSource = useCallback((id: string, data: Collection) => {
    const source = map.current?.getSource(id);
    if (source && "setData" in source) {
      (source as maplibregl.GeoJSONSource).setData(data as never);
    }
  }, []);

  const loadPoints = useCallback(async () => {
    const m = map.current;
    const datasetId = selectedRef.current;
    if (!m || datasetId === null || !isDesktop) return;
    const b = m.getBounds();
    try {
      const points = await mapPoints(
        datasetId,
        [b.getWest(), b.getSouth(), b.getEast(), b.getNorth()],
        3000,
      );
      setSource("features", {
        type: "FeatureCollection",
        features: points.map((p) => ({
          type: "Feature",
          properties: { name: p.name ?? "", kind: p.geom_type ?? "" },
          geometry: { type: "Point", coordinates: [p.lon, p.lat] },
        })),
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
        id: "features",
        type: "circle",
        source: "features",
        paint: {
          "circle-radius": 4,
          "circle-color": "#2dd4bf",
          "circle-opacity": 0.8,
          "circle-stroke-width": 1,
          "circle-stroke-color": "#0b1017",
        },
      });
      m.addSource("area", { type: "geojson", data: empty() as never });
      m.addLayer({
        id: "area-fill",
        type: "fill",
        source: "area",
        paint: { "fill-color": "#2dd4bf", "fill-opacity": 0.12 },
      });
      m.addLayer({
        id: "area-line",
        type: "line",
        source: "area",
        paint: { "line-color": "#5eead4", "line-width": 1.5, "line-dasharray": [2, 2] },
      });
      void loadPoints();
    });

    m.on("click", (e) => setCenter([e.lngLat.lng, e.lngLat.lat]));
    m.on("moveend", () => void loadPoints());

    return () => {
      m.remove();
      map.current = null;
    };
  }, [loadPoints]);

  // The prefix circle is drawn from app state, so it follows the coordinate
  // fields as well as clicks on the map.
  useEffect(() => {
    setSource("area", circleFeature(center[0], center[1], radius));
  }, [center, radius, setSource]);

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
    void loadPoints();
  }, [selected, datasets, loadPoints]);

  // Preview is the whole point: know before writing.
  useEffect(() => {
    if (selected === null || !isDesktop) {
      setPreview(null);
      return;
    }
    const id = selected;
    const timer = window.setTimeout(async () => {
      try {
        setPreview(await previewArea(id, center[0], center[1], radius));
      } catch (e) {
        setStatus(e instanceof Error ? e.message : String(e));
      }
    }, 250);
    return () => window.clearTimeout(timer);
  }, [selected, center, radius]);

  const refreshDatasets = async () => {
    if (!isDesktop) return;
    try {
      const list = await listDatasets();
      setDatasets(list);
      if (selected === null && list.length > 0) setSelected(list[0].id);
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
      setStatus(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(null);
    }
  };

  const onExport = async () => {
    if (selected === null) return;
    setBusy("Exporting…");
    setStatus(null);
    setResult(null);
    try {
      const out = await exportArea(selected, center[0], center[1], radius, clip);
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
            Browser preview: the map is live, but importing and exporting need the
            desktop app (<code>npm run tauri dev</code>).
          </p>
        )}

        <button className="primary" onClick={onImport} disabled={!isDesktop || busy !== null}>
          Import KMZ…
        </button>

        {datasets.length > 0 && (
          <section>
            <h2>Datasets</h2>
            <ul className="datasets">
              {datasets.map((d) => (
                <li key={d.id}>
                  <button
                    className={d.id === selected ? "row active" : "row"}
                    onClick={() => setSelected(d.id)}
                  >
                    <strong>{d.name}</strong>
                    <span>
                      {d.features.toLocaleString()} features · {d.folders} folders
                      {d.unsupported.length > 0 && ` · ${d.unsupported.length} unsupported`}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          </section>
        )}

        <section>
          <h2>Area</h2>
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
        </section>

        <section className="preview">
          <h2>In this area</h2>
          {!current ? (
            <p className="hint">Import a KMZ to begin.</p>
          ) : preview === null ? (
            <p className="hint">Move the map or the fields…</p>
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
          </p>
          <button
            className="primary"
            onClick={onExport}
            disabled={!isDesktop || selected === null || busy !== null}
          >
            Export area as KMZ…
          </button>
        </section>

        {busy && <p className="hint">{busy}</p>}
        {status && <p className="status">{status}</p>}
        {result && !result.validation_ok && (
          <ul className="problems">
            {result.mismatches.slice(0, 5).map((m) => (
              <li key={m}>{m}</li>
            ))}
          </ul>
        )}
      </aside>

      <main className="map" ref={container} />
    </div>
  );
}
