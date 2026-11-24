import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open, save } from "@tauri-apps/plugin-dialog";
import { demoDatasets, demoMapShapes, demoPreview, demoSearch } from "./demo";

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
  archive_bytes: number;
}

export interface Storage {
  index_bytes: number;
  originals_bytes: number;
  datasets: number;
}

export interface Progress {
  phase: string;
  done: number;
  total: number;
  features: number;
}

/** Subscribe to import progress; resolves null in the browser demo. */
export async function onImportProgress(
  cb: (p: Progress) => void,
): Promise<UnlistenFn | null> {
  if (!isDesktop) return null;
  return listen<Progress>("import-progress", (e) => cb(e.payload));
}

export async function onExportProgress(
  cb: (p: Progress) => void,
): Promise<UnlistenFn | null> {
  if (!isDesktop) return null;
  return listen<Progress>("export-progress", (e) => cb(e.payload));
}

/** Ask the running import to stop; false when nothing is cancellable. */
export async function cancelOperation(): Promise<boolean> {
  if (!isDesktop) return false;
  return invoke<boolean>("cancel_operation");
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

export type AreaSpec =
  | { kind: "circle"; lon: number; lat: number; radiusM: number }
  | { kind: "polygon"; ring: [number, number][] };

export type FeatureCollection = {
  type: "FeatureCollection";
  features: unknown[];
};

export interface SearchHit {
  id: number;
  name: string | null;
  folder: string | null;
  lon: number | null;
  lat: number | null;
}

export interface MapView {
  collection: FeatureCollection;
  matched: number;
  returned: number;
  truncated: boolean;
}

function guard() {
  if (!isDesktop) {
    throw new Error("Choose a KMZ inside the GeoPoint desktop app.");
  }
}

/*
 * Outside the desktop shell every read goes to the browser demo backend, which
 * mirrors these DTOs from a small in-memory dataset. Writing (import/export)
 * still needs the Rust core, so those two stay guarded.
 */

export async function listDatasets(): Promise<Dataset[]> {
  if (!isDesktop) return demoDatasets();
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
  area: AreaSpec,
): Promise<Preview> {
  if (!isDesktop) return demoPreview(area);
  return invoke<Preview>("preview_area", { datasetId, area });
}

export async function exportArea(
  datasetId: number,
  area: AreaSpec,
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
    area,
    clip,
    output: path,
  });
}

export async function searchFeatures(
  datasetId: number,
  query: string,
  limit: number,
): Promise<SearchHit[]> {
  if (!isDesktop) return demoSearch(query, limit);
  return invoke<SearchHit[]>("search_features", { datasetId, query, limit });
}

export async function deleteDataset(
  datasetId: number,
  deleteOriginal: boolean,
): Promise<void> {
  guard();
  return invoke<void>("delete_dataset", { datasetId, deleteOriginal });
}

export async function storageStats(): Promise<Storage | null> {
  if (!isDesktop) return null;
  return invoke<Storage>("storage_stats");
}

export async function mapShapes(
  datasetId: number,
  bbox: [number, number, number, number],
  zoom: number,
): Promise<MapView> {
  if (!isDesktop) return demoMapShapes(bbox, zoom);
  const [minLon, minLat, maxLon, maxLat] = bbox;
  return invoke<MapView>("map_shapes", {
    datasetId,
    minLon,
    minLat,
    maxLon,
    maxLat,
    zoom,
  });
}

export function formatArea(m2: number): string {
  if (m2 <= 0) return "—";
  if (m2 < 10_000) return `${m2.toFixed(0)} m²`;
  if (m2 < 1_000_000) return `${(m2 / 10_000).toFixed(2)} ha`;
  return `${(m2 / 1_000_000).toFixed(2)} km²`;
}

export function formatBytes(bytes: number): string {
  if (bytes <= 0) return "0 MB";
  const mb = bytes / 1_048_576;
  if (mb < 1) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  if (mb < 1024) return `${mb.toFixed(1)} MB`;
  return `${(mb / 1024).toFixed(2)} GB`;
}

export function formatLength(m: number): string {
  if (m <= 0) return "—";
  if (m < 1_000) return `${m.toFixed(0)} m`;
  return `${(m / 1_000).toFixed(1)} km`;
}
