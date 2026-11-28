//! SQLite index for imported datasets.
//!
//! The archive stays the source of truth; everything here is derived and can be
//! rebuilt from `originals/`. The R*Tree table gives bbox prefiltering for
//! radius and polygon searches.

use std::collections::HashMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, Connection};
use thiserror::Error;

use crate::tree::{Feature, Index};

pub const SCHEMA_VERSION: i64 = 6;

pub type DatasetId = i64;
pub type FeatureId = i64;
/// (id, name, feature count, source sha256) as listed to the UI.
pub type DatasetRow = (DatasetId, String, i64, Option<String>);
/// One geometry part: (part index, role, KML coordinates text).
pub type GeometryRow = (i64, String, String);
/// Geometry parts keyed by feature id, as used by area selection.
pub type FeatureGeometry = HashMap<FeatureId, Vec<GeometryRow>>;

/// One drawable point for the map: a feature's centre, not its geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct MapPoint {
    pub id: FeatureId,
    pub name: Option<String>,
    pub lon: f64,
    pub lat: f64,
    pub geom_type: Option<String>,
}

/// One drawable geometry part, small enough to send to the web view.
#[derive(Debug, Clone, PartialEq)]
pub enum MapGeometry {
    Point(f64, f64),
    Line(Vec<(f64, f64)>),
    /// Outer ring first, then holes.
    Polygon(Vec<Vec<(f64, f64)>>),
}

/// A feature as the map draws it: its parts, capped and simplified.
#[derive(Debug, Clone, PartialEq)]
pub struct MapShape {
    pub id: FeatureId,
    pub name: Option<String>,
    pub parts: Vec<MapGeometry>,
}

/// One viewport answer: what was drawn, and whether it is everything.
#[derive(Debug, Clone, PartialEq)]
pub struct MapShapes {
    pub shapes: Vec<MapShape>,
    /// Features with geometry whose bbox meets the viewport, before the cap.
    pub matched: usize,
}

impl MapShapes {
    /// True when the viewport holds more than was sent, so the UI can say so
    /// instead of showing an incomplete picture as if it were complete.
    pub fn truncated(&self) -> bool {
        self.matched > self.shapes.len()
    }
}

/// One text-search result, enough to show a list and fly to the place.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub id: FeatureId,
    pub name: Option<String>,
    /// Folder path as shown in the tree, e.g. `Yard / Tools`.
    pub folder: Option<String>,
    pub lon: Option<f64>,
    pub lat: Option<f64>,
}

/// Which column the explorer table is ordered by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExplorerSort {
    #[default]
    Id,
    Name,
    Folder,
    Type,
    Area,
    Length,
}

impl ExplorerSort {
    /// The column a sort reads, as SQL. Chosen from a fixed match, never from
    /// caller text, so an ordering can never be injected.
    fn column(self) -> &'static str {
        match self {
            ExplorerSort::Id => "f.id",
            ExplorerSort::Name => "f.name COLLATE NOCASE",
            ExplorerSort::Folder => "fo.path COLLATE NOCASE",
            ExplorerSort::Type => "f.geom_type COLLATE NOCASE",
            ExplorerSort::Area => "f.area_m2",
            ExplorerSort::Length => "f.length_m",
        }
    }
}

/// What the explorer table should show.
///
/// Every field but the dataset is optional, and every value becomes a bound
/// parameter, so no caller text is ever concatenated into SQL.
#[derive(Debug, Clone, PartialEq)]
pub struct ExplorerFilter {
    pub dataset_id: DatasetId,
    /// Words that must all appear in the name, description or folder path.
    pub text: Option<String>,
    /// Exact geometry type, e.g. `Polygon`.
    pub geom_type: Option<String>,
    /// Folder path; its whole subtree matches, so `Yard` finds `Yard / Tools`.
    pub folder: Option<String>,
    pub sort: ExplorerSort,
    pub descending: bool,
    pub limit: usize,
    pub offset: usize,
}

impl ExplorerFilter {
    pub fn new(dataset_id: DatasetId) -> Self {
        Self {
            dataset_id,
            text: None,
            geom_type: None,
            folder: None,
            sort: ExplorerSort::Name,
            descending: false,
            limit: 50,
            offset: 0,
        }
    }
}

/// One row of the explorer table: enough to show, and to open the inspector.
#[derive(Debug, Clone, PartialEq)]
pub struct ExplorerRow {
    pub id: FeatureId,
    pub name: Option<String>,
    pub folder: Option<String>,
    pub geom_type: Option<String>,
    pub area_m2: f64,
    pub length_m: f64,
}

/// One page, plus how many rows match in total so the UI can page honestly.
#[derive(Debug, Clone, PartialEq)]
pub struct ExplorerPage {
    pub total: usize,
    pub offset: usize,
    pub rows: Vec<ExplorerRow>,
}

/// What the filter controls can offer: only values this dataset actually has.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ExplorerFacets {
    pub total: usize,
    /// Geometry type and how many features carry it, most common first.
    pub types: Vec<(String, i64)>,
    /// Every folder path, in tree order.
    pub folders: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct FolderRow {
    pub id: i64,
    pub parent_id: Option<i64>,
    pub name: Option<String>,
    pub path: String,
    pub description: Option<String>,
    pub raw_start_tag: Option<String>,
    /// Position among its parent's direct children, in the source document.
    pub position: i64,
}

#[derive(Debug, Clone)]
pub struct ExportFeature {
    pub id: FeatureId,
    pub folder_id: Option<i64>,
    pub name: Option<String>,
    pub geom_type: Option<String>,
    pub raw_xml: Option<String>,
    /// Position among its folder's direct children, in the source document.
    pub position: i64,
}

fn map_export_feature(r: &rusqlite::Row<'_>) -> Result<ExportFeature, rusqlite::Error> {
    Ok(ExportFeature {
        id: r.get(0)?,
        folder_id: r.get(1)?,
        name: r.get(2)?,
        geom_type: r.get(3)?,
        raw_xml: r.get(4)?,
        position: r.get(5)?,
    })
}

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("dataset {0} does not exist")]
    DatasetMissing(DatasetId),
    #[error("feature {0} does not exist")]
    FeatureMissing(FeatureId),
}

/// One row of the feature table, as returned by spatial queries.
#[derive(Debug, Clone, PartialEq)]
pub struct FeatureRow {
    pub id: FeatureId,
    pub name: Option<String>,
    pub geom_type: Option<String>,
    pub bbox: Option<(f64, f64, f64, f64)>,
}

/// How much original markup the inspector loads.
///
/// A MultiGeometry with a hundred thousand coordinates is not worth showing
/// whole, and returning it would make one click cost megabytes over IPC.
pub const DETAIL_XML_LIMIT: i64 = 20_000;

/// Everything the inspector shows about one placemark.
#[derive(Debug, Clone, PartialEq)]
pub struct FeatureDetail {
    pub id: FeatureId,
    pub dataset_id: DatasetId,
    pub name: Option<String>,
    pub description: Option<String>,
    pub geom_type: Option<String>,
    pub folder_path: Option<String>,
    pub source_id: Option<String>,
    pub bbox: Option<(f64, f64, f64, f64)>,
    pub centroid: Option<(f64, f64)>,
    pub time_begin: Option<String>,
    pub time_end: Option<String>,
    pub area_m2: f64,
    pub length_m: f64,
    pub attributes: Vec<(String, String)>,
    /// Original `<Placemark>` markup, capped at [`DETAIL_XML_LIMIT`] bytes.
    pub raw_xml: Option<String>,
    pub raw_xml_truncated: bool,
}

/// One row of the tabular export.
#[derive(Debug, Clone, PartialEq)]
pub struct ReportRow {
    pub id: FeatureId,
    pub name: Option<String>,
    pub folder: Option<String>,
    pub geom_type: Option<String>,
    pub lon: Option<f64>,
    pub lat: Option<f64>,
    pub area_m2: f64,
    pub length_m: f64,
    pub description: Option<String>,
    pub attributes: Vec<(String, String)>,
}

pub struct Store {
    conn: Connection,
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS dataset (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL,
  archive_sha256 TEXT,
  imported_at INTEGER NOT NULL,
  feature_count INTEGER NOT NULL DEFAULT 0,
  namespaces TEXT
);
CREATE TABLE IF NOT EXISTS folder (
  id INTEGER PRIMARY KEY,
  dataset_id INTEGER NOT NULL REFERENCES dataset(id) ON DELETE CASCADE,
  parent_id INTEGER,
  name TEXT,
  path TEXT NOT NULL,
  description TEXT,
  raw_start_tag TEXT,
  position INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS feature (
  id INTEGER PRIMARY KEY,
  dataset_id INTEGER NOT NULL REFERENCES dataset(id) ON DELETE CASCADE,
  folder_id INTEGER,
  source_id TEXT,
  name TEXT,
  description TEXT,
  geom_type TEXT,
  min_lon REAL, min_lat REAL, max_lon REAL, max_lat REAL,
  centroid_lon REAL, centroid_lat REAL,
  time_begin TEXT, time_end TEXT,
  raw_xml TEXT,
  position INTEGER NOT NULL DEFAULT 0,
  area_m2 REAL NOT NULL DEFAULT 0,
  length_m REAL NOT NULL DEFAULT 0,
  has_polygon INTEGER NOT NULL DEFAULT 0,
  has_line INTEGER NOT NULL DEFAULT 0,
  has_point INTEGER NOT NULL DEFAULT 0
);
-- Document-level elements GeoPoint does not model (screen and photo overlays,
-- NetworkLinks, LookAt, vendor elements), kept in document order for re-export.
CREATE TABLE IF NOT EXISTS document_item (
  dataset_id INTEGER NOT NULL REFERENCES dataset(id) ON DELETE CASCADE,
  position INTEGER NOT NULL,
  xml TEXT NOT NULL,
  PRIMARY KEY (dataset_id, position)
);
-- Elements GeoPoint preserves but does not model, with counts, so the import
-- report can name them instead of staying silent about them.
CREATE TABLE IF NOT EXISTS unsupported_element (
  dataset_id INTEGER NOT NULL REFERENCES dataset(id) ON DELETE CASCADE,
  qname TEXT NOT NULL,
  count INTEGER NOT NULL,
  PRIMARY KEY (dataset_id, qname)
);
-- Folder-level metadata elements, kept in document order so they can be
-- re-emitted at their original offsets rather than grouped at the top.
CREATE TABLE IF NOT EXISTS folder_item (
  folder_id INTEGER NOT NULL REFERENCES folder(id) ON DELETE CASCADE,
  position INTEGER NOT NULL,
  xml TEXT NOT NULL,
  PRIMARY KEY (folder_id, position)
);
CREATE INDEX IF NOT EXISTS feature_dataset ON feature(dataset_id);
CREATE TABLE IF NOT EXISTS geometry (
  feature_id INTEGER NOT NULL REFERENCES feature(id) ON DELETE CASCADE,
  part INTEGER NOT NULL,
  role TEXT NOT NULL,
  coords TEXT NOT NULL,
  PRIMARY KEY (feature_id, part, role)
);
CREATE TABLE IF NOT EXISTS attribute (
  feature_id INTEGER NOT NULL REFERENCES feature(id) ON DELETE CASCADE,
  key TEXT NOT NULL,
  value TEXT,
  PRIMARY KEY (feature_id, key)
);
CREATE TABLE IF NOT EXISTS style (
  dataset_id INTEGER NOT NULL REFERENCES dataset(id) ON DELETE CASCADE,
  source_id TEXT NOT NULL,
  kind TEXT NOT NULL,
  raw_xml TEXT NOT NULL,
  PRIMARY KEY (dataset_id, source_id)
);
CREATE VIRTUAL TABLE IF NOT EXISTS feature_bbox USING rtree(
  id, min_lon, max_lon, min_lat, max_lat
);
-- Full-text index over feature names and descriptions. External content: the
-- words live in `feature`, this table only holds the inverted index.
CREATE VIRTUAL TABLE IF NOT EXISTS feature_fts USING fts5(
  name, description, content='feature', content_rowid='id'
);
"#;

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl Store {
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self, StoreError> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self, StoreError> {
        // WAL is a no-op for in-memory databases; execute_batch tolerates that.
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;")?;
        conn.busy_timeout(std::time::Duration::from_millis(5000))?;
        conn.execute_batch(SCHEMA)?;
        // v4 added cached measurements. An index built by v3 has the table but
        // not the columns, and rebuilding is cheaper than asking the user to
        // re-import: the geometry is already indexed.
        let previous: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let migrated = !column_exists(&conn, "feature", "area_m2")?;
        if migrated {
            conn.execute_batch(
                "ALTER TABLE feature ADD COLUMN area_m2 REAL NOT NULL DEFAULT 0;
                 ALTER TABLE feature ADD COLUMN length_m REAL NOT NULL DEFAULT 0;
                 ALTER TABLE feature ADD COLUMN has_polygon INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE feature ADD COLUMN has_line INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE feature ADD COLUMN has_point INTEGER NOT NULL DEFAULT 0;",
            )?;
        }
        // v5 added the text index. Existing rows are already in `feature`, so
        // `rebuild` repopulates FTS from the content table without a re-import.
        if previous < 5 {
            conn.execute("INSERT INTO feature_fts(feature_fts) VALUES('rebuild')", [])?;
        }
        // v6 measures area with WGS84 radii of curvature instead of one sphere
        // radius, which moved every area by up to half a percent. `area_m2` is a
        // cached sum, so a v5 index would keep quoting the old numbers until it
        // was re-imported; recompute it from the indexed geometry instead.
        let remeasure = previous < 6;
        let mut store = Self { conn };
        // A fresh index has no features yet, so this costs nothing in the common
        // case; an import fills the columns as it goes. The version is written
        // only after the pass succeeds, so an interrupted migration is retried on
        // the next open instead of leaving half the index on the old formula.
        if remeasure {
            store.remeasure_cached()?;
        }
        store
            .conn
            .pragma_update(None, "user_version", SCHEMA_VERSION)?;
        Ok(store)
    }

    /// Build the text index for one dataset in a single pass.
    ///
    /// Called once after import. A per-feature FTS insert made a 100k import
    /// 2.4 s slower; one `INSERT ... SELECT` costs a fraction of that.
    pub fn index_dataset_text(&self, dataset_id: DatasetId) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO feature_fts(rowid, name, description)
             SELECT id, name, description FROM feature WHERE dataset_id = ?1",
            params![dataset_id],
        )?;
        Ok(())
    }

    pub fn schema_version(&self) -> Result<i64, StoreError> {
        Ok(self
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }

    /// Import a parsed document. Returns the new dataset id.
    pub fn import_dataset(
        &mut self,
        name: &str,
        index: &Index,
        archive_sha256: Option<&str>,
    ) -> Result<DatasetId, StoreError> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO dataset(name, archive_sha256, imported_at) VALUES(?1, ?2, ?3)",
            params![name, archive_sha256, now],
        )?;
        let dataset_id = tx.last_insert_rowid();

        // Folders first, so features can reference them.
        let mut folder_ids: HashMap<String, i64> = HashMap::new();
        for f in &index.folders {
            let key = f.path.join("\u{1f}");
            let parent_key = if f.path.len() > 1 {
                f.path[..f.path.len() - 1].join("\u{1f}")
            } else {
                String::new()
            };
            let parent_id = folder_ids.get(&parent_key).copied();
            tx.execute(
                "INSERT INTO folder(dataset_id, parent_id, name, path) VALUES(?1, ?2, ?3, ?4)",
                params![dataset_id, parent_id, f.name, f.path.join(" / ")],
            )?;
            folder_ids.insert(key, tx.last_insert_rowid());
        }

        for feature in &index.features {
            let folder_id = if feature.folder_path.is_empty() {
                None
            } else {
                folder_ids.get(&feature.folder_path.join("\u{1f}")).copied()
            };
            let (min_lon, min_lat, max_lon, max_lat) = match feature.bbox {
                Some(b) => (Some(b.0), Some(b.1), Some(b.2), Some(b.3)),
                None => (None, None, None, None),
            };
            let (cx, cy) = match feature.bbox {
                Some((a, b, c, d)) => (Some((a + c) / 2.0), Some((b + d) / 2.0)),
                None => (None, None),
            };

            tx.execute(
                "INSERT INTO feature(dataset_id, folder_id, source_id, name, description, geom_type,
                                     min_lon, min_lat, max_lon, max_lat, centroid_lon, centroid_lat,
                                     time_begin, time_end)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
                params![
                    dataset_id,
                    folder_id,
                    feature.id.as_deref(),
                    feature.name.as_deref(),
                    feature.description.as_deref(),
                    feature.geom_type.as_deref(),
                    min_lon,
                    min_lat,
                    max_lon,
                    max_lat,
                    cx,
                    cy,
                    feature.time_begin.as_deref(),
                    feature.time_end.as_deref(),
                ],
            )?;
            let feature_id = tx.last_insert_rowid();

            insert_geometry_parts(&tx, feature_id, feature)?;
            for (key, value) in &feature.attributes {
                tx.execute(
                    "INSERT OR REPLACE INTO attribute(feature_id, key, value) VALUES(?1, ?2, ?3)",
                    params![feature_id, key, value],
                )?;
            }
            if let (Some(minx), Some(miny), Some(maxx), Some(maxy)) =
                (min_lon, min_lat, max_lon, max_lat)
            {
                tx.execute(
                    "INSERT INTO feature_bbox(id, min_lon, max_lon, min_lat, max_lat)
                     VALUES(?1, ?2, ?3, ?4, ?5)",
                    params![feature_id, minx, maxx, miny, maxy],
                )?;
            }
        }

        tx.execute(
            "UPDATE dataset SET feature_count = ?1 WHERE id = ?2",
            params![index.features.len() as i64, dataset_id],
        )?;
        tx.commit()?;
        self.index_dataset_text(dataset_id)?;
        Ok(dataset_id)
    }

    pub fn feature_count(&self, dataset_id: DatasetId) -> Result<i64, StoreError> {
        Ok(self.conn.query_row(
            "SELECT count(*) FROM feature WHERE dataset_id = ?1",
            params![dataset_id],
            |r| r.get(0),
        )?)
    }

    /// Features with no geometry at all: notes, links and placemarks whose
    /// geometry GeoPoint cannot read. They have no bounding box, so an area
    /// selection can never reach them, though a whole-dataset export still
    /// carries their markup.
    pub fn unplaced_feature_count(&self, dataset_id: DatasetId) -> Result<i64, StoreError> {
        Ok(self.conn.query_row(
            "SELECT count(*) FROM feature f WHERE f.dataset_id = ?1
               AND NOT EXISTS (SELECT 1 FROM geometry g WHERE g.feature_id = f.id)",
            params![dataset_id],
            |r| r.get(0),
        )?)
    }

    /// Bbox prefilter: candidates whose bounds overlap the query rectangle.
    /// Exact geometric refinement happens above this layer.
    pub fn features_in_bbox(
        &self,
        dataset_id: DatasetId,
        min_lon: f64,
        min_lat: f64,
        max_lon: f64,
        max_lat: f64,
        limit: usize,
    ) -> Result<Vec<FeatureRow>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT f.id, f.name, f.geom_type, f.min_lon, f.min_lat, f.max_lon, f.max_lat
             FROM feature_bbox b
             JOIN feature f ON f.id = b.id
             WHERE f.dataset_id = ?1
               AND b.min_lon <= ?3 AND b.max_lon >= ?2
               AND b.min_lat <= ?5 AND b.max_lat >= ?4
             ORDER BY f.id
             LIMIT ?6",
        )?;
        let rows = stmt.query_map(
            params![dataset_id, min_lon, max_lon, min_lat, max_lat, limit as i64],
            |r| {
                let bbox = match (
                    r.get::<_, Option<f64>>(3)?,
                    r.get::<_, Option<f64>>(4)?,
                    r.get::<_, Option<f64>>(5)?,
                    r.get::<_, Option<f64>>(6)?,
                ) {
                    (Some(a), Some(b), Some(c), Some(d)) => Some((a, b, c, d)),
                    _ => None,
                };
                Ok(FeatureRow {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    geom_type: r.get(2)?,
                    bbox,
                })
            },
        )?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Create a dataset row ahead of a streaming import.
    pub fn create_dataset(
        &mut self,
        name: &str,
        archive_sha256: Option<&str>,
    ) -> Result<DatasetId, StoreError> {
        self.conn.execute(
            "INSERT INTO dataset(name, archive_sha256, imported_at) VALUES(?1, ?2, ?3)",
            params![name, archive_sha256, now_secs()],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn begin_bulk(&mut self) -> Result<(), StoreError> {
        self.conn.execute_batch("BEGIN")?;
        Ok(())
    }

    pub fn commit_bulk(&mut self) -> Result<(), StoreError> {
        self.conn.execute_batch("COMMIT")?;
        Ok(())
    }

    pub fn rollback_bulk(&mut self) -> Result<(), StoreError> {
        self.conn.execute_batch("ROLLBACK")?;
        Ok(())
    }

    /// Insert a folder as soon as it opens. Name, path and description are
    /// empty until `update_folder_meta` runs at the closing tag, which lets a
    /// folder's children reference its row before it is complete.
    pub fn insert_folder(
        &mut self,
        dataset_id: DatasetId,
        parent_id: Option<i64>,
        raw_start_tag: Option<&str>,
        position: i64,
    ) -> Result<i64, StoreError> {
        self.conn.execute(
            "INSERT INTO folder(dataset_id, parent_id, name, path, description, raw_start_tag,
                                position)
             VALUES(?1, ?2, '', '', NULL, ?3, ?4)",
            params![dataset_id, parent_id, raw_start_tag, position],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Fill in a folder's metadata once its subtree has been read.
    pub fn update_folder_meta(
        &mut self,
        folder_id: i64,
        name: &str,
        description: &str,
        path: &str,
    ) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE folder SET name = ?1, description = ?2, path = ?3 WHERE id = ?4",
            params![
                name,
                if description.is_empty() {
                    None
                } else {
                    Some(description)
                },
                path,
                folder_id
            ],
        )?;
        Ok(())
    }

    pub fn insert_folder_item(
        &mut self,
        folder_id: i64,
        position: i64,
        xml: &str,
    ) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT OR REPLACE INTO folder_item(folder_id, position, xml) VALUES(?1, ?2, ?3)",
            params![folder_id, position, xml],
        )?;
        Ok(())
    }

    pub fn insert_document_item(
        &mut self,
        dataset_id: DatasetId,
        position: i64,
        xml: &str,
    ) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT OR REPLACE INTO document_item(dataset_id, position, xml)
             VALUES(?1, ?2, ?3)",
            params![dataset_id, position, xml],
        )?;
        Ok(())
    }

    /// Document-level elements as (position, markup), in document order.
    pub fn document_items(&self, dataset_id: DatasetId) -> Result<Vec<(i64, String)>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT position, xml FROM document_item WHERE dataset_id = ?1 ORDER BY position",
        )?;
        let rows = stmt.query_map(params![dataset_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Folder metadata elements as (folder id, position, markup).
    pub fn folder_items(
        &self,
        dataset_id: DatasetId,
    ) -> Result<Vec<(i64, i64, String)>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT i.folder_id, i.position, i.xml FROM folder_item i
             JOIN folder f ON f.id = i.folder_id
             WHERE f.dataset_id = ?1 ORDER BY f.id, i.position",
        )?;
        let rows = stmt.query_map(params![dataset_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn set_namespaces(&mut self, dataset_id: DatasetId, ns: &str) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE dataset SET namespaces = ?1 WHERE id = ?2",
            params![if ns.is_empty() { None } else { Some(ns) }, dataset_id],
        )?;
        Ok(())
    }

    pub fn dataset_name(&self, dataset_id: DatasetId) -> Result<String, StoreError> {
        Ok(self.conn.query_row(
            "SELECT name FROM dataset WHERE id = ?1",
            params![dataset_id],
            |r| r.get(0),
        )?)
    }

    /// Namespace declarations observed in the source document, prefix to URI.
    pub fn dataset_namespaces(
        &self,
        dataset_id: DatasetId,
    ) -> Result<Vec<(String, String)>, StoreError> {
        let raw: Option<String> = self.conn.query_row(
            "SELECT namespaces FROM dataset WHERE id = ?1",
            params![dataset_id],
            |r| r.get(0),
        )?;
        Ok(raw
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.split_once('='))
            .map(|(p, u)| (p.to_string(), u.to_string()))
            .collect())
    }

    pub fn folder_rows(&self, dataset_id: DatasetId) -> Result<Vec<FolderRow>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, parent_id, name, path, description, raw_start_tag, position FROM folder
             WHERE dataset_id = ?1 ORDER BY id",
        )?;
        let rows = stmt.query_map(params![dataset_id], |r| {
            Ok(FolderRow {
                id: r.get(0)?,
                parent_id: r.get(1)?,
                name: r.get(2)?,
                path: r.get(3)?,
                description: r.get(4)?,
                raw_start_tag: r.get(5)?,
                position: r.get(6)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn style_rows(&self, dataset_id: DatasetId) -> Result<Vec<(String, String)>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT kind, raw_xml FROM style WHERE dataset_id = ?1 ORDER BY rowid")?;
        let rows = stmt.query_map(params![dataset_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Features in document order, optionally restricted to a set of ids.
    /// Store cached measurements for features, in one transaction.
    pub fn set_measurements(
        &mut self,
        updates: &[(FeatureId, crate::measure::Totals)],
    ) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "UPDATE feature SET area_m2 = ?1, length_m = ?2, has_polygon = ?3,
                 has_line = ?4, has_point = ?5 WHERE id = ?6",
            )?;
            for (id, t) in updates {
                stmt.execute(params![
                    t.area_m2,
                    t.length_m,
                    t.polygons as i64,
                    t.lines as i64,
                    t.points as i64,
                    id
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Sum cached measurements over a selection, without touching geometry.
    pub fn totals_for(&self, ids: &[FeatureId]) -> Result<crate::measure::Totals, StoreError> {
        let mut totals = crate::measure::Totals::default();
        for chunk in ids.chunks(400) {
            let marks = vec!["?"; chunk.len()].join(",");
            let sql = format!(
                "SELECT COALESCE(SUM(area_m2), 0), COALESCE(SUM(length_m), 0),
                        COALESCE(SUM(has_polygon), 0), COALESCE(SUM(has_line), 0),
                        COALESCE(SUM(has_point), 0)
                 FROM feature WHERE id IN ({marks})"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let params: Vec<&dyn rusqlite::ToSql> =
                chunk.iter().map(|id| id as &dyn rusqlite::ToSql).collect();
            let (area, length, polygons, lines, points) =
                stmt.query_row(params.as_slice(), |r| {
                    Ok((
                        r.get::<_, f64>(0)?,
                        r.get::<_, f64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
                    ))
                })?;
            totals.area_m2 += area;
            totals.length_m += length;
            totals.polygons += polygons as usize;
            totals.lines += lines as usize;
            totals.points += points as usize;
        }
        Ok(totals)
    }

    /// Recompute every cached measurement from the indexed geometry.
    ///
    /// This is how an index created before v4 gets its measurement columns
    /// filled, and how a v5 index picks up the v6 ellipsoidal area without a
    /// re-import. One pass over the geometry table, in chunks of 400; it reads
    /// no source file.
    pub fn remeasure_cached(&mut self) -> Result<(), StoreError> {
        let datasets: Vec<DatasetId> = {
            let mut stmt = self
                .conn
                .prepare("SELECT DISTINCT dataset_id FROM feature")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        for dataset_id in datasets {
            let ids = self.feature_ids(dataset_id)?;
            for chunk in ids.chunks(400) {
                let mut geometry = self.geometries_for(chunk)?;
                let mut updates = Vec::with_capacity(chunk.len());
                for id in chunk {
                    let parts = geometry.remove(id).unwrap_or_default();
                    updates.push((*id, crate::measure::measure_feature(&parts)));
                }
                self.set_measurements(&updates)?;
            }
        }
        Ok(())
    }

    /// Names of the given features, in the order the ids are supplied.
    ///
    /// Selection previews only need names, and loading `raw_xml` for a wide
    /// area would read the whole dataset to show five labels.
    /// Feature centres whose bounding box meets the viewport, capped.
    ///
    /// This is the first map layer: enough to show where data is without
    /// loading a dataset into the web view.
    pub fn map_points(
        &self,
        dataset_id: DatasetId,
        bbox: (f64, f64, f64, f64),
        limit: usize,
    ) -> Result<Vec<MapPoint>, StoreError> {
        let (min_lon, min_lat, max_lon, max_lat) = bbox;
        let mut stmt = self.conn.prepare(
            "SELECT f.id, f.name, f.centroid_lon, f.centroid_lat, f.geom_type
             FROM feature f
             JOIN feature_bbox b ON b.id = f.id
             WHERE f.dataset_id = ?1 AND f.centroid_lon IS NOT NULL
               AND b.min_lon <= ?2 AND b.max_lon >= ?3
               AND b.min_lat <= ?4 AND b.max_lat >= ?5
             LIMIT ?6",
        )?;
        let rows = stmt.query_map(
            params![dataset_id, max_lon, min_lon, max_lat, min_lat, limit as i64],
            |r| {
                Ok(MapPoint {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    lon: r.get(2)?,
                    lat: r.get(3)?,
                    geom_type: r.get(4)?,
                })
            },
        )?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Search feature names and descriptions, best match first.
    ///
    /// Every token is matched as a prefix, so "marst" finds "Marston" while
    /// typing. Tokens are quoted, so punctuation in a name cannot become query
    /// syntax; an empty or punctuation-only query returns nothing.
    pub fn search_features(
        &self,
        dataset_id: DatasetId,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SearchHit>, StoreError> {
        let Some(matched) = fts_query(query) else {
            return Ok(Vec::new());
        };
        let mut stmt = self.conn.prepare(
            "SELECT f.id, f.name, fo.path, f.centroid_lon, f.centroid_lat
             FROM feature_fts
             JOIN feature f ON f.id = feature_fts.rowid
             LEFT JOIN folder fo ON fo.id = f.folder_id
             WHERE feature_fts MATCH ?1 AND f.dataset_id = ?2
             ORDER BY bm25(feature_fts), f.id
             LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![matched, dataset_id, limit as i64], |r| {
            Ok(SearchHit {
                id: r.get(0)?,
                name: r.get(1)?,
                folder: r.get(2)?,
                lon: r.get(3)?,
                lat: r.get(4)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// One page of the explorer table, filtered, sorted and counted in SQL.
    ///
    /// The rows and the total share one WHERE clause, so "12 of 4,180" can
    /// never describe a different selection than the rows beneath it.
    pub fn explorer_page(&self, filter: &ExplorerFilter) -> Result<ExplorerPage, StoreError> {
        let (where_sql, values) = explorer_where(filter);
        let count_sql = format!(
            "SELECT COUNT(*) FROM feature f LEFT JOIN folder fo ON fo.id = f.folder_id
             WHERE {where_sql}"
        );
        let total: i64 = self
            .conn
            .query_row(&count_sql, params_from_iter(values.iter()), |r| r.get(0))?;

        let dir = if filter.descending { "DESC" } else { "ASC" };
        let limit_at = values.len() + 1;
        let offset_at = values.len() + 2;
        let sql = format!(
            "SELECT f.id, f.name, fo.path, f.geom_type, f.area_m2, f.length_m
             FROM feature f LEFT JOIN folder fo ON fo.id = f.folder_id
             WHERE {where_sql}
             ORDER BY {} {dir}, f.id
             LIMIT ?{limit_at} OFFSET ?{offset_at}",
            filter.sort.column()
        );
        let mut bound: Vec<Value> = values;
        bound.push(Value::Integer(filter.limit.min(MAX_PAGE) as i64));
        bound.push(Value::Integer(filter.offset as i64));
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(bound.iter()), |r| {
            Ok(ExplorerRow {
                id: r.get(0)?,
                name: r.get(1)?,
                folder: r.get(2)?,
                geom_type: r.get(3)?,
                area_m2: r.get(4)?,
                length_m: r.get(5)?,
            })
        })?;
        let rows = rows.collect::<Result<Vec<_>, _>>()?;
        Ok(ExplorerPage {
            total: total as usize,
            offset: filter.offset,
            rows,
        })
    }

    /// The filter values this dataset can offer, and its feature count.
    pub fn explorer_facets(&self, dataset_id: DatasetId) -> Result<ExplorerFacets, StoreError> {
        let total: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM feature WHERE dataset_id = ?1",
            params![dataset_id],
            |r| r.get(0),
        )?;
        let mut stmt = self.conn.prepare(
            "SELECT geom_type, COUNT(*) FROM feature
             WHERE dataset_id = ?1 AND geom_type IS NOT NULL
             GROUP BY geom_type ORDER BY COUNT(*) DESC, geom_type",
        )?;
        let types = stmt
            .query_map(params![dataset_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<(String, i64)>, _>>()?;
        let mut stmt = self
            .conn
            .prepare("SELECT path FROM folder WHERE dataset_id = ?1 ORDER BY path")?;
        let folders = stmt
            .query_map(params![dataset_id], |r| r.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        Ok(ExplorerFacets {
            total: total as usize,
            types,
            folders,
        })
    }

    /// Feature geometry for the map, simplified and bounded.
    ///
    /// Only features whose bbox meets the viewport are considered, at most
    /// `feature_limit` of them, and each part keeps at most `max_vertices`
    /// vertices (plus its end point, so rings stay closed). This is the
    /// difference between "where the data is" and "what it looks like".
    pub fn map_shapes(
        &self,
        dataset_id: DatasetId,
        bbox: (f64, f64, f64, f64),
        feature_limit: usize,
        max_vertices: usize,
    ) -> Result<MapShapes, StoreError> {
        let matched = self.count_shapes(dataset_id, bbox)?;
        let points = self.map_points(dataset_id, bbox, feature_limit)?;
        let ids: Vec<FeatureId> = points.iter().map(|p| p.id).collect();
        let mut geometry = self.geometries_for(&ids)?;
        let shapes: Vec<MapShape> = points
            .into_iter()
            .map(|p| {
                let parts = geometry.remove(&p.id).unwrap_or_default();
                MapShape {
                    id: p.id,
                    name: p.name,
                    parts: shape_parts(&parts, max_vertices),
                }
            })
            .filter(|s| !s.parts.is_empty())
            .collect();
        Ok(MapShapes { shapes, matched })
    }

    /// Features with geometry whose bbox meets the viewport, ignoring caps.
    /// Counted rather than fetched so a huge viewport stays cheap.
    pub fn count_shapes(
        &self,
        dataset_id: DatasetId,
        bbox: (f64, f64, f64, f64),
    ) -> Result<usize, StoreError> {
        let (min_lon, min_lat, max_lon, max_lat) = bbox;
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM feature f
             JOIN feature_bbox b ON b.id = f.id
             WHERE f.dataset_id = ?1
               AND b.min_lon <= ?2 AND b.max_lon >= ?3
               AND b.min_lat <= ?4 AND b.max_lat >= ?5
               AND EXISTS (SELECT 1 FROM geometry g WHERE g.feature_id = f.id)",
            params![dataset_id, max_lon, min_lon, max_lat, min_lat],
            |r| r.get(0),
        )?;
        Ok(count as usize)
    }

    /// All feature ids in a dataset, without loading markup.
    pub fn feature_ids(&self, dataset_id: DatasetId) -> Result<Vec<FeatureId>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM feature WHERE dataset_id = ?1 ORDER BY id")?;
        let rows = stmt.query_map(params![dataset_id], |r| r.get(0))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn feature_names(
        &self,
        dataset_id: DatasetId,
        ids: &[FeatureId],
    ) -> Result<Vec<Option<String>>, StoreError> {
        let mut found: HashMap<FeatureId, Option<String>> = HashMap::new();
        for chunk in ids.chunks(400) {
            let placeholders = vec!["?"; chunk.len()].join(",");
            let sql = format!(
                "SELECT id, name FROM feature WHERE dataset_id = ?1 AND id IN ({placeholders})"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let mut params: Vec<&dyn rusqlite::ToSql> = Vec::with_capacity(chunk.len() + 1);
            params.push(&dataset_id);
            for id in chunk {
                params.push(id);
            }
            let rows = stmt.query_map(params.as_slice(), |r| {
                Ok((r.get::<_, FeatureId>(0)?, r.get::<_, Option<String>>(1)?))
            })?;
            for row in rows {
                let (id, name) = row?;
                found.insert(id, name);
            }
        }
        Ok(ids.iter().map(|id| found.remove(id).flatten()).collect())
    }

    pub fn export_features(
        &self,
        dataset_id: DatasetId,
        ids: Option<&[FeatureId]>,
    ) -> Result<Vec<ExportFeature>, StoreError> {
        let mut out = Vec::new();
        let base = "SELECT id, folder_id, name, geom_type, raw_xml, position FROM feature
                    WHERE dataset_id = ?1";
        match ids {
            None => {
                let mut stmt = self.conn.prepare(&format!("{base} ORDER BY id"))?;
                let rows = stmt.query_map(params![dataset_id], map_export_feature)?;
                for r in rows {
                    out.push(r?);
                }
            }
            Some(list) => {
                let mut stmt = self
                    .conn
                    .prepare(&format!("{base} AND id = ?2 ORDER BY id"))?;
                for id in list {
                    let row = stmt.query_row(params![dataset_id, id], map_export_feature)?;
                    out.push(row);
                }
                // Callers pass a selection in arbitrary order; export keeps
                // document order, which insertion order (id) already encodes.
                // `position` is per-container and only orders siblings within
                // one folder, so it must not be used to sort globally.
                out.sort_by_key(|f| f.id);
            }
        }
        Ok(out)
    }

    /// Insert one feature during a bulk import, including geometry, attributes,
    /// the bbox index row and the original markup for lossless export.
    pub fn insert_feature_row(
        &mut self,
        dataset_id: DatasetId,
        folder_id: Option<i64>,
        f: &Feature,
        position: i64,
        raw_xml: &str,
    ) -> Result<i64, StoreError> {
        let (min_lon, min_lat, max_lon, max_lat) = match f.bbox {
            Some(b) => (Some(b.0), Some(b.1), Some(b.2), Some(b.3)),
            None => (None, None, None, None),
        };
        let (cx, cy) = match f.bbox {
            Some((a, b, c, d)) => (Some((a + c) / 2.0), Some((b + d) / 2.0)),
            None => (None, None),
        };

        // Measured here, from the parts already in hand, so the import does not
        // need a second pass over the geometry table.
        let parts: Vec<(&str, &str)> = geometry_parts(f).collect();
        let totals = crate::measure::measure_roles(&parts);

        self.conn.execute(
            "INSERT INTO feature(dataset_id, folder_id, source_id, name, description, geom_type,
                                 min_lon, min_lat, max_lon, max_lat, centroid_lon, centroid_lat,
                                 time_begin, time_end, raw_xml, position,
                                 area_m2, length_m, has_polygon, has_line, has_point)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,
                    ?17,?18,?19,?20,?21)",
            params![
                dataset_id,
                folder_id,
                f.id.as_deref(),
                f.name.as_deref(),
                f.description.as_deref(),
                f.geom_type.as_deref(),
                min_lon,
                min_lat,
                max_lon,
                max_lat,
                cx,
                cy,
                f.time_begin.as_deref(),
                f.time_end.as_deref(),
                raw_xml,
                position,
                totals.area_m2,
                totals.length_m,
                totals.polygons as i64,
                totals.lines as i64,
                totals.points as i64,
            ],
        )?;
        let feature_id = self.conn.last_insert_rowid();

        insert_geometry_parts(&self.conn, feature_id, f)?;
        for (key, value) in &f.attributes {
            self.conn.execute(
                "INSERT OR REPLACE INTO attribute(feature_id, key, value) VALUES(?1, ?2, ?3)",
                params![feature_id, key, value],
            )?;
        }
        if let (Some(minx), Some(miny), Some(maxx), Some(maxy)) =
            (min_lon, min_lat, max_lon, max_lat)
        {
            self.conn.execute(
                "INSERT INTO feature_bbox(id, min_lon, max_lon, min_lat, max_lat)
                 VALUES(?1, ?2, ?3, ?4, ?5)",
                params![feature_id, minx, maxx, miny, maxy],
            )?;
        }

        Ok(feature_id)
    }

    pub fn insert_style(
        &mut self,
        dataset_id: DatasetId,
        source_id: &str,
        kind: &str,
        raw_xml: &str,
    ) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT OR REPLACE INTO style(dataset_id, source_id, kind, raw_xml)
             VALUES(?1, ?2, ?3, ?4)",
            params![dataset_id, source_id, kind, raw_xml],
        )?;
        Ok(())
    }

    pub fn set_feature_count(&mut self, dataset_id: DatasetId, n: i64) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE dataset SET feature_count = ?1 WHERE id = ?2",
            params![n, dataset_id],
        )?;
        Ok(())
    }

    pub fn feature_raw_xml(&self, feature_id: FeatureId) -> Result<Option<String>, StoreError> {
        Ok(self.conn.query_row(
            "SELECT raw_xml FROM feature WHERE id = ?1",
            params![feature_id],
            |r| r.get(0),
        )?)
    }

    /// Everything the inspector shows about one placemark, in one round trip.
    ///
    /// The stored markup is capped rather than returned whole: a click must
    /// stay cheap even on a feature with tens of thousands of coordinates.
    pub fn feature_detail(&self, feature_id: FeatureId) -> Result<FeatureDetail, StoreError> {
        let limit = DETAIL_XML_LIMIT;
        let detail = self
            .conn
            .query_row(
                "SELECT f.id, f.dataset_id, f.name, f.description, f.geom_type, fo.path,
                        f.source_id, f.min_lon, f.min_lat, f.max_lon, f.max_lat,
                        f.centroid_lon, f.centroid_lat, f.time_begin, f.time_end,
                        f.area_m2, f.length_m, substr(f.raw_xml, 1, ?2),
                        CASE WHEN f.raw_xml IS NULL THEN 0
                             WHEN length(f.raw_xml) > ?2 THEN 1 ELSE 0 END
                 FROM feature f LEFT JOIN folder fo ON fo.id = f.folder_id
                 WHERE f.id = ?1",
                params![feature_id, limit],
                |r| {
                    let min_lon: Option<f64> = r.get(7)?;
                    let min_lat: Option<f64> = r.get(8)?;
                    let max_lon: Option<f64> = r.get(9)?;
                    let max_lat: Option<f64> = r.get(10)?;
                    let lon: Option<f64> = r.get(11)?;
                    let lat: Option<f64> = r.get(12)?;
                    Ok(FeatureDetail {
                        id: r.get(0)?,
                        dataset_id: r.get(1)?,
                        name: r.get(2)?,
                        description: r.get(3)?,
                        geom_type: r.get(4)?,
                        folder_path: r.get(5)?,
                        source_id: r.get(6)?,
                        bbox: match (min_lon, min_lat, max_lon, max_lat) {
                            (Some(w), Some(s), Some(e), Some(n)) => Some((w, s, e, n)),
                            _ => None,
                        },
                        centroid: match (lon, lat) {
                            (Some(x), Some(y)) => Some((x, y)),
                            _ => None,
                        },
                        time_begin: r.get(13)?,
                        time_end: r.get(14)?,
                        area_m2: r.get(15)?,
                        length_m: r.get(16)?,
                        attributes: Vec::new(),
                        raw_xml: r.get(17)?,
                        raw_xml_truncated: r.get::<_, i64>(18)? != 0,
                    })
                },
            )
            .map_err(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => StoreError::FeatureMissing(feature_id),
                other => StoreError::Db(other),
            })?;

        let mut stmt = self.conn.prepare(
            "SELECT key, IFNULL(value, '') FROM attribute WHERE feature_id = ?1 ORDER BY key",
        )?;
        let rows = stmt.query_map(params![feature_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        let mut detail = detail;
        for row in rows {
            detail.attributes.push(row?);
        }
        Ok(detail)
    }

    /// Rows for the tabular export, in document order.
    ///
    /// Ids are chunked because SQLite caps how many parameters one statement
    /// may bind; 400 keeps the statement small without making the export slow.
    pub fn report_rows(&self, ids: &[FeatureId]) -> Result<Vec<ReportRow>, StoreError> {
        let mut out: Vec<ReportRow> = Vec::with_capacity(ids.len());
        for chunk in ids.chunks(400) {
            let marks = vec!["?"; chunk.len()].join(",");
            let sql = format!(
                "SELECT f.id, f.name, fo.path, f.geom_type, f.centroid_lon, f.centroid_lat,
                        f.area_m2, f.length_m, f.description
                 FROM feature f LEFT JOIN folder fo ON fo.id = f.folder_id
                 WHERE f.id IN ({marks})"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), |r| {
                Ok(ReportRow {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    folder: r.get(2)?,
                    geom_type: r.get(3)?,
                    lon: r.get(4)?,
                    lat: r.get(5)?,
                    area_m2: r.get(6)?,
                    length_m: r.get(7)?,
                    description: r.get(8)?,
                    attributes: Vec::new(),
                })
            })?;
            let start = out.len();
            for row in rows {
                out.push(row?);
            }

            let attr_sql = format!(
                "SELECT feature_id, key, IFNULL(value, '') FROM attribute
                 WHERE feature_id IN ({marks}) ORDER BY feature_id, key"
            );
            let mut attrs = self.conn.prepare(&attr_sql)?;
            let rows = attrs.query_map(rusqlite::params_from_iter(chunk.iter()), |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?;
            let mut by_feature: HashMap<i64, Vec<(String, String)>> = HashMap::new();
            for row in rows {
                let (feature_id, key, value) = row?;
                by_feature.entry(feature_id).or_default().push((key, value));
            }
            for row in out[start..].iter_mut() {
                if let Some(attrs) = by_feature.remove(&row.id) {
                    row.attributes = attrs;
                }
            }
        }
        // A selection arrives in arbitrary order; document order is id order.
        out.sort_by_key(|r| r.id);
        Ok(out)
    }

    pub fn folder_path_for(&self, feature_id: FeatureId) -> Result<Option<String>, StoreError> {
        Ok(self.conn.query_row(
            "SELECT fo.path FROM feature f LEFT JOIN folder fo ON fo.id = f.folder_id
             WHERE f.id = ?1",
            params![feature_id],
            |r| r.get(0),
        )?)
    }

    /// Geometry parts of a feature: (part, role, coordinates) in part order.
    pub fn geometries(&self, feature_id: FeatureId) -> Result<Vec<GeometryRow>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT part, role, coords FROM geometry WHERE feature_id = ?1 ORDER BY part",
        )?;
        let rows = stmt.query_map(params![feature_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn set_archive_sha(&mut self, dataset_id: DatasetId, sha: &str) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE dataset SET archive_sha256 = ?1 WHERE id = ?2",
            params![sha, dataset_id],
        )?;
        Ok(())
    }

    /// Every dataset in the library, oldest first.
    pub fn list_datasets(&self) -> Result<Vec<DatasetRow>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, feature_count, archive_sha256 FROM dataset ORDER BY id")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Find an already-imported dataset with the same source archive.
    pub fn dataset_by_sha(
        &self,
        sha: &str,
    ) -> Result<Option<(DatasetId, String, i64)>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, feature_count FROM dataset WHERE archive_sha256 = ?1 LIMIT 1",
        )?;
        let mut rows = stmt.query(params![sha])?;
        match rows.next()? {
            Some(r) => Ok(Some((r.get(0)?, r.get(1)?, r.get(2)?))),
            None => Ok(None),
        }
    }

    pub fn dataset_sha(&self, dataset_id: DatasetId) -> Result<Option<String>, StoreError> {
        match self.conn.query_row(
            "SELECT archive_sha256 FROM dataset WHERE id = ?1",
            params![dataset_id],
            |r| r.get(0),
        ) {
            Ok(sha) => Ok(sha),
            // A missing dataset is a normal answer here; callers that need to
            // distinguish it check the dataset itself.
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Delete a dataset and everything derived from it.
    ///
    /// `foreign_keys` stays off for this connection, and the R*Tree and FTS
    /// tables have no foreign keys at all, so every dependent table is cleared
    /// explicitly instead of trusting a cascade. The stored original is the
    /// application layer's business: this only touches the index.
    pub fn delete_dataset(&mut self, dataset_id: DatasetId) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM feature_bbox WHERE id IN
               (SELECT id FROM feature WHERE dataset_id = ?1)",
            params![dataset_id],
        )?;
        for table in ["geometry", "attribute"] {
            tx.execute(
                &format!(
                    "DELETE FROM {table} WHERE feature_id IN
                       (SELECT id FROM feature WHERE dataset_id = ?1)"
                ),
                params![dataset_id],
            )?;
        }
        tx.execute(
            "DELETE FROM folder_item WHERE folder_id IN
               (SELECT id FROM folder WHERE dataset_id = ?1)",
            params![dataset_id],
        )?;
        for table in [
            "document_item",
            "style",
            "unsupported_element",
            "feature",
            "folder",
        ] {
            tx.execute(
                &format!("DELETE FROM {table} WHERE dataset_id = ?1"),
                params![dataset_id],
            )?;
        }
        let removed = tx.execute("DELETE FROM dataset WHERE id = ?1", params![dataset_id])?;
        if removed == 0 {
            return Err(StoreError::DatasetMissing(dataset_id));
        }
        // Rebuild rather than delete per row: the table is external content, so
        // stale index entries would otherwise outlive their rows and reuse a
        // rowid on the next import.
        tx.execute("INSERT INTO feature_fts(feature_fts) VALUES('rebuild')", [])?;
        tx.commit()?;
        Ok(())
    }

    /// Reclaim file space released by deletions. This rewrites the database,
    /// so callers keep it off an interactive path when they can.
    pub fn vacuum(&self) -> Result<(), StoreError> {
        self.conn.execute_batch("VACUUM")?;
        Ok(())
    }

    pub fn folder_count(&self, dataset_id: DatasetId) -> Result<i64, StoreError> {
        Ok(self.conn.query_row(
            "SELECT count(*) FROM folder WHERE dataset_id = ?1",
            params![dataset_id],
            |r| r.get(0),
        )?)
    }

    /// Bounding box of every feature with geometry, as (min_lon, min_lat,
    /// max_lon, max_lat).
    pub fn dataset_bounds(
        &self,
        dataset_id: DatasetId,
    ) -> Result<Option<(f64, f64, f64, f64)>, StoreError> {
        let row: (Option<f64>, Option<f64>, Option<f64>, Option<f64>) = self.conn.query_row(
            "SELECT min(min_lon), min(min_lat), max(max_lon), max(max_lat)
             FROM feature WHERE dataset_id = ?1",
            params![dataset_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        Ok(match row {
            (Some(a), Some(b), Some(c), Some(d)) => Some((a, b, c, d)),
            _ => None,
        })
    }

    /// Geometry rows for many features at once, keyed by feature id.
    ///
    /// Selection fetches geometry for every bbox candidate, so doing it one
    /// feature at a time turns a single gesture into tens of thousands of
    /// statements. Ids are chunked to stay under SQLite's variable limit.
    pub fn geometries_for(&self, ids: &[FeatureId]) -> Result<FeatureGeometry, StoreError> {
        let mut out: FeatureGeometry = HashMap::new();
        for chunk in ids.chunks(400) {
            let marks = vec!["?"; chunk.len()].join(",");
            let sql = format!(
                "SELECT feature_id, part, role, coords FROM geometry
                 WHERE feature_id IN ({marks}) ORDER BY feature_id, part"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), |r| {
                Ok((
                    r.get::<_, FeatureId>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?;
            for row in rows {
                let (feature_id, part, role, coords) = row?;
                out.entry(feature_id)
                    .or_default()
                    .push((part, role, coords));
            }
        }
        Ok(out)
    }

    pub fn record_unsupported(
        &mut self,
        dataset_id: DatasetId,
        items: &[(String, i64)],
    ) -> Result<(), StoreError> {
        for (qname, count) in items {
            self.conn.execute(
                "INSERT OR REPLACE INTO unsupported_element(dataset_id, qname, count)
                 VALUES(?1, ?2, ?3)",
                params![dataset_id, qname, count],
            )?;
        }
        Ok(())
    }

    /// Elements preserved but not modelled, most frequent first.
    pub fn unsupported(&self, dataset_id: DatasetId) -> Result<Vec<(String, i64)>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT qname, count FROM unsupported_element WHERE dataset_id = ?1
             ORDER BY count DESC, qname",
        )?;
        let rows = stmt.query_map(params![dataset_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn style_count(&self, dataset_id: DatasetId) -> Result<i64, StoreError> {
        Ok(self.conn.query_row(
            "SELECT count(*) FROM style WHERE dataset_id = ?1",
            params![dataset_id],
            |r| r.get(0),
        )?)
    }

    /// Every feature in a dataset, including those without a bounding box
    /// (for example `Model` placemarks or empty placeholders).
    pub fn features_all(
        &self,
        dataset_id: DatasetId,
        limit: usize,
    ) -> Result<Vec<FeatureRow>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, geom_type, min_lon, min_lat, max_lon, max_lat
             FROM feature WHERE dataset_id = ?1 ORDER BY id LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![dataset_id, limit as i64], |r| {
            let bbox = match (
                r.get::<_, Option<f64>>(3)?,
                r.get::<_, Option<f64>>(4)?,
                r.get::<_, Option<f64>>(5)?,
                r.get::<_, Option<f64>>(6)?,
            ) {
                (Some(a), Some(b), Some(c), Some(d)) => Some((a, b, c, d)),
                _ => None,
            };
            Ok(FeatureRow {
                id: r.get(0)?,
                name: r.get(1)?,
                geom_type: r.get(2)?,
                bbox,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn attributes(&self, feature_id: FeatureId) -> Result<Vec<(String, String)>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT key, value FROM attribute WHERE feature_id = ?1 ORDER BY key")?;
        let rows = stmt.query_map(params![feature_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?.unwrap_or_default(),
            ))
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }
}

fn column_exists(conn: &Connection, table: &str, column: &str) -> Result<bool, StoreError> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let name: String = row.get(1)?;
        if name == column {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Largest page the explorer will return, whatever the caller asks for.
const MAX_PAGE: usize = 500;

/// The WHERE clause for an explorer filter, with its bound values.
///
/// Clause shapes are fixed strings; caller values only ever arrive as `?N`
/// parameters. `f.dataset_id` is always `?1`, so the numbering is stable.
fn explorer_where(filter: &ExplorerFilter) -> (String, Vec<Value>) {
    let mut clauses = vec!["f.dataset_id = ?1".to_string()];
    let mut values = vec![Value::Integer(filter.dataset_id)];

    if let Some(text) = filter.text.as_deref() {
        // One clause per word, all of which must match somewhere: typing two
        // words narrows the result, it does not widen it. LIKE is ASCII
        // case-insensitive, which is what the names in a KMZ need.
        for word in text.split_whitespace().take(8) {
            let pattern = format!("%{}%", escape_like(word));
            let at = values.len() + 1;
            clauses.push(format!(
                "(f.name LIKE ?{at} ESCAPE '\\' OR f.description LIKE ?{at} ESCAPE '\\'
                  OR fo.path LIKE ?{at} ESCAPE '\\')"
            ));
            values.push(Value::Text(pattern));
        }
    }
    if let Some(kind) = filter.geom_type.as_deref().filter(|k| !k.is_empty()) {
        // The table's Type filter offers the plain words the readouts use, so
        // `area` has to cover `Polygon` and `MultiPolygon` alike, and `line`
        // covers `LineString`, `MultiLineString` and a `gx:Track`. Anything
        // else is a name the app has not met, and is matched as the file
        // spells it. LIKE is ASCII case-insensitive, which is what KML names
        // need; the same bound value is referenced four times.
        let at = values.len() + 1;
        clauses.push(format!(
            "(f.geom_type = ?{at}
              OR (?{at} = 'area' AND f.geom_type LIKE '%Polygon%')
              OR (?{at} = 'line' AND (f.geom_type LIKE '%Line%' OR f.geom_type LIKE '%Track%'))
              OR (?{at} = 'point' AND f.geom_type LIKE '%Point%'))"
        ));
        values.push(Value::Text(kind.to_string()));
    }
    if let Some(folder) = filter.folder.as_deref().filter(|f| !f.is_empty()) {
        // The folder itself and every folder below it, so choosing `Yard`
        // does not hide the features in `Yard / Tools`.
        let at = values.len() + 1;
        let below = values.len() + 2;
        clauses.push(format!(
            "(fo.path = ?{at} OR fo.path LIKE ?{below} ESCAPE '\\')"
        ));
        values.push(Value::Text(folder.to_string()));
        values.push(Value::Text(format!("{} / %", escape_like(folder))));
    }
    (clauses.join(" AND "), values)
}

/// Escape a value for `LIKE ... ESCAPE '\'`, so a name containing `%` or `_`
/// matches literally instead of acting as a wildcard.
fn escape_like(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    for ch in text.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// Turn user input into an FTS5 MATCH expression, or `None` if nothing is left.
///
/// FTS5 treats many characters as operators, so each token is wrapped in quotes
/// and every token gets a prefix star. At most eight tokens are used: a paste
/// of a whole sentence should still find something rather than time out.
fn fts_query(input: &str) -> Option<String> {
    let tokens: Vec<String> = input
        .split(|c: char| c.is_whitespace() || c == '"')
        // One-letter tokens match nearly everything through prefix search, so
        // they are dropped rather than allowed to widen the result set.
        .filter(|t| t.chars().count() > 1)
        .take(8)
        .map(|t| format!("\"{}\"*", t.replace('*', "")))
        .collect();
    if tokens.is_empty() {
        None
    } else {
        Some(tokens.join(" AND "))
    }
}

/// Turn stored geometry rows into drawable parts.
///
/// Write a feature's geometry parts: its paths first (points, lines, tracks and
/// model locations), then polygon rings, numbered in one sequence so part order
/// is stable for the map and for measurement.
fn insert_geometry_parts(
    conn: &Connection,
    feature_id: FeatureId,
    f: &Feature,
) -> Result<(), rusqlite::Error> {
    for (part, (role, coords)) in geometry_parts(f).enumerate() {
        conn.execute(
            "INSERT INTO geometry(feature_id, part, role, coords) VALUES(?1, ?2, ?3, ?4)",
            params![feature_id, part as i64, role, coords],
        )?;
    }
    Ok(())
}

/// A feature's geometry parts in order, as `(role, coordinates)`.
///
/// The single source of truth for what a path, an outer ring and a hole are,
/// shared by insertion and by the measurement pass, so the two cannot drift.
fn geometry_parts(f: &Feature) -> impl Iterator<Item = (&str, &str)> {
    // An overlay footprint never has holes: a wrapped box splits into two
    // rings, and both are separate outer parts of the same footprint.
    let overlay = f.geom_type.as_deref() == Some("GroundOverlay");
    f.coords_text
        .iter()
        .map(|c| ("path", c.as_str()))
        .chain(f.paths.iter().map(|p| ("path", p.as_str())))
        .chain(f.rings.iter().map(move |(role, ring)| {
            (if overlay { "outer" } else { role.as_str() }, ring.as_str())
        }))
}

/// `outer` starts a polygon, `inner` adds a hole to it, and any other role is a
/// point (one coordinate) or a path (more). A hole with no outer ring is drawn
/// as a path rather than dropped, so nothing disappears silently.
fn shape_parts(rows: &[GeometryRow], max_vertices: usize) -> Vec<MapGeometry> {
    let mut out = Vec::new();
    let mut polygon: Option<Vec<Vec<(f64, f64)>>> = None;

    fn flush(out: &mut Vec<MapGeometry>, polygon: &mut Option<Vec<Vec<(f64, f64)>>>) {
        if let Some(rings) = polygon.take() {
            out.push(MapGeometry::Polygon(rings));
        }
    }

    for (_, role, coords) in rows {
        let xy: Vec<(f64, f64)> = crate::search::parse_coords(coords)
            .into_iter()
            .map(|p| (p.lon, p.lat))
            .collect();
        match role.as_str() {
            "outer" => {
                flush(&mut out, &mut polygon);
                polygon = Some(vec![simplify(&xy, max_vertices, true)]);
            }
            "inner" => match polygon.as_mut() {
                Some(rings) => rings.push(simplify(&xy, max_vertices, true)),
                None => out.push(MapGeometry::Line(simplify(&xy, max_vertices, false))),
            },
            _ => {
                flush(&mut out, &mut polygon);
                match xy.len() {
                    0 => {}
                    1 => out.push(MapGeometry::Point(xy[0].0, xy[0].1)),
                    _ => out.push(MapGeometry::Line(simplify(&xy, max_vertices, false))),
                }
            }
        }
    }
    flush(&mut out, &mut polygon);
    out
}

/// Keep at most `max` vertices by striding, always keeping the last point.
/// Rings are closed afterwards, because a strided ring can lose its closure.
fn simplify(points: &[(f64, f64)], max: usize, ring: bool) -> Vec<(f64, f64)> {
    if points.len() <= max || max < 2 {
        return points.to_vec();
    }
    let stride = points.len().div_ceil(max);
    let mut out: Vec<(f64, f64)> = points.iter().step_by(stride).copied().collect();
    if let (Some(&last), Some(&kept)) = (points.last(), out.last()) {
        if kept != last {
            out.push(last);
        }
    }
    if ring {
        if let Some(&first) = out.first() {
            if out.last() != Some(&first) {
                out.push(first);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::Document;

    const KML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
  <Document>
    <name>Test</name>
    <Folder><name>North</name>
      <Folder><name>Inner</name>
        <Placemark id="a"><name>A</name>
          <ExtendedData><Data name="owner"><value>Ann</value></Data></ExtendedData>
          <Point><coordinates>-2.0,53.0,0</coordinates></Point></Placemark>
      </Folder>
      <Placemark id="b"><name>B</name>
        <Point><coordinates>10.0,20.0,0</coordinates></Point></Placemark>
    </Folder>
    <Placemark id="c"><name>C</name>
      <Polygon><outerBoundaryIs><LinearRing>
        <coordinates>0,0 0,1 1,1 0,0</coordinates>
      </LinearRing></outerBoundaryIs></Polygon></Placemark>
  </Document>
</kml>"#;

    fn imported() -> (Store, DatasetId) {
        let doc = Document::parse(KML).unwrap();
        let idx = doc.index();
        let mut store = Store::open_in_memory().unwrap();
        let id = store.import_dataset("test", &idx, Some("abc")).unwrap();
        (store, id)
    }

    #[test]
    fn imports_features_folders_and_attributes() {
        let (store, id) = imported();
        assert_eq!(store.feature_count(id).unwrap(), 3);

        let all = store
            .features_in_bbox(id, -180.0, -90.0, 180.0, 90.0, 100)
            .unwrap();
        assert_eq!(all.len(), 3);

        let a = all.iter().find(|f| f.name.as_deref() == Some("A")).unwrap();
        let attrs = store.attributes(a.id).unwrap();
        assert_eq!(attrs, vec![("owner".to_string(), "Ann".to_string())]);
    }

    #[test]
    fn rtree_filters_by_bounding_box() {
        let (store, id) = imported();
        let hits = store
            .features_in_bbox(id, -3.0, 52.0, -1.0, 54.0, 100)
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name.as_deref(), Some("A"));

        let near_b = store
            .features_in_bbox(id, 9.0, 19.0, 11.0, 21.0, 100)
            .unwrap();
        assert_eq!(near_b.len(), 1);
        assert_eq!(near_b[0].name.as_deref(), Some("B"));

        let origin = store
            .features_in_bbox(id, -0.5, -0.5, 0.5, 0.5, 100)
            .unwrap();
        assert!(origin.iter().any(|f| f.name.as_deref() == Some("C")));
        assert!(!origin.iter().any(|f| f.name.as_deref() == Some("A")));
    }

    #[test]
    fn limit_is_respected() {
        let (store, id) = imported();
        let hits = store
            .features_in_bbox(id, -180.0, -90.0, 180.0, 90.0, 2)
            .unwrap();
        assert_eq!(hits.len(), 2);
    }

    #[test]
    fn schema_version_is_recorded() {
        let (store, _) = imported();
        assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
    }

    #[test]
    fn folder_hierarchy_is_joined_correctly() {
        let (store, id) = imported();
        let path: String = store
            .conn
            .query_row(
                "SELECT path FROM folder WHERE dataset_id = ?1 AND name = 'Inner'",
                params![id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(path, "North / Inner");

        let linked: i64 = store
            .conn
            .query_row(
                "SELECT count(*) FROM feature WHERE dataset_id = ?1 AND folder_id IS NOT NULL",
                params![id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(linked, 2);
    }
}
