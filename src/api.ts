import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";

/** True only inside the packaged app; the browser build has no backend. */
export const isDesktop =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export interface Dataset {
  id: number;
  name: string;
  features: number;
  folders: number;
  styles: number;
  bounds: [number, number, number, number] | null;
  unsupported: [string, number][];
}

export interface Totals {
  area_m2: number;
  length_m: number;
  polygons: number;
  lines: number;
  points: number;
}

export interface Preview {
  count: number;
  sample: string[];
  unnamed: number;
  totals: Totals;
}

export interface ImportResult {
  dataset_id: number;
  name: string;
  features: number;
  folders: number;
  styles: number;
  deduplicated: boolean;
  unsupported: [string, number][];
}

export interface ExportResult {
  output: string;
  features: number;
  folders: number;
  styles: number;
  resources: number;
  validation_ok: boolean;
  mismatches: string[];
  warnings: string[];
  area_m2: number;
  length_m: number;
}

export interface MapPoint {
  id: number;
  name: string | null;
  lon: number;
  lat: number;
  geom_type: string | null;
}

function guard() {
  if (!isDesktop) {
    throw new Error("Choose a KMZ inside the GeoPoint desktop app.");
  }
}

export async function listDatasets(): Promise<Dataset[]> {
  guard();
  return invoke<Dataset[]>("list_datasets");
}

export async function importKmz(): Promise<ImportResult | null> {
  guard();
  const path = await open({
    multiple: false,
    filters: [{ name: "KMZ or KML", extensions: ["kmz", "kml"] }],
  });
  if (typeof path !== "string") return null;
  return invoke<ImportResult>("import_kmz", { path });
}

export async function previewArea(
  datasetId: number,
  lon: number,
  lat: number,
  radiusM: number,
): Promise<Preview> {
  guard();
  return invoke<Preview>("preview_area", { datasetId, lon, lat, radiusM });
}

export async function exportArea(
  datasetId: number,
  lon: number,
  lat: number,
  radiusM: number,
  clip: boolean,
): Promise<ExportResult | null> {
  guard();
  const path = await save({
    defaultPath: "geopoint-area.kmz",
    filters: [{ name: "KMZ", extensions: ["kmz"] }],
  });
  if (typeof path !== "string") return null;
  return invoke<ExportResult>("export_area", {
    datasetId,
    lon,
    lat,
    radiusM,
    clip,
    output: path,
  });
}

export async function mapPoints(
  datasetId: number,
  bbox: [number, number, number, number],
  limit: number,
): Promise<MapPoint[]> {
  guard();
  const [minLon, minLat, maxLon, maxLat] = bbox;
  return invoke<MapPoint[]>("map_points", {
    datasetId,
    minLon,
    minLat,
    maxLon,
    maxLat,
    limit,
  });
}

export function formatArea(m2: number): string {
  if (m2 <= 0) return "—";
  if (m2 < 10_000) return `${m2.toFixed(0)} m²`;
  if (m2 < 1_000_000) return `${(m2 / 10_000).toFixed(2)} ha`;
  return `${(m2 / 1_000_000).toFixed(2)} km²`;
}

export function formatLength(m: number): string {
  if (m <= 0) return "—";
  if (m < 1_000) return `${m.toFixed(0)} m`;
  return `${(m / 1_000).toFixed(1)} km`;
}
