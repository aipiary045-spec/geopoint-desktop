//! Post-export validation: re-import the file we just wrote and diff it
//! against the source selection.
//!
//! This uses the same reader the application imports with, so it catches real
//! regressions (truncated writes, lost folders, broken styles) rather than
//! only checking that the container looks plausible.

use std::path::Path;

use crate::export::ExportError;
use crate::kmz;
use crate::measure::{measure_feature, Totals};
use crate::store::{DatasetId, Store};
use crate::tree::{Document, Feature};

#[derive(Debug, Default)]
pub struct ValidationReport {
    pub ok: bool,
    pub source_features: usize,
    pub exported_features: usize,
    pub mismatches: Vec<String>,
    /// Area and length actually present in the exported file, when the check
    /// re-imported it. `None` for the tree-based comparison, which has no index.
    pub totals: Option<Totals>,
}

/// Compare an export against the source, in selection order.
pub fn validate_subset(
    source: &Path,
    exported: &Path,
    selected: &[usize],
) -> Result<ValidationReport, ExportError> {
    let source_doc = Document::parse(&kmz::read_kml(source)?)?;
    let exported_doc = Document::parse(&kmz::read_kml(exported)?)?;

    let src = source_doc.index();
    let got = exported_doc.index();

    let mut report = ValidationReport {
        source_features: src.features.len(),
        exported_features: got.features.len(),
        ..Default::default()
    };

    if got.features.len() != selected.len() {
        report.mismatches.push(format!(
            "feature count: expected {}, found {}",
            selected.len(),
            got.features.len()
        ));
    }

    for (pos, &si) in selected.iter().enumerate() {
        let Some(a) = src.features.get(si) else {
            report
                .mismatches
                .push(format!("source feature #{si} missing"));
            continue;
        };
        let Some(b) = got.features.get(pos) else {
            continue;
        };
        diff_feature(pos, a, b, &mut report.mismatches);
    }

    report.ok = report.mismatches.is_empty() && report.exported_features == selected.len();
    Ok(report)
}

fn diff_feature(pos: usize, a: &Feature, b: &Feature, issues: &mut Vec<String>) {
    let label = a
        .name
        .clone()
        .or_else(|| a.id.clone())
        .unwrap_or_else(|| format!("feature #{pos}"));

    macro_rules! cmp {
        ($field:expr, $an:expr, $bn:expr) => {
            if $an != $bn {
                issues.push(format!(
                    "{label}: {} differs ({:?} vs {:?})",
                    $field, $an, $bn
                ));
            }
        };
    }

    cmp!("name", &a.name, &b.name);
    cmp!("description", &a.description, &b.description);
    cmp!("address", &a.address, &b.address);
    cmp!("geometry type", &a.geom_type, &b.geom_type);
    cmp!("styleUrl", &a.style_url, &b.style_url);
    cmp!("folder path", &a.folder_path, &b.folder_path);
    cmp!("coordinates", &a.coords_text, &b.coords_text);
    cmp!("polygon rings", &a.rings, &b.rings);
    cmp!("times", &a.time_begin, &b.time_begin);
    cmp!("id", &a.id, &b.id);

    let mut aa = a.attributes.clone();
    let mut bb = b.attributes.clone();
    aa.sort();
    bb.sort();
    cmp!("attributes", &aa, &bb);
}

mod db_validate {
    use super::*;
    use crate::ingest::ingest;
    use crate::kmz::ArchiveLimits;
    use crate::store::{DatasetId, Store};
    use std::collections::{HashMap, HashSet};
    use std::path::Path;

    #[derive(Debug, thiserror::Error)]
    pub enum DatasetValidationError {
        #[error(transparent)]
        Ingest(#[from] crate::ingest::IngestError),
        #[error(transparent)]
        Store(#[from] crate::store::StoreError),
        #[error("io error: {0}")]
        Io(#[from] std::io::Error),
    }

    /// Re-import an exported file and compare it with the records it came from.
    ///
    /// Comparison is on what a user can observe: feature count and order,
    /// names, geometry types, folder paths, attributes and the stored markup.
    pub fn validate_dataset_export(
        source: &Store,
        dataset_id: DatasetId,
        exported: &Path,
        scratch: &Path,
        expected_ids: Option<&[i64]>,
    ) -> Result<ValidationReport, DatasetValidationError> {
        let db = scratch.join("revalidate.db");
        let _ = std::fs::remove_file(&db);
        std::fs::create_dir_all(scratch)?;
        let mut fresh = Store::open(&db)?;
        let ingested = ingest(
            exported,
            &mut fresh,
            &scratch.join("kml"),
            "revalidate",
            &ArchiveLimits::default(),
        )?;

        let mine = source.export_features(dataset_id, expected_ids)?;
        let theirs = fresh.export_features(ingested.dataset_id, None)?;
        let totals = Some(totals_of(&fresh, ingested.dataset_id)?);

        let mut mismatches = Vec::new();
        if mine.len() != theirs.len() {
            mismatches.push(format!(
                "feature count: source {} vs exported {}",
                mine.len(),
                theirs.len()
            ));
        }
        for (a, b) in mine.iter().zip(theirs.iter()) {
            let label = a.name.clone().unwrap_or_default();
            if a.name != b.name {
                mismatches.push(format!("name: {:?} vs {:?}", a.name, b.name));
            }
            if a.geom_type != b.geom_type {
                mismatches.push(format!(
                    "{label}: geometry {:?} vs {:?}",
                    a.geom_type, b.geom_type
                ));
            }
            let pa = source.folder_path_for(a.id)?;
            let pb = fresh.folder_path_for(b.id)?;
            if pa != pb {
                mismatches.push(format!("{label}: folder {pa:?} vs {pb:?}"));
            }
            let mut aa = source.attributes(a.id)?;
            let mut ab = fresh.attributes(b.id)?;
            aa.sort();
            ab.sort();
            if aa != ab {
                mismatches.push(format!("{label}: attributes differ"));
            }
            if a.raw_xml != b.raw_xml {
                mismatches.push(format!("{label}: stored markup changed"));
            }
        }

        // Document-level elements must survive, in the same order.
        let a_docs: Vec<String> = source
            .document_items(dataset_id)?
            .into_iter()
            .map(|(_, x)| x)
            .collect();
        let b_docs: Vec<String> = fresh
            .document_items(ingested.dataset_id)?
            .into_iter()
            .map(|(_, x)| x)
            .collect();
        if a_docs != b_docs {
            mismatches.push(format!(
                "document-level elements differ ({} vs {})",
                a_docs.len(),
                b_docs.len()
            ));
        }

        // Folder metadata must return in the same order, for the folders the
        // export actually kept.
        let src_paths: HashMap<i64, String> = source
            .folder_rows(dataset_id)?
            .into_iter()
            .map(|f| (f.id, f.path))
            .collect();
        let new_rows = fresh.folder_rows(ingested.dataset_id)?;
        let kept: HashSet<String> = new_rows.iter().map(|f| f.path.clone()).collect();
        let new_paths: HashMap<i64, String> =
            new_rows.into_iter().map(|f| (f.id, f.path)).collect();
        let a_items: Vec<(String, String)> = source
            .folder_items(dataset_id)?
            .into_iter()
            .filter_map(|(id, _, xml)| src_paths.get(&id).map(|p| (p.clone(), xml)))
            .filter(|(p, _)| kept.contains(p))
            .collect();
        let b_items: Vec<(String, String)> = fresh
            .folder_items(ingested.dataset_id)?
            .into_iter()
            .filter_map(|(id, _, xml)| new_paths.get(&id).map(|p| (p.clone(), xml)))
            .collect();
        if a_items != b_items {
            mismatches.push("folder metadata order differs".to_string());
        }

        Ok(ValidationReport {
            ok: mismatches.is_empty(),
            source_features: mine.len(),
            exported_features: theirs.len(),
            mismatches,
            totals,
        })
    }
}

pub use db_validate::{validate_dataset_export, DatasetValidationError};

/// Validate a clipped export by re-importing it and checking every coordinate
/// lies inside the clip region.
///
/// A clipped export cannot be compared feature-for-feature with the source: its
/// geometry is meant to differ. What must hold is that the file re-imports
/// cleanly and that nothing outside the region survived.
pub fn validate_clipped_export(
    store: &Store,
    dataset_id: DatasetId,
    output: &Path,
    scratch: &Path,
    region: &crate::clip::ClipRegion,
) -> Result<ValidationReport, ExportError> {
    std::fs::create_dir_all(scratch)?;
    let db = scratch.join("clipped-check.db");
    let _ = std::fs::remove_file(&db);
    let mut check = Store::open(&db)?;
    let report = crate::ingest::ingest(
        output,
        &mut check,
        scratch,
        "clipped",
        &crate::kmz::ArchiveLimits::default(),
    )?;

    let mut mismatches = Vec::new();
    let features = check.export_features(report.dataset_id, None)?;
    let mut checked = 0usize;
    // Rounding coordinates to nine decimals can put a boundary point a hair
    // outside the ring; that is not a clipping failure.
    let tolerance = 1e-7;
    for f in &features {
        let Some(raw) = &f.raw_xml else { continue };
        for point in coordinates_in(raw) {
            checked += 1;
            if !region.contains_near(point, tolerance) && mismatches.len() < 20 {
                mismatches.push(format!(
                    "feature {} has a point outside the clip region: {:.9},{:.9}",
                    f.id, point.lon, point.lat
                ));
            }
        }
    }
    if report.features == 0 {
        mismatches.push("the clipped export contains no features".to_string());
    }
    if checked == 0 {
        mismatches.push("the clipped export contains no coordinates to check".to_string());
    }
    Ok(ValidationReport {
        ok: mismatches.is_empty(),
        source_features: store.feature_count(dataset_id)? as usize,
        exported_features: report.features,
        mismatches,
        totals: None,
    })
}

fn coordinates_in(raw: &str) -> Vec<crate::search::Point> {
    let mut out = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel) = raw[cursor..].find("<coordinates") {
        let start = cursor + rel;
        let Some(gt) = raw[start..].find('>') else {
            break;
        };
        let text_start = start + gt + 1;
        let text_end = raw[text_start..]
            .find("</coordinates>")
            .map(|i| text_start + i)
            .unwrap_or(raw.len());
        out.extend(crate::search::parse_coords(&raw[text_start..text_end]));
        cursor = text_end;
    }
    out
}

/// Measure a dataset from its index: area, length and geometry counts.
fn totals_of(store: &Store, dataset_id: DatasetId) -> Result<Totals, crate::store::StoreError> {
    let ids = store.feature_ids(dataset_id)?;
    let mut geometry = store.geometries_for(&ids)?;
    let mut totals = Totals::default();
    for id in &ids {
        totals.add(measure_feature(&geometry.remove(id).unwrap_or_default()));
    }
    Ok(totals)
}
