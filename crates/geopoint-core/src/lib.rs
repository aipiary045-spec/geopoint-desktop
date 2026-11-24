//! GeoPoint core.
//!
//! The crate is deliberately independent of Tauri and of any GUI so that the
//! highest-risk logic (untrusted KMZ ingest, lossless preservation, subset
//! export) can be tested head-lessly on any platform.

pub mod clip;
pub mod export;
pub mod ingest;
pub mod kmz;
pub mod measure;
pub mod search;
pub mod store;
pub mod tree;
pub mod validate;
