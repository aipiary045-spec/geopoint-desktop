//! The desktop shell: thin commands over `geopoint-app`, which owns all the
//! behaviour and is tested without a window.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use geopoint_app::area::{Area, ExportMode};
use geopoint_app::{ExportPhase, ImportPhase, Library};
use geopoint_core::search::{Circle, Point};
use geopoint_core::store::MapGeometry;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager, State};

struct AppState {
    library: Mutex<Library>,
    /// Set while a cancellable operation runs, so a second command can stop it.
    cancel: Mutex<Option<Arc<AtomicBool>>>,
}

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// What the UI picked: a radius around a point, or a drawn ring.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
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

#[derive(Serialize)]
struct PreviewDto {
    count: usize,
    sample: Vec<String>,
    unnamed: usize,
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

/// Stop the import that is currently running, if any.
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

#[tauri::command]
async fn preview_area(
    app: AppHandle,
    dataset_id: i64,
    area: AreaDto,
) -> Result<PreviewDto, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let lib = state.library.lock().map_err(err)?;
        let preview = lib
            .preview_area(dataset_id, &area.to_area())
            .map_err(err)?;
        Ok(PreviewDto {
            count: preview.count,
            sample: preview.sample,
            unnamed: preview.unnamed,
            totals: TotalsDto {
                area_m2: preview.totals.area_m2,
                length_m: preview.totals.length_m,
                polygons: preview.totals.polygons,
                lines: preview.totals.lines,
                points: preview.totals.points,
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
        let result = lib
            .export_area_progress(
                dataset_id,
                &area.to_area(),
                mode,
                Path::new(&output),
                Some("Exported by GeoPoint".to_string()),
                &mut |p| {
                    let phase = match p {
                        ExportPhase::Selecting => "selecting",
                        ExportPhase::Writing => "writing",
                        ExportPhase::Validating => "validating",
                    };
                    let _ = app.emit(
                        "progress",
                        ProgressDto {
                            phase: phase.to_string(),
                            done: 0,
                            total: 0,
                            features: 0,
                        },
                    );
                },
            )
            .map_err(err)?;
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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let root = app.path().app_data_dir()?;
            std::fs::create_dir_all(&root)?;
            // Nothing else can show a panic in a windowed build; a failure to
            // install logging must not stop the app from starting.
            let _ = geopoint_app::crash::install_panic_hook(&root.join("logs"));
            let library = Library::open(&root)?;
            app.manage(AppState {
                library: Mutex::new(library),
                cancel: Mutex::new(None),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            import_kmz,
            list_datasets,
            preview_area,
            export_area,
            map_shapes,
            search_features,
            delete_dataset,
            storage_stats,
            cancel_operation
        ])
        .run(tauri::generate_context!())
        .expect("error while running GeoPoint");
}
