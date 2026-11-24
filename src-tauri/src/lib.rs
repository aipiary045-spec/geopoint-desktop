//! The desktop shell: thin commands over `geopoint-app`, which owns all the
//! behaviour and is tested without a window.

use std::path::Path;
use std::sync::Mutex;

use geopoint_app::area::{Area, ExportMode};
use geopoint_app::Library;
use geopoint_core::search::{Circle, Point};
use geopoint_core::store::MapGeometry;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{Manager, State};

struct AppState {
    library: Mutex<Library>,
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

#[tauri::command]
fn import_kmz(state: State<'_, AppState>, path: String) -> Result<ImportDto, String> {
    let mut lib = state.library.lock().map_err(err)?;
    let summary = lib.import(Path::new(&path), None).map_err(err)?;
    Ok(ImportDto {
        dataset_id: summary.dataset_id,
        name: summary.name,
        features: summary.features,
        folders: summary.folders,
        styles: summary.styles,
        deduplicated: summary.deduplicated,
        unsupported: summary.unsupported,
    })
}

#[tauri::command]
fn list_datasets(state: State<'_, AppState>) -> Result<Vec<DatasetDto>, String> {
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
}

/// Remove a dataset from the index, optionally with its stored original.
#[tauri::command]
fn delete_dataset(
    state: State<'_, AppState>,
    dataset_id: i64,
    delete_original: bool,
) -> Result<(), String> {
    let mut lib = state.library.lock().map_err(err)?;
    lib.delete_dataset(dataset_id, delete_original).map_err(err)
}

#[tauri::command]
fn storage_stats(state: State<'_, AppState>) -> Result<StorageDto, String> {
    let lib = state.library.lock().map_err(err)?;
    let s = lib.storage().map_err(err)?;
    Ok(StorageDto {
        index_bytes: s.index_bytes,
        originals_bytes: s.originals_bytes,
        datasets: s.datasets,
    })
}

#[tauri::command]
fn preview_area(
    state: State<'_, AppState>,
    dataset_id: i64,
    area: AreaDto,
) -> Result<PreviewDto, String> {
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
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn export_area(
    state: State<'_, AppState>,
    dataset_id: i64,
    area: AreaDto,
    clip: bool,
    output: String,
) -> Result<ExportDto, String> {
    let lib = state.library.lock().map_err(err)?;
    let mode = if clip {
        ExportMode::ClipToArea
    } else {
        ExportMode::WholeFeatures
    };
    let result = lib
        .export_area(
            dataset_id,
            &area.to_area(),
            mode,
            Path::new(&output),
            Some("Exported by GeoPoint".to_string()),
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
}

#[tauri::command]
fn search_features(
    state: State<'_, AppState>,
    dataset_id: i64,
    query: String,
    limit: usize,
) -> Result<Vec<SearchHitDto>, String> {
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
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn map_shapes(
    state: State<'_, AppState>,
    dataset_id: i64,
    min_lon: f64,
    min_lat: f64,
    max_lon: f64,
    max_lat: f64,
    zoom: f64,
) -> Result<MapViewDto, String> {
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
            storage_stats
        ])
        .run(tauri::generate_context!())
        .expect("error while running GeoPoint");
}
