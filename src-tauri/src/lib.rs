//! The desktop shell: thin commands over `geopoint-app`, which owns all the
//! behaviour and is tested without a window.
//!
//! Build a release with `--features custom-protocol`: that feature is what
//! embeds the front end, and a release without it opens on the dev URL.

// A release build without `custom-protocol` embeds no front end and asks for
// `devUrl` (http://localhost:1420) instead, so the window shows a browser
// "localhost refused to connect" page. Fail the build rather than ship that.
#[cfg(all(not(debug_assertions), not(feature = "custom-protocol")))]
compile_error!(
    "release builds must enable the custom-protocol feature: \
     cargo build --release --features custom-protocol"
);

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use geopoint_app::area::{Area, ExportMode};
use geopoint_app::prefs::{self, AreaShape, SavedArea, Session};
use geopoint_app::sysinfo::{self, LibraryFacts};
use geopoint_app::{ExportPhase, ExportProgress, ImportPhase, Library};
use geopoint_core::search::{Circle, Point};
use geopoint_core::store::{ExplorerFilter, ExplorerSort, MapGeometry};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager, State};

struct AppState {
    library: Mutex<Library>,
    /// Set while a cancellable operation runs, so a second command can stop it.
    cancel: Mutex<Option<Arc<AtomicBool>>>,
    /// App-data root, where preferences and crash reports live. The library
    /// may be elsewhere.
    data_root: PathBuf,
    /// Where the open library lives. Kept separately so the diagnostics panel
    /// can name it while an import holds the library lock.
    library_root: PathBuf,
    /// Held for the life of the process: the OS drops the advisory lock when
    /// this process ends, which is what tells a second launch to stand down.
    _instance_lock: File,
}

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// What the UI picked: a radius around a point, or a drawn ring.
///
/// `rename_all` renames the variants; `rename_all_fields` is what carries the
/// camelCase into the fields, so the window's `radiusM` arrives as `radius_m`.
/// Without it the circle variant demanded a `radius_m` key nothing sends, and
/// every area command — preview, save and export — failed with "missing field
/// `radius_m`".
#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum AreaDto {
    Circle {
        lon: f64,
        lat: f64,
        radius_m: f64,
    },
    Polygon {
        /// Drawing order, not closed; the core closes it.
        ring: Vec<(f64, f64)>,
    },
}

impl AreaDto {
    fn to_area(&self) -> Area {
        match self {
            AreaDto::Circle { lon, lat, radius_m } => Area::Circle(Circle {
                lon: *lon,
                lat: *lat,
                radius_m: *radius_m,
            }),
            AreaDto::Polygon { ring } => Area::Polygon(
                ring.iter()
                    .map(|&(lon, lat)| Point { lon, lat })
                    .collect(),
            ),
        }
    }

    /// The same area, in the shape the preferences file keeps.
    fn to_shape(&self) -> AreaShape {
        match self {
            AreaDto::Circle { lon, lat, radius_m } => AreaShape::circle(*lon, *lat, *radius_m),
            AreaDto::Polygon { ring } => AreaShape::polygon(ring.clone()),
        }
    }
}

#[derive(Serialize)]
struct DatasetDto {
    id: i64,
    name: String,
    features: i64,
    folders: i64,
    styles: i64,
    bounds: Option<(f64, f64, f64, f64)>,
    unsupported: Vec<(String, i64)>,
    archive_bytes: u64,
}

/// Progress for whichever long operation is running. `done`/`total` are zero
/// when a phase has no measurable total (export selects/writes/validates).
#[derive(Clone, Serialize)]
struct ProgressDto {
    phase: String,
    done: u64,
    total: u64,
    features: usize,
}

#[derive(Serialize)]
struct StorageDto {
    index_bytes: u64,
    originals_bytes: u64,
    datasets: usize,
}

#[derive(Serialize)]
struct ImportDto {
    dataset_id: i64,
    name: String,
    features: usize,
    folders: usize,
    styles: usize,
    deduplicated: bool,
    unsupported: Vec<(String, i64)>,
}

#[derive(Serialize)]
struct TotalsDto {
    area_m2: f64,
    length_m: f64,
    polygons: usize,
    lines: usize,
    points: usize,
}

/// The export-ready result set, as the Export Center receives it. The feature
/// ids stay in Rust: the window only needs what the selection contains.
#[derive(Serialize)]
struct SelectionDto {
    dataset_id: i64,
    dataset_name: String,
    features: usize,
    sample: Vec<String>,
    unnamed: usize,
    unplaced: usize,
    totals: TotalsDto,
}

#[derive(Serialize)]
struct ExportDto {
    output: String,
    features: usize,
    folders: usize,
    styles: usize,
    resources: usize,
    validation_ok: bool,
    mismatches: Vec<String>,
    warnings: Vec<String>,
    area_m2: f64,
    length_m: f64,
}

#[derive(Serialize)]
struct SearchHitDto {
    id: i64,
    name: Option<String>,
    folder: Option<String>,
    lon: Option<f64>,
    lat: Option<f64>,
}

/// One viewport answer, with the count so the UI can admit truncation.
#[derive(Serialize)]
struct MapViewDto {
    collection: serde_json::Value,
    matched: usize,
    returned: usize,
    truncated: bool,
}

#[derive(Serialize)]
struct FeatureDetailDto {
    id: i64,
    dataset_id: i64,
    name: Option<String>,
    description: Option<String>,
    geom_type: Option<String>,
    folder: Option<String>,
    source_id: Option<String>,
    bbox: Option<(f64, f64, f64, f64)>,
    centroid: Option<(f64, f64)>,
    time_begin: Option<String>,
    time_end: Option<String>,
    area_m2: f64,
    length_m: f64,
    attributes: Vec<(String, String)>,
    raw_xml: Option<String>,
    raw_xml_truncated: bool,
}

/// What the explorer table asked for. An absent filter is absent, not empty.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExplorerQueryDto {
    dataset_id: i64,
    text: Option<String>,
    geom_type: Option<String>,
    folder: Option<String>,
    sort: Option<String>,
    descending: bool,
    limit: usize,
    offset: usize,
}

impl ExplorerQueryDto {
    fn to_filter(&self) -> ExplorerFilter {
        let mut filter = ExplorerFilter::new(self.dataset_id);
        filter.text = self.text.clone().filter(|t| !t.trim().is_empty());
        filter.geom_type = self.geom_type.clone().filter(|t| !t.is_empty());
        filter.folder = self.folder.clone().filter(|f| !f.is_empty());
        filter.sort = match self.sort.as_deref() {
            Some("name") => ExplorerSort::Name,
            Some("folder") => ExplorerSort::Folder,
            Some("type") => ExplorerSort::Type,
            Some("area") => ExplorerSort::Area,
            Some("length") => ExplorerSort::Length,
            _ => ExplorerSort::Id,
        };
        filter.descending = self.descending;
        filter.limit = self.limit;
        filter.offset = self.offset;
        filter
    }
}

#[derive(Serialize)]
struct ExplorerRowDto {
    id: i64,
    name: Option<String>,
    folder: Option<String>,
    geom_type: Option<String>,
    area_m2: f64,
    length_m: f64,
}

#[derive(Serialize)]
struct ExplorerPageDto {
    total: usize,
    offset: usize,
    rows: Vec<ExplorerRowDto>,
}

#[derive(Serialize)]
struct ExplorerFacetsDto {
    total: usize,
    types: Vec<(String, i64)>,
    folders: Vec<String>,
}

#[derive(Serialize)]
struct SettingsDto {
    data_root: String,
    library_root: String,
    storage_root: Option<String>,
    requires_restart: bool,
}

#[derive(Serialize)]
struct CheckDto {
    label: &'static str,
    level: &'static str,
    detail: String,
}

#[derive(Serialize)]
struct DiagnosticsDto {
    report: String,
    checks: Vec<CheckDto>,
    overall: &'static str,
    data_root: String,
    library_root: String,
    logs_dir: String,
    /// Set once the report has been written to disk.
    report_path: Option<String>,
}

#[derive(Serialize)]
struct CsvDto {
    output: String,
    rows: usize,
}

#[derive(Serialize)]
struct SummaryDto {
    output: String,
    features: usize,
}

#[derive(Serialize)]
struct XlsxDto {
    output: String,
    features: usize,
    attributes: usize,
    folders: usize,
    sheets: Vec<&'static str>,
}

#[derive(Serialize)]
struct PdfDto {
    output: String,
    pages: usize,
    features: usize,
}

/// Import off the main thread, reporting progress and honouring cancel.
#[tauri::command]
async fn import_kmz(app: AppHandle, path: String) -> Result<ImportDto, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let cancel = Arc::new(AtomicBool::new(false));
        *state.cancel.lock().map_err(err)? = Some(cancel.clone());
        let result = {
            let mut lib = state.library.lock().map_err(err)?;
            lib.import_with(Path::new(&path), None, &cancel, &mut |p| {
                let phase = match p.phase {
                    ImportPhase::Reading => "reading",
                    ImportPhase::Copying => "copying",
                    ImportPhase::Indexing => "indexing",
                    ImportPhase::Verifying => "verifying",
                };
                let _ = app.emit(
                    "progress",
                    ProgressDto {
                        phase: phase.to_string(),
                        done: p.done,
                        total: p.total,
                        features: p.features,
                    },
                );
            })
        };
        *state.cancel.lock().map_err(err)? = None;
        let summary = result.map_err(err)?;
        Ok(ImportDto {
            dataset_id: summary.dataset_id,
            name: summary.name,
            features: summary.features,
            folders: summary.folders,
            styles: summary.styles,
            deduplicated: summary.deduplicated,
            unsupported: summary.unsupported,
        })
    })
    .await
    .map_err(err)?
}

/// Register a fresh flag so `cancel_operation` can stop the export about to run.
fn begin_cancel(state: &AppState) -> Result<Arc<AtomicBool>, String> {
    let cancel = Arc::new(AtomicBool::new(false));
    *state.cancel.lock().map_err(err)? = Some(cancel.clone());
    Ok(cancel)
}

/// Drop the flag once the operation returns, so a later Cancel does not pretend
/// to stop something that has already finished.
fn end_cancel(state: &AppState) {
    if let Ok(mut slot) = state.cancel.lock() {
        *slot = None;
    }
}

/// Forward an export's counts to the window's one progress bar.
fn emit_export(app: &AppHandle, p: ExportProgress) {
    let phase = match p.phase {
        ExportPhase::Selecting => "selecting",
        ExportPhase::Writing => "writing",
        ExportPhase::Validating => "validating",
    };
    let _ = app.emit(
        "progress",
        ProgressDto {
            phase: phase.to_string(),
            done: p.done as u64,
            total: p.total as u64,
            features: p.done,
        },
    );
}

/// Stop the import or export that is currently running, if any.
#[tauri::command]
fn cancel_operation(state: State<'_, AppState>) -> bool {
    match state.cancel.lock() {
        Ok(slot) => slot
            .as_ref()
            .map(|flag| {
                flag.store(true, Ordering::Relaxed);
                true
            })
            .unwrap_or(false),
        Err(_) => false,
    }
}

// Every command that touches the library runs on the blocking pool. A long
// import holds the library lock, and a synchronous command waiting on it would
// occupy the main thread and freeze the window.
#[tauri::command]
async fn list_datasets(app: AppHandle) -> Result<Vec<DatasetDto>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let lib = state.library.lock().map_err(err)?;
        let datasets = lib.datasets().map_err(err)?;
        Ok(datasets
            .into_iter()
            .map(|d| DatasetDto {
                id: d.id,
                name: d.name,
                features: d.features,
                folders: d.folders,
                styles: d.styles,
                bounds: d.bounds,
                unsupported: d.unsupported,
                archive_bytes: d.archive_bytes,
            })
            .collect())
    })
    .await
    .map_err(err)?
}

/// Remove a dataset from the index, optionally with its stored original.
#[tauri::command]
async fn delete_dataset(
    app: AppHandle,
    dataset_id: i64,
    delete_original: bool,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let mut lib = state.library.lock().map_err(err)?;
        lib.delete_dataset(dataset_id, delete_original).map_err(err)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
async fn storage_stats(app: AppHandle) -> Result<StorageDto, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let lib = state.library.lock().map_err(err)?;
        let s = lib.storage().map_err(err)?;
        Ok(StorageDto {
            index_bytes: s.index_bytes,
            originals_bytes: s.originals_bytes,
            datasets: s.datasets,
        })
    })
    .await
    .map_err(err)?
}

/// Measure what an area would export, without writing anything.
///
/// This is the object Phase 6's Export Center holds between "the user picked
/// this" and "write the KMZ, XLSX and PDF": one result set and one measurement
/// summary, instead of each writer selecting the area again.
#[tauri::command]
async fn prepare_export(
    app: AppHandle,
    dataset_id: i64,
    area: AreaDto,
) -> Result<SelectionDto, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let lib = state.library.lock().map_err(err)?;
        let s = lib
            .prepare_export(dataset_id, &area.to_area())
            .map_err(err)?;
        let features = s.features();
        Ok(SelectionDto {
            dataset_id: s.dataset_id,
            dataset_name: s.dataset_name,
            features,
            sample: s.sample,
            unnamed: s.unnamed,
            unplaced: s.unplaced,
            totals: TotalsDto {
                area_m2: s.totals.area_m2,
                length_m: s.totals.length_m,
                polygons: s.totals.polygons,
                lines: s.totals.lines,
                points: s.totals.points,
            },
        })
    })
    .await
    .map_err(err)?
}

/// Export off the main thread, reporting which phase is running.
#[tauri::command]
async fn export_area(
    app: AppHandle,
    dataset_id: i64,
    area: AreaDto,
    clip: bool,
    output: String,
) -> Result<ExportDto, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let lib = state.library.lock().map_err(err)?;
        let mode = if clip {
            ExportMode::ClipToArea
        } else {
            ExportMode::WholeFeatures
        };
        let cancel = begin_cancel(&state)?;
        let exported = lib.export_area_cancellable(
            dataset_id,
            &area.to_area(),
            mode,
            Path::new(&output),
            Some("Exported by GeoPoint".to_string()),
            &cancel,
            &mut |p| emit_export(&app, p),
        );
        end_cancel(&state);
        let result = exported.map_err(err)?;
        let s = result.summary;
        Ok(ExportDto {
            output: s.output.display().to_string(),
            features: s.features,
            folders: s.folders,
            styles: s.styles,
            resources: s.resources,
            validation_ok: s.validation_ok,
            mismatches: s.mismatches,
            warnings: s.warnings,
            area_m2: s.totals.area_m2,
            length_m: s.totals.length_m,
        })
    })
    .await
    .map_err(err)?
}

#[tauri::command]
async fn search_features(
    app: AppHandle,
    dataset_id: i64,
    query: String,
    limit: usize,
) -> Result<Vec<SearchHitDto>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let lib = state.library.lock().map_err(err)?;
        let hits = lib.search(dataset_id, &query, limit).map_err(err)?;
        Ok(hits
            .into_iter()
            .map(|h| SearchHitDto {
                id: h.id,
                name: h.name,
                folder: h.folder,
                lon: h.lon,
                lat: h.lat,
            })
            .collect())
    })
    .await
    .map_err(err)?
}

#[tauri::command]
async fn explorer_page(
    app: AppHandle,
    query: ExplorerQueryDto,
) -> Result<ExplorerPageDto, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let lib = state.library.lock().map_err(err)?;
        let page = lib.explorer_page(&query.to_filter()).map_err(err)?;
        Ok(ExplorerPageDto {
            total: page.total,
            offset: page.offset,
            rows: page
                .rows
                .into_iter()
                .map(|r| ExplorerRowDto {
                    id: r.id,
                    name: r.name,
                    folder: r.folder,
                    geom_type: r.geom_type,
                    area_m2: r.area_m2,
                    length_m: r.length_m,
                })
                .collect(),
        })
    })
    .await
    .map_err(err)?
}

#[tauri::command]
async fn explorer_facets(app: AppHandle, dataset_id: i64) -> Result<ExplorerFacetsDto, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let lib = state.library.lock().map_err(err)?;
        let facets = lib.explorer_facets(dataset_id).map_err(err)?;
        Ok(ExplorerFacetsDto {
            total: facets.total,
            types: facets.types,
            folders: facets.folders,
        })
    })
    .await
    .map_err(err)?
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn map_shapes(
    app: AppHandle,
    dataset_id: i64,
    min_lon: f64,
    min_lat: f64,
    max_lon: f64,
    max_lat: f64,
    zoom: f64,
) -> Result<MapViewDto, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let lib = state.library.lock().map_err(err)?;
        let view = lib
            .map_shapes_at_zoom(dataset_id, (min_lon, min_lat, max_lon, max_lat), zoom)
            .map_err(err)?;

    // One Feature per part so MapLibre can style polygons, lines and points
    // with three filters instead of understanding GeometryCollection.
    let mut features = Vec::new();
    for shape in &view.shapes {
        let name = shape.name.clone().unwrap_or_default();
        for part in &shape.parts {
            let geometry = match part {
                MapGeometry::Point(lon, lat) => json!({
                    "type": "Point",
                    "coordinates": [lon, lat],
                }),
                MapGeometry::Line(path) => json!({
                    "type": "LineString",
                    "coordinates": path,
                }),
                MapGeometry::Polygon(rings) => json!({
                    "type": "Polygon",
                    "coordinates": rings,
                }),
            };
            features.push(json!({
                "type": "Feature",
                "properties": { "id": shape.id, "name": name },
                "geometry": geometry,
            }));
        }
    }

        Ok(MapViewDto {
            collection: json!({ "type": "FeatureCollection", "features": features }),
            matched: view.matched,
            returned: view.shapes.len(),
            truncated: view.truncated(),
        })
    })
    .await
    .map_err(err)?
}

/// Everything the inspector shows about one placemark.
#[tauri::command]
async fn feature_detail(app: AppHandle, feature_id: i64) -> Result<FeatureDetailDto, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let lib = state.library.lock().map_err(err)?;
        let d = lib.feature_detail(feature_id).map_err(err)?;
        Ok(FeatureDetailDto {
            id: d.id,
            dataset_id: d.dataset_id,
            name: d.name,
            description: d.description,
            geom_type: d.geom_type,
            folder: d.folder_path,
            source_id: d.source_id,
            bbox: d.bbox,
            centroid: d.centroid,
            time_begin: d.time_begin,
            time_end: d.time_end,
            area_m2: d.area_m2,
            length_m: d.length_m,
            attributes: d.attributes,
            raw_xml: d.raw_xml,
            raw_xml_truncated: d.raw_xml_truncated,
        })
    })
    .await
    .map_err(err)?
}

/// One place from an address search, as the window needs it.
#[derive(Serialize)]
struct AddressDto {
    display_name: String,
    lat: f64,
    lon: f64,
    kind: Option<String>,
    /// `(west, south, east, north)`.
    bbox: Option<[f64; 4]>,
}

#[derive(Serialize)]
struct AddressSearchDto {
    results: Vec<AddressDto>,
    /// True when the answer came from the disk cache, not the network.
    cached: bool,
    attribution: String,
}

/// One deliberate address search: Nominatim, rate-limited and cached by the
/// app layer. Never called while the user types — the policy forbids
/// autocomplete — and the endpoint is the user's if `prefs.json` sets one.
#[tauri::command]
async fn search_address(
    app: AppHandle,
    query: String,
    limit: Option<usize>,
) -> Result<AddressSearchDto, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let data_root = app.state::<AppState>().data_root.clone();
        let endpoint = prefs::load(&data_root).geocode_endpoint;
        let options = geopoint_app::geocode::Options::with_endpoint(endpoint.as_deref());
        let found = geopoint_app::geocode::search(
            &data_root,
            &options,
            &geopoint_app::geocode::UreqTransport,
            &query,
            limit.unwrap_or(5),
        )
        .map_err(err)?;
        Ok(AddressSearchDto {
            results: found
                .results
                .into_iter()
                .map(|r| AddressDto {
                    display_name: r.display_name,
                    lat: r.lat,
                    lon: r.lon,
                    kind: r.kind,
                    bbox: r.bbox,
                })
                .collect(),
            cached: found.cached,
            attribution: geopoint_app::geocode::ATTRIBUTION.to_string(),
        })
    })
    .await
    .map_err(err)?
}

#[tauri::command]
fn session_get(state: State<'_, AppState>) -> Result<Session, String> {
    Ok(prefs::load(&state.data_root).session)
}

/// Remember where the window was, so the next start is not a blank map.
#[tauri::command]
fn session_put(state: State<'_, AppState>, session: Session) -> Result<(), String> {
    let mut all = prefs::load(&state.data_root);
    all.session = session;
    prefs::save(&state.data_root, &all).map_err(err)
}

#[tauri::command]
fn areas_get(state: State<'_, AppState>) -> Result<Vec<SavedArea>, String> {
    Ok(prefs::load(&state.data_root).saved_areas)
}

#[tauri::command]
fn areas_add(
    state: State<'_, AppState>,
    name: String,
    dataset_id: Option<i64>,
    dataset_name: Option<String>,
    area: AreaDto,
) -> Result<Vec<SavedArea>, String> {
    let mut all = prefs::load(&state.data_root);
    all.add_area(&name, dataset_id, dataset_name, area.to_shape());
    prefs::save(&state.data_root, &all).map_err(err)?;
    Ok(all.saved_areas)
}

#[tauri::command]
fn areas_delete(state: State<'_, AppState>, id: String) -> Result<Vec<SavedArea>, String> {
    let mut all = prefs::load(&state.data_root);
    all.remove_area(&id);
    prefs::save(&state.data_root, &all).map_err(err)?;
    Ok(all.saved_areas)
}

#[tauri::command]
fn settings_get(state: State<'_, AppState>) -> Result<SettingsDto, String> {
    let all = prefs::load(&state.data_root);
    let library_root = all
        .storage_root
        .clone()
        .unwrap_or_else(|| state.data_root.display().to_string());
    Ok(SettingsDto {
        data_root: state.data_root.display().to_string(),
        library_root,
        storage_root: all.storage_root,
        requires_restart: false,
    })
}

/// Move the library. The open one keeps working until the app restarts, so the
/// answer says so rather than pretending the move already happened.
#[tauri::command]
fn set_storage_root(
    state: State<'_, AppState>,
    path: Option<String>,
) -> Result<SettingsDto, String> {
    let mut all = prefs::load(&state.data_root);
    all.storage_root = match path {
        Some(p) if !p.trim().is_empty() => {
            let dir = PathBuf::from(p.trim());
            std::fs::create_dir_all(&dir).map_err(err)?;
            Some(dir.display().to_string())
        }
        _ => None,
    };
    prefs::save(&state.data_root, &all).map_err(err)?;
    let library_root = all
        .storage_root
        .clone()
        .unwrap_or_else(|| state.data_root.display().to_string());
    Ok(SettingsDto {
        data_root: state.data_root.display().to_string(),
        library_root,
        storage_root: all.storage_root,
        requires_restart: true,
    })
}

/// Hand a path to Windows: a folder opens in Explorer, a file in whatever is
/// associated with it.
///
/// This goes through `ShellExecuteW`, not `cmd /C start`: no shell is involved,
/// so nothing re-parses the path, and it is handed over as one wide string
/// exactly as Windows stores it.
fn shell_open(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        fn wide(value: &std::ffi::OsStr) -> Vec<u16> {
            value.encode_wide().chain(std::iter::once(0)).collect()
        }

        let verb: Vec<u16> = "open\0".encode_utf16().collect();
        let path_wide = wide(path.as_os_str());
        // SAFETY: both strings are NUL-terminated and outlive the call; no
        // window handle, parameter string or working directory is passed; the
        // return value is interpreted as a status code, never dereferenced.
        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                path_wide.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        match geopoint_app::windows::open_result_text(result as isize) {
            None => Ok(()),
            Some(message) => Err(message),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err("opening folders is only available in the Windows build".to_string())
    }
}

/// The library numbers the diagnostics report shows, read without waiting on an
/// import: a panel that froze the window for the length of a 500 MB import would
/// be worse than one that says the counts are unavailable.
fn library_facts(state: &AppState) -> LibraryFacts {
    match state.library.try_lock() {
        Ok(lib) => {
            let storage = lib.storage().unwrap_or_default();
            let datasets = lib.datasets().unwrap_or_default();
            LibraryFacts {
                datasets: datasets.len(),
                features: datasets.iter().map(|d| d.features).sum(),
                index_bytes: storage.index_bytes,
                originals_bytes: storage.originals_bytes,
                locked: false,
            }
        }
        Err(_) => LibraryFacts {
            locked: true,
            ..LibraryFacts::default()
        },
    }
}

fn diagnostics_dto(d: &sysinfo::Diagnostics, report_path: Option<String>) -> DiagnosticsDto {
    DiagnosticsDto {
        report: sysinfo::report(d),
        checks: d
            .checks()
            .into_iter()
            .map(|c| CheckDto {
                label: c.label,
                level: c.level.as_str(),
                detail: c.detail,
            })
            .collect(),
        overall: d.overall().as_str(),
        data_root: d.data_root.display().to_string(),
        library_root: d.library_root.display().to_string(),
        logs_dir: d.logs_dir.display().to_string(),
        report_path,
    }
}

/// Check WebView2, both folders and free space, and build the one-page report
/// without writing it.
#[tauri::command]
async fn diagnostics(app: AppHandle) -> Result<DiagnosticsDto, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let d = sysinfo::collect(&state.data_root, &state.library_root, library_facts(&state));
        Ok(diagnostics_dto(&d, None))
    })
    .await
    .map_err(err)?
}

/// Write the report next to the library — or to the temporary folder when the
/// library is the thing that is broken — so it can be sent without retyping.
#[tauri::command]
async fn save_diagnostics(app: AppHandle) -> Result<DiagnosticsDto, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let d = sysinfo::collect(&state.data_root, &state.library_root, library_facts(&state));
        let text = sysinfo::report(&d);
        let path = sysinfo::write_report(&d.library_root, &std::env::temp_dir(), &text)
            .map_err(err)?;
        Ok(diagnostics_dto(&d, Some(path.display().to_string())))
    })
    .await
    .map_err(err)?
}

/// Open one of GeoPoint's own folders in Explorer.
///
/// The caller names the folder; it cannot pass a path, so this command cannot
/// be used to open anything outside the app's directories.
#[tauri::command]
fn open_folder(app: AppHandle, which: String) -> Result<String, String> {
    let state = app.state::<AppState>();
    let path = match which.as_str() {
        "data" => state.data_root.clone(),
        "logs" => state.data_root.join("logs"),
        "library" => state.library_root.clone(),
        other => return Err(format!("unknown folder: {other}")),
    };
    std::fs::create_dir_all(&path).map_err(err)?;
    shell_open(&path)?;
    Ok(path.display().to_string())
}

/// Show the export in its folder, with the file selected.
///
/// Explorer is spawned directly (no shell), and the argument is written to the
/// command line verbatim with `raw_arg`: `arg` would apply CRT quoting rules
/// that Explorer does not use. A path holding `&`, `,`, `%` or spaces is then
/// just a path. The quoting itself is built and tested in
/// `geopoint_app::windows`.
#[tauri::command]
fn reveal_file(path: String) -> Result<(), String> {
    let file = PathBuf::from(&path);
    if !file.exists() {
        return Err(format!("{path} is no longer there"));
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // explorer.exe reports exit code 1 even when it succeeds, so only the
        // spawn itself counts as a failure.
        std::process::Command::new("explorer.exe")
            .raw_arg(geopoint_app::windows::reveal_argument(&file))
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("could not start Explorer: {e}"))
    }
    #[cfg(not(windows))]
    {
        let _ = file;
        Err("revealing a file in Explorer is only available in the Windows build".to_string())
    }
}

/// Open a file with whatever Windows has associated with it. For an exported
/// `.kmz` with Google Earth installed, that is Google Earth.
#[tauri::command]
fn open_file(path: String) -> Result<(), String> {
    let file = PathBuf::from(&path);
    if !file.is_file() {
        return Err(format!("{path} is no longer there"));
    }
    shell_open(&file)
}

#[tauri::command]
async fn export_area_csv(
    app: AppHandle,
    dataset_id: i64,
    area: AreaDto,
    output: String,
) -> Result<CsvDto, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let lib = state.library.lock().map_err(err)?;
        let cancel = begin_cancel(&state)?;
        let result = lib.export_area_csv_with(
            dataset_id,
            &area.to_area(),
            Path::new(&output),
            &cancel,
            &mut |p| emit_export(&app, p),
        );
        end_cancel(&state);
        let report = result.map_err(err)?;
        Ok(CsvDto {
            output: report.output.display().to_string(),
            rows: report.rows,
        })
    })
    .await
    .map_err(err)?
}

#[tauri::command]
async fn export_area_summary(
    app: AppHandle,
    dataset_id: i64,
    area: AreaDto,
    output: String,
) -> Result<SummaryDto, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let lib = state.library.lock().map_err(err)?;
        let cancel = begin_cancel(&state)?;
        let result = lib.export_area_summary_with(
            dataset_id,
            &area.to_area(),
            Path::new(&output),
            &cancel,
            &mut |p| emit_export(&app, p),
        );
        end_cancel(&state);
        let report = result.map_err(err)?;
        Ok(SummaryDto {
            output: report.output.display().to_string(),
            features: report.features,
        })
    })
    .await
    .map_err(err)?
}

#[tauri::command]
async fn export_area_xlsx(
    app: AppHandle,
    dataset_id: i64,
    area: AreaDto,
    output: String,
) -> Result<XlsxDto, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let lib = state.library.lock().map_err(err)?;
        let cancel = begin_cancel(&state)?;
        let result = lib.export_area_xlsx_with(
            dataset_id,
            &area.to_area(),
            Path::new(&output),
            &cancel,
            &mut |p| emit_export(&app, p),
        );
        end_cancel(&state);
        let report = result.map_err(err)?;
        Ok(XlsxDto {
            output: report.output.display().to_string(),
            features: report.features,
            attributes: report.attributes,
            folders: report.folders,
            sheets: report.sheets,
        })
    })
    .await
    .map_err(err)?
}

#[tauri::command]
async fn export_area_pdf(
    app: AppHandle,
    dataset_id: i64,
    area: AreaDto,
    output: String,
) -> Result<PdfDto, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let lib = state.library.lock().map_err(err)?;
        let cancel = begin_cancel(&state)?;
        let result = lib.export_area_pdf_with(
            dataset_id,
            &area.to_area(),
            Path::new(&output),
            &cancel,
            &mut |p| emit_export(&app, p),
        );
        end_cancel(&state);
        let report = result.map_err(err)?;
        Ok(PdfDto {
            output: report.output.display().to_string(),
            pages: report.pages,
            features: report.features,
        })
    })
    .await
    .map_err(err)?
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let context = tauri::generate_context!();
    // The first breadcrumb is written before Tauri, the webview or the library
    // exist. When a launch dies in one of those, this file is the only trace,
    // so it is opened from the same folder rule Tauri uses rather than waiting
    // for `setup` to run.
    let hint = geopoint_app::startup::data_dir_for(&context.config().identifier);
    let startup = Arc::new(match &hint {
        Some(root) => geopoint_app::startup::StartupLog::open(&root.join("logs")),
        None => geopoint_app::startup::StartupLog::none(),
    });
    startup.note(
        "start",
        &format!(
            "GeoPoint {} on {} (pid {})",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::ARCH,
            std::process::id()
        ),
    );
    if let Ok(exe) = std::env::current_exe() {
        startup.note("exe", &exe.display().to_string());
    }
    if let Some(root) = &hint {
        // A panic while the webview is being created is otherwise invisible.
        let _ = geopoint_app::crash::install_panic_hook(&root.join("logs"));
    }

    let setup_log = startup.clone();
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            let data_root = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_root)?;
            let logs = data_root.join("logs");
            // The early hook pointed at the folder computed before Tauri ran.
            // When Tauri resolves the same folder it is already correct; when
            // it does not, the real folder gets its own hook as well.
            if hint.as_deref() != Some(data_root.as_path()) {
                let _ = geopoint_app::crash::install_panic_hook(&logs);
            }
            setup_log.retarget(&logs);
            setup_log.note("data-dir", &data_root.display().to_string());

            // One window at a time. The lock is advisory and released by the
            // OS when this process ends, so a crash cannot leave a stale one.
            let instance_lock = std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(data_root.join("instance.lock"))?;
            match instance_lock.try_lock() {
                Ok(()) => setup_log.note("lock", "acquired"),
                Err(std::fs::TryLockError::WouldBlock) => {
                    setup_log.note("lock", "another window holds the lock; standing down");
                    use tauri_plugin_dialog::DialogExt;
                    app.dialog()
                        .message("GeoPoint is already running. Switch to that window.")
                        .title("GeoPoint")
                        .blocking_show();
                    std::process::exit(0);
                }
                Err(std::fs::TryLockError::Error(e)) => {
                    setup_log.note("lock", &format!("failed: {e}"));
                    return Err(e.into());
                }
            }
            let stored = prefs::load(&data_root);
            let library_root = stored
                .storage_root
                .as_deref()
                .map(PathBuf::from)
                .unwrap_or_else(|| data_root.clone());
            std::fs::create_dir_all(&library_root)?;
            setup_log.note("library", &library_root.display().to_string());
            let library = Library::open(&library_root)?;
            app.manage(AppState {
                library: Mutex::new(library),
                cancel: Mutex::new(None),
                data_root,
                library_root,
                _instance_lock: instance_lock,
            });
            setup_log.note("state", "commands registered");
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            import_kmz,
            list_datasets,
            prepare_export,
            export_area,
            map_shapes,
            search_features,
            search_address,
            explorer_page,
            explorer_facets,
            delete_dataset,
            storage_stats,
            cancel_operation,
            feature_detail,
            session_get,
            session_put,
            areas_get,
            areas_add,
            areas_delete,
            settings_get,
            set_storage_root,
            reveal_file,
            open_file,
            open_folder,
            diagnostics,
            save_diagnostics,
            export_area_csv,
            export_area_summary,
            export_area_xlsx,
            export_area_pdf
        ]);

    let app = match builder.build(context) {
        Ok(app) => app,
        Err(e) => {
            // No window will ever show this, so it goes to the file.
            startup.note("build-failed", &e.to_string());
            return;
        }
    };
    let events = startup.clone();
    app.run(move |_app, event| match event {
        tauri::RunEvent::Ready => events.note("ready", "event loop is running"),
        tauri::RunEvent::Exit => events.note("exit", "clean exit"),
        _ => {}
    });
}

#[cfg(test)]
mod area_dto_tests {
    use super::AreaDto;

    // The window's `AreaSpec` (src/api.ts) is the other half of this contract.
    // v0.1.4 shipped without `rename_all_fields`, so the circle demanded a
    // `radius_m` key nothing sent and every area command failed in the shell;
    // these two cases are what was missing from the suite.
    #[test]
    fn circle_arrives_with_the_camel_case_radius() {
        let parsed: AreaDto = serde_json::from_str(
            r#"{"kind":"circle","lon":13.3777034,"lat":52.5162699,"radiusM":1609.344}"#,
        )
        .expect("the window's circle payload must deserialize");
        match parsed {
            AreaDto::Circle { lon, lat, radius_m } => {
                assert!((lon - 13.3777034).abs() < 1e-9);
                assert!((lat - 52.5162699).abs() < 1e-9);
                assert!((radius_m - 1609.344).abs() < 1e-9);
            }
            AreaDto::Polygon { .. } => panic!("a circle was parsed as a polygon"),
        }
    }

    #[test]
    fn polygon_arrives_as_lon_lat_pairs() {
        let parsed: AreaDto = serde_json::from_str(
            r#"{"kind":"polygon","ring":[[13.4,52.5],[13.5,52.5],[13.5,52.6]]}"#,
        )
        .expect("the window's ring payload must deserialize");
        match parsed {
            AreaDto::Polygon { ring } => assert_eq!(ring.len(), 3),
            AreaDto::Circle { .. } => panic!("a polygon was parsed as a circle"),
        }
    }
}
