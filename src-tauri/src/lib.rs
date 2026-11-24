//! The desktop shell: thin commands over `geopoint-app`, which owns all the
//! behaviour and is tested without a window.

use std::path::Path;
use std::sync::Mutex;

use geopoint_app::area::{Area, ExportMode};
use geopoint_app::Library;
use geopoint_core::search::Circle;
use serde::Serialize;
use tauri::{Manager, State};

struct AppState {
    library: Mutex<Library>,
}

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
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
struct MapPointDto {
    id: i64,
    name: Option<String>,
    lon: f64,
    lat: f64,
    geom_type: Option<String>,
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
        })
        .collect())
}

#[tauri::command]
fn preview_area(
    state: State<'_, AppState>,
    dataset_id: i64,
    lon: f64,
    lat: f64,
    radius_m: f64,
) -> Result<PreviewDto, String> {
    let lib = state.library.lock().map_err(err)?;
    let preview = lib
        .preview_area(dataset_id, &Area::Circle(Circle { lon, lat, radius_m }))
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
    lon: f64,
    lat: f64,
    radius_m: f64,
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
            &Area::Circle(Circle { lon, lat, radius_m }),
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
fn map_points(
    state: State<'_, AppState>,
    dataset_id: i64,
    min_lon: f64,
    min_lat: f64,
    max_lon: f64,
    max_lat: f64,
    limit: usize,
) -> Result<Vec<MapPointDto>, String> {
    let lib = state.library.lock().map_err(err)?;
    let points = lib
        .map_points(dataset_id, (min_lon, min_lat, max_lon, max_lat), limit)
        .map_err(err)?;
    Ok(points
        .into_iter()
        .map(|p| MapPointDto {
            id: p.id,
            name: p.name,
            lon: p.lon,
            lat: p.lat,
            geom_type: p.geom_type,
        })
        .collect())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let root = app.path().app_data_dir()?;
            std::fs::create_dir_all(&root)?;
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
            map_points
        ])
        .run(tauri::generate_context!())
        .expect("error while running GeoPoint");
}
