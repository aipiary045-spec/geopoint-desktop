//! Small user-facing state that has to survive a restart: where they were, the
//! areas they saved, and where the library lives.
//!
//! This is one small JSON file beside the index rather than table rows in
//! `library.db`, because the index is derived data — deleting a dataset removes
//! its rows — while a saved area is the user's own work. A corrupt or
//! half-written file must also never stop the app from starting, so loading
//! falls back to defaults instead of failing.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::write_atomic;

/// How a saved area was drawn. One shape rather than an enum so adding a third
/// gesture later does not invalidate files written by this version.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AreaShape {
    /// `"circle"` or `"polygon"`.
    pub kind: String,
    pub lon: f64,
    pub lat: f64,
    pub radius_m: f64,
    /// Drawn ring in drawing order, not closed.
    pub ring: Vec<(f64, f64)>,
}

impl AreaShape {
    pub fn circle(lon: f64, lat: f64, radius_m: f64) -> Self {
        Self {
            kind: "circle".to_string(),
            lon,
            lat,
            radius_m,
            ring: Vec::new(),
        }
    }

    pub fn polygon(ring: Vec<(f64, f64)>) -> Self {
        Self {
            kind: "polygon".to_string(),
            lon: 0.0,
            lat: 0.0,
            radius_m: 0.0,
            ring,
        }
    }
}

/// A named area the user can come back to.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedArea {
    pub id: String,
    pub name: String,
    pub dataset_id: Option<i64>,
    pub dataset_name: Option<String>,
    pub shape: AreaShape,
    pub created_at: i64,
}

/// Where the window was the last time it closed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub dataset_id: Option<i64>,
    pub center: Option<(f64, f64)>,
    pub zoom: Option<f64>,
    pub radius_m: Option<f64>,
    /// `"circle"` or `"draw"`.
    pub mode: Option<String>,
    pub ring: Vec<(f64, f64)>,
    pub clip: bool,
    /// `"satellite"`, `"street"` or `"offline"`.
    pub basemap: Option<String>,
    /// Display unit ids (`m`, `km`, `ft`, `mi`). A preference only: the index
    /// always stores metres and square metres. The window is imperial now and
    /// writes `"mi"`; the field stays so an older file still loads.
    pub length_unit: Option<String>,
    /// Display unit ids (`m2`, `ha`, `acre`, `km2`, `sqmi`); the window writes
    /// `"acre"` and reads neither back.
    pub area_unit: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub session: Session,
    pub saved_areas: Vec<SavedArea>,
    /// Alternate library directory. `None` means the default app-data root.
    pub storage_root: Option<String>,
    /// Nominatim-compatible address provider, for a self-hosted instance or a
    /// proxy. `None` means the public OpenStreetMap service (ADR-024).
    pub geocode_endpoint: Option<String>,
}

/// Enough areas to be useful, few enough that the file stays small.
pub const MAX_SAVED_AREAS: usize = 200;

pub fn path(root: &Path) -> PathBuf {
    root.join("prefs.json")
}

/// Read the file, or defaults when it is missing, unreadable or damaged.
pub fn load(root: &Path) -> Prefs {
    match std::fs::read_to_string(path(root)) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
        Err(_) => Prefs::default(),
    }
}

pub fn save(root: &Path, prefs: &Prefs) -> Result<(), std::io::Error> {
    let json = serde_json::to_vec_pretty(prefs).map_err(std::io::Error::other)?;
    write_atomic(&path(root), &json)
}

impl Prefs {
    /// Add a saved area, newest first. Returns the id it was given.
    pub fn add_area(
        &mut self,
        name: &str,
        dataset_id: Option<i64>,
        dataset_name: Option<String>,
        shape: AreaShape,
    ) -> String {
        let trimmed = name.trim();
        let name = if trimmed.is_empty() {
            format!("Area {}", self.saved_areas.len() + 1)
        } else {
            trimmed.to_string()
        };
        let now = now_secs();
        let id = format!("{now}-{}", self.saved_areas.len());
        self.saved_areas.insert(
            0,
            SavedArea {
                id: id.clone(),
                name,
                dataset_id,
                dataset_name,
                shape,
                created_at: now,
            },
        );
        self.saved_areas.truncate(MAX_SAVED_AREAS);
        id
    }

    /// Drop one saved area. False when the id was not there.
    pub fn remove_area(&mut self, id: &str) -> bool {
        let before = self.saved_areas.len();
        self.saved_areas.retain(|a| a.id != id);
        before != self.saved_areas.len()
    }
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
