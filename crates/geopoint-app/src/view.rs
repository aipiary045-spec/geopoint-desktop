//! How much map detail to ask for at a given zoom.
//!
//! The map never receives a dataset, so every viewport answer is bounded. The
//! bounds live here rather than in the UI so there is one policy to test: far
//! out, few and coarse; close in, more and finer.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lod {
    pub feature_limit: usize,
    pub max_vertices: usize,
}

/// Detail for a Web Mercator zoom level (MapLibre's `getZoom`).
///
/// Buckets are deliberately coarse — a wrong by-one boundary is invisible,
/// while a per-zoom table would need tuning for every screen size.
pub fn lod_for_zoom(zoom: f64) -> Lod {
    let zoom = if zoom.is_finite() { zoom } else { 0.0 };
    if zoom < 5.0 {
        Lod {
            feature_limit: 200,
            max_vertices: 32,
        }
    } else if zoom < 9.0 {
        Lod {
            feature_limit: 600,
            max_vertices: 64,
        }
    } else if zoom < 12.0 {
        Lod {
            feature_limit: 1_200,
            max_vertices: 120,
        }
    } else {
        Lod {
            feature_limit: 2_500,
            max_vertices: 240,
        }
    }
}
