import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { confirm as confirmDialog, open, save } from "@tauri-apps/plugin-dialog";
import {
  demoDatasets,
  demoExplorerFacets,
  demoExplorerPage,
  demoFeatureDetail,
  demoMapShapes,
  demoSelection,
  demoSearch,
} from "./demo";

/** True only inside the packaged app; the browser build has no backend. */
export const isDesktop =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

/**
 * A yes/no question the person actually sees.
 *
 * `window.confirm` cannot be used in the packaged window. tauri-plugin-dialog
 * installs its own `window.confirm` that calls a command the plugin no longer
 * registers, so it returns a Promise — or nothing — instead of a boolean, and
 * the answer is silently "no": the dialog never appears and the guarded action
 * never runs. That is exactly how "delete this dataset" became a no-op.
 *
 * The plugin's `confirm` is the supported path: async, awaited, and a native
 * dialog that comes to the front instead of hiding behind the window. Browser
 * demo mode keeps the ordinary one.
 */
export async function askConfirm(
  message: string,
  title: string,
  kind: "info" | "warning" | "error" = "warning",
): Promise<boolean> {
  if (!isDesktop) return window.confirm(message);
  try {
    return await confirmDialog(message, { title, kind });
  } catch {
    // A dialog that cannot open must never be read as "yes".
    return false;
  }
}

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

/** Subscribe to operation progress; resolves null in the browser demo. */
export async function onProgress(
  cb: (p: Progress) => void,
): Promise<UnlistenFn | null> {
  if (!isDesktop) return null;
  return listen<Progress>("progress", (e) => cb(e.payload));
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

/** What the report holds, for the status line after writing it. */
export interface PdfResult {
  output: string;
  pages: number;
  features: number;
}

/** What the workbook holds, for the status line after writing it. */
export interface XlsxResult {
  output: string;
  features: number;
  attributes: number;
  folders: number;
  sheets: string[];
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

/**
 * The export-ready result set: what an area selects, from which dataset, and
 * what that selection measures. One object for every writer to describe.
 */
export interface ExportSelection {
  dataset_id: number;
  dataset_name: string;
  features: number;
  sample: string[];
  unnamed: number;
  /** Features in the dataset with no location, which an area cannot select. */
  unplaced: number;
  totals: Totals;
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

/** One place an address search found. */
export interface AddressResult {
  display_name: string;
  lat: number;
  lon: number;
  /** Nominatim's `type`: `house`, `road`, `city`, … */
  kind: string | null;
  /** `(west, south, east, north)`, when the provider sent a box. */
  bbox: [number, number, number, number] | null;
}

/** What one deliberate address search returned. */
export interface AddressSearch {
  results: AddressResult[];
  /** True when the answer came from the disk cache, not the network. */
  cached: boolean;
  /** Shown with the results: the data is ODbL. */
  attribution: string;
}

export interface MapView {
  collection: FeatureCollection;
  matched: number;
  returned: number;
  truncated: boolean;
}

/** Everything the inspector shows about one placemark. */
export interface FeatureDetail {
  id: number;
  dataset_id: number;
  name: string | null;
  description: string | null;
  geom_type: string | null;
  folder: string | null;
  source_id: string | null;
  bbox: [number, number, number, number] | null;
  centroid: [number, number] | null;
  time_begin: string | null;
  time_end: string | null;
  area_m2: number;
  length_m: number;
  attributes: [string, string][];
  raw_xml: string | null;
  raw_xml_truncated: boolean;
}

/** Which column the explorer table is ordered by. */
export type ExplorerSort = "id" | "name" | "folder" | "type" | "area" | "length";

/** One page request: what to show, in what order, and where to start. */
export interface ExplorerQuery {
  datasetId: number;
  text: string | null;
  /**
   * One of the plain words the filter offers — `area`, `line`, `point` — or a
   * geometry name as the file spells it. The store expands a word to every
   * name it covers, so `area` finds `Polygon` and `MultiPolygon` alike.
   */
  geomType: string | null;
  folder: string | null;
  sort: ExplorerSort;
  descending: boolean;
  limit: number;
  offset: number;
}

/** One row of the explorer table. */
export interface ExplorerRow {
  id: number;
  name: string | null;
  folder: string | null;
  geom_type: string | null;
  area_m2: number;
  length_m: number;
}

/** One page, with the total so the UI can page honestly. */
export interface ExplorerPage {
  total: number;
  offset: number;
  rows: ExplorerRow[];
}

/** The filter values a dataset can offer, and how many features it holds. */
export interface ExplorerFacets {
  total: number;
  types: [string, number][];
  folders: string[];
}

/** A saved area, in the shape the preferences file keeps. */
export interface AreaShape {
  kind: string;
  lon: number;
  lat: number;
  radius_m: number;
  ring: [number, number][];
}

export interface SavedArea {
  id: string;
  name: string;
  dataset_id: number | null;
  dataset_name: string | null;
  shape: AreaShape;
  created_at: number;
}

/** Where the window was the last time it closed. */
export interface Session {
  dataset_id: number | null;
  center: [number, number] | null;
  zoom: number | null;
  radius_m: number | null;
  mode: string | null;
  ring: [number, number][];
  clip: boolean;
  basemap: string | null;
  /** Display unit ids (`m`, `km`, `ft`, `mi`); null in a file from before them. */
  length_unit: string | null;
  /** Display unit ids (`m2`, `ha`, `acre`, `km2`, `sqmi`); null when unset. */
  area_unit: string | null;
}

export interface Settings {
  data_root: string;
  library_root: string;
  storage_root: string | null;
  requires_restart: boolean;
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

/**
 * Measure an area without writing anything.
 *
 * The Export Center holds this between choosing an area and writing files, so
 * every format reports the same count, land and road.
 */
export async function prepareExport(
  datasetId: number,
  area: AreaSpec,
): Promise<ExportSelection> {
  if (!isDesktop) return demoSelection(datasetId, area);
  return invoke<ExportSelection>("prepare_export", { datasetId, area });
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

/**
 * Look up an address or place name once.
 *
 * Deliberately not called while the user types: the public Nominatim policy
 * forbids autocomplete, and the app enforces a second between requests.
 */
export async function searchAddress(
  query: string,
  limit = 5,
): Promise<AddressSearch> {
  guard();
  return invoke<AddressSearch>("search_address", { query, limit });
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

export async function featureDetail(featureId: number): Promise<FeatureDetail> {
  if (!isDesktop) return demoFeatureDetail(featureId);
  return invoke<FeatureDetail>("feature_detail", { featureId });
}

export async function sessionGet(): Promise<Session | null> {
  if (!isDesktop) return null;
  return invoke<Session>("session_get");
}

export async function sessionPut(session: Session): Promise<void> {
  if (!isDesktop) return;
  await invoke("session_put", { session });
}

export async function areasGet(): Promise<SavedArea[]> {
  if (!isDesktop) return [];
  return invoke<SavedArea[]>("areas_get");
}

export async function areasAdd(
  name: string,
  datasetId: number | null,
  datasetName: string | null,
  area: AreaSpec,
): Promise<SavedArea[]> {
  guard();
  return invoke<SavedArea[]>("areas_add", { name, datasetId, datasetName, area });
}

export async function areasDelete(id: string): Promise<SavedArea[]> {
  if (!isDesktop) return [];
  return invoke<SavedArea[]>("areas_delete", { id });
}

export async function settingsGet(): Promise<Settings | null> {
  if (!isDesktop) return null;
  return invoke<Settings>("settings_get");
}

/** One row of the first-run check. */
export interface DiagnosticCheck {
  label: string;
  level: "ok" | "warn" | "bad";
  detail: string;
}

/** What the first-run check found on this machine. */
export interface Diagnostics {
  report: string;
  checks: DiagnosticCheck[];
  overall: "ok" | "warn" | "bad";
  data_root: string;
  library_root: string;
  logs_dir: string;
  report_path: string | null;
}

/** Inspect WebView2, the two folders and free space, without writing anything. */
export async function diagnostics(): Promise<Diagnostics | null> {
  if (!isDesktop) return null;
  return invoke<Diagnostics>("diagnostics");
}

/** Run the checks and write the one-page report next to the library. */
export async function saveDiagnostics(): Promise<Diagnostics | null> {
  if (!isDesktop) return null;
  return invoke<Diagnostics>("save_diagnostics");
}

/** Open one of GeoPoint's own folders in Explorer. */
export async function openFolder(
  which: "data" | "logs" | "library",
): Promise<string | null> {
  if (!isDesktop) return null;
  return invoke<string>("open_folder", { which });
}

/** Pick a different library location; it is used from the next start. */
export async function chooseStorageRoot(): Promise<Settings | null> {
  guard();
  const dir = await open({
    directory: true,
    multiple: false,
    title: "Choose where GeoPoint keeps its library",
  });
  if (typeof dir !== "string") return null;
  return invoke<Settings>("set_storage_root", { path: dir });
}

export async function useDefaultStorageRoot(): Promise<Settings | null> {
  guard();
  return invoke<Settings>("set_storage_root", { path: null });
}

export async function exportAreaCsv(
  datasetId: number,
  area: AreaSpec,
): Promise<{ output: string; rows: number } | null> {
  guard();
  const path = await save({
    defaultPath: "geopoint-area.csv",
    filters: [{ name: "CSV", extensions: ["csv"] }],
  });
  if (typeof path !== "string") return null;
  return invoke<{ output: string; rows: number }>("export_area_csv", {
    datasetId,
    area,
    output: path,
  });
}

export async function exportAreaSummary(
  datasetId: number,
  area: AreaSpec,
): Promise<{ output: string; features: number } | null> {
  guard();
  const path = await save({
    defaultPath: "geopoint-area-summary.html",
    filters: [{ name: "HTML summary", extensions: ["html"] }],
  });
  if (typeof path !== "string") return null;
  return invoke<{ output: string; features: number }>("export_area_summary", {
    datasetId,
    area,
    output: path,
  });
}

export async function exportAreaXlsx(
  datasetId: number,
  area: AreaSpec,
): Promise<XlsxResult | null> {
  guard();
  const path = await save({
    defaultPath: "geopoint-area.xlsx",
    filters: [{ name: "Excel workbook", extensions: ["xlsx"] }],
  });
  if (typeof path !== "string") return null;
  return invoke<XlsxResult>("export_area_xlsx", {
    datasetId,
    area,
    output: path,
  });
}

export async function exportAreaPdf(
  datasetId: number,
  area: AreaSpec,
): Promise<PdfResult | null> {
  guard();
  const path = await save({
    defaultPath: "geopoint-area-report.pdf",
    filters: [{ name: "PDF report", extensions: ["pdf"] }],
  });
  if (typeof path !== "string") return null;
  return invoke<PdfResult>("export_area_pdf", {
    datasetId,
    area,
    output: path,
  });
}

export async function explorerPage(query: ExplorerQuery): Promise<ExplorerPage> {
  if (!isDesktop) return demoExplorerPage(query);
  return invoke<ExplorerPage>("explorer_page", { query });
}

export async function explorerFacets(datasetId: number): Promise<ExplorerFacets> {
  if (!isDesktop) return demoExplorerFacets(datasetId);
  return invoke<ExplorerFacets>("explorer_facets", { datasetId });
}

/** Show a written file in Explorer, selected. */
export async function revealFile(path: string): Promise<void> {
  if (!isDesktop) return;
  await invoke("reveal_file", { path });
}

/** Open a written file with its associated application (Google Earth for a KMZ). */
export async function openFile(path: string): Promise<void> {
  if (!isDesktop) return;
  await invoke("open_file", { path });
}

export function formatBytes(bytes: number): string {
  if (bytes <= 0) return "0 MB";
  const mb = bytes / 1_048_576;
  if (mb < 1) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  if (mb < 1024) return `${mb.toFixed(1)} MB`;
  return `${(mb / 1024).toFixed(2)} GB`;
}
