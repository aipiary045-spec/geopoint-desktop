//! Address lookup through a Nominatim-compatible endpoint.
//!
//! This is the client ADR-024 describes: one request per explicit user action,
//! at least a second apart, cached on disk, identified by a User-Agent that
//! names the app, with the ODbL attribution the results must carry.
//!
//! Three rules shape the code:
//!
//! * **The app never searches while the user types.** `search` is called from a
//!   button or Enter, and there is no timer here, because the public Nominatim
//!   policy forbids autocomplete.
//! * **The spacing is enforced here, not by the caller.** `spacing_wait` is a
//!   pure function of the last request time, and that time is stored in the
//!   cache database, so closing and reopening the app does not reset it.
//! * **Two answers inside the cache window cost nothing.** A fresh entry is
//!   served without touching the network, which is what the policy asks for
//!   and what keeps a repeated search instant.
//!
//! A cache entry is keyed by provider, normalised query and limit, so changing
//! the endpoint (`prefs.json` → `geocode_endpoint`) never mixes two providers'
//! answers. Only the last request timestamp is kept beside the answers: a log
//! of every address typed would be a diary of where the user looked, so it is
//! deliberately not written.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

/// Shown wherever results are shown. Nominatim's data is ODbL.
pub const ATTRIBUTION: &str = "© OpenStreetMap contributors (ODbL)";

/// The public instance. A self-hosted or proxied Nominatim is the same shape.
pub const DEFAULT_ENDPOINT: &str = "https://nominatim.openstreetmap.org";

/// The policy's absolute maximum is one request per second, for the whole
/// application. This is that second, with no attempt to shave it.
pub const MIN_INTERVAL_MS: i64 = 1_000;

/// How long a cached answer is reused. Addresses change slowly; a month keeps
/// the app polite without serving a years-old answer.
pub const CACHE_TTL_SECS: i64 = 30 * 24 * 3600;

/// Entries kept before the oldest are pruned. At roughly a kilobyte each this
/// is a couple of megabytes in the worst case.
pub const CACHE_ENTRIES: i64 = 2_000;

/// Nominatim's own default is 10; the UI asks for five.
pub const MAX_RESULTS: usize = 10;

/// One place the provider found, with the fields the window needs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AddressResult {
    pub display_name: String,
    pub lat: f64,
    pub lon: f64,
    /// Nominatim's `type`, e.g. `house`, `city`, `road`.
    pub kind: Option<String>,
    /// `(west, south, east, north)` in degrees, when the provider sent one.
    pub bbox: Option<[f64; 4]>,
}

/// What one search produced, and whether the network was involved.
#[derive(Debug, Clone, PartialEq)]
pub struct AddressSearch {
    pub results: Vec<AddressResult>,
    pub cached: bool,
}

/// A raw HTTP answer. The transport never decides what a status means.
#[derive(Debug, Clone, PartialEq)]
pub struct HttpReply {
    pub status: u16,
    pub body: String,
    /// The `Retry-After` header in seconds, when the provider sent one.
    pub retry_after: Option<u64>,
}

/// The one thing this module needs from the outside world.
///
/// Implementing it separately is what lets the whole client — spacing, caching,
/// parsing, error mapping — be tested without a network.
pub trait GeocodeTransport {
    fn get(&self, url: &str, user_agent: &str) -> Result<HttpReply, String>;
}

/// The shipped transport: blocking HTTPS through `ureq`.
pub struct UreqTransport;

impl GeocodeTransport for UreqTransport {
    fn get(&self, url: &str, user_agent: &str) -> Result<HttpReply, String> {
        let answer = ureq::get(url)
            .set("User-Agent", user_agent)
            .set("Accept", "application/json")
            .timeout(Duration::from_secs(12))
            .call();
        match answer {
            Ok(response) => {
                let status = response.status();
                let retry_after = retry_after(&response);
                let body = response
                    .into_string()
                    .map_err(|e| format!("the answer could not be read: {e}"))?;
                Ok(HttpReply {
                    status,
                    body,
                    retry_after,
                })
            }
            // `ureq` treats 4xx/5xx as errors, but a status is an answer, not a
            // transport failure: 429 has a `Retry-After` worth reading.
            Err(ureq::Error::Status(status, response)) => {
                let retry_after = retry_after(&response);
                let body = response.into_string().unwrap_or_default();
                Ok(HttpReply {
                    status,
                    body,
                    retry_after,
                })
            }
            Err(ureq::Error::Transport(t)) => Err(t.to_string()),
        }
    }
}

fn retry_after(response: &ureq::Response) -> Option<u64> {
    response
        .header("retry-after")
        .and_then(|v| v.trim().parse::<u64>().ok())
}

#[derive(Debug, thiserror::Error)]
pub enum GeocodeError {
    #[error("address lookup needs an internet connection ({0}) — type coordinates instead")]
    Offline(String),
    #[error("the address service asked GeoPoint to slow down; try again in {0} seconds")]
    Busy(u64),
    #[error("the address service refused the request (HTTP {0})")]
    Refused(u16),
    #[error("the address service sent an answer GeoPoint cannot read: {0}")]
    Malformed(String),
    #[error("the address cache could not be used: {0}")]
    Cache(String),
    #[error("the address provider must be an http:// or https:// URL")]
    BadEndpoint,
    #[error("type an address or place name first")]
    EmptyQuery,
}

/// Everything configurable about a search, so tests can shrink the clock and a
/// user can point at their own instance.
#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    pub endpoint: String,
    pub user_agent: String,
    pub min_interval_ms: i64,
    pub ttl_secs: i64,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            endpoint: DEFAULT_ENDPOINT.to_string(),
            user_agent: user_agent(),
            min_interval_ms: MIN_INTERVAL_MS,
            ttl_secs: CACHE_TTL_SECS,
        }
    }
}

impl Options {
    /// The default settings, with the user's configured provider if there is one.
    pub fn with_endpoint(endpoint: Option<&str>) -> Self {
        let mut options = Self::default();
        if let Some(endpoint) = endpoint {
            if !endpoint.trim().is_empty() {
                options.endpoint = endpoint.trim().to_string();
            }
        }
        options
    }
}

/// The identifying User-Agent Nominatim requires; a library default is refused
/// by policy. The URL is the project's own address, so a provider with a problem
/// has somewhere to look.
pub fn user_agent() -> String {
    format!(
        "GeoPoint/{} (+https://github.com/aipiary045-spec/geopoint-desktop)",
        env!("CARGO_PKG_VERSION")
    )
}

/// Where a library's address answers live: `cache/` is disposable, beside
/// `prefs.json`, and is not part of the index.
pub fn cache_path(root: &Path) -> PathBuf {
    root.join("cache").join("geocode.db")
}

/// Run one search: cache first, then one rate-limited request.
///
/// `limit` is clamped to 1..=10 rather than trusted, so a caller cannot turn
/// this into a bulk query by accident.
pub fn search(
    root: &Path,
    options: &Options,
    transport: &dyn GeocodeTransport,
    query: &str,
    limit: usize,
) -> Result<AddressSearch, GeocodeError> {
    let Some(query) = normalise_query(query) else {
        return Err(GeocodeError::EmptyQuery);
    };
    let limit = limit.clamp(1, MAX_RESULTS);
    let endpoint = options.endpoint.trim().trim_end_matches('/').to_string();
    if !(endpoint.starts_with("http://") || endpoint.starts_with("https://")) {
        return Err(GeocodeError::BadEndpoint);
    }

    let cache = Cache::open(root)?;
    let key = cache_key(&endpoint, &query, limit);
    let now = now_secs();
    if let Some(results) = cache.get(&key, now, options.ttl_secs)? {
        return Ok(AddressSearch {
            results,
            cached: true,
        });
    }

    // The wait is computed from the persisted timestamp, so it survives a
    // restart. Sleep happens before the request, never after it.
    let wait = spacing_wait(cache.last_request()?, now_ms(), options.min_interval_ms);
    if wait > 0 {
        std::thread::sleep(Duration::from_millis(wait as u64));
    }
    cache.note_request(now_ms())?;

    let reply = transport
        .get(&search_url(&endpoint, &query, limit), &options.user_agent)
        .map_err(GeocodeError::Offline)?;

    match reply.status {
        200 => {}
        429 => {
            let seconds = reply
                .retry_after
                .unwrap_or((options.min_interval_ms.max(MIN_INTERVAL_MS) / 1000) as u64);
            return Err(GeocodeError::Busy(seconds.max(1)));
        }
        other => return Err(GeocodeError::Refused(other)),
    }

    let results = parse_results(&reply.body)?;
    cache.put(&key, &query, now, &results, options.ttl_secs)?;
    Ok(AddressSearch {
        results,
        cached: false,
    })
}

/// Collapse whitespace and drop surrounding commas, or `None` when nothing is
/// left. The key is lowercased; the request keeps the user's own casing.
pub fn normalise_query(text: &str) -> Option<String> {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed.trim_matches(|c: char| c == ',' || c.is_whitespace());
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// How long to wait before the next request may be sent.
///
/// Zero when this is the first request or the last one is old enough. A clock
/// that moved backwards is treated as "just asked", because the cost of waiting
/// a second is nothing next to the cost of being blocked.
pub fn spacing_wait(last_request_ms: Option<i64>, now_ms: i64, min_interval_ms: i64) -> i64 {
    let Some(last) = last_request_ms else {
        return 0;
    };
    if min_interval_ms <= 0 {
        return 0;
    }
    let elapsed = now_ms - last;
    if elapsed < 0 || elapsed < min_interval_ms {
        (min_interval_ms - elapsed.max(0)).max(0)
    } else {
        0
    }
}

/// `…/search?q=…&format=jsonv2&limit=…&addressdetails=1&dedupe=1`.
pub fn search_url(endpoint: &str, query: &str, limit: usize) -> String {
    format!(
        "{}/search?q={}&format=jsonv2&limit={}&addressdetails=1&dedupe=1",
        endpoint.trim_end_matches('/'),
        percent_encode(query),
        limit
    )
}

/// Percent-encode a query parameter. Unreserved characters pass through, every
/// other byte becomes `%XX`, which is what the provider expects for spaces,
/// commas, apostrophes and non-Latin scripts.
fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.as_bytes() {
        let keep = byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'.' | b'_' | b'~');
        if keep {
            out.push(*byte as char);
        } else {
            use std::fmt::Write as _;
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// A cache key that cannot collide across providers or limits.
fn cache_key(endpoint: &str, query: &str, limit: usize) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(endpoint.trim().to_lowercase().as_bytes());
    hasher.update([0x1f]);
    hasher.update(query.to_lowercase().as_bytes());
    hasher.update([0x1f]);
    hasher.update(limit.to_string().as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{b:02x}");
    }
    hex
}

/// Nominatim's `jsonv2` place, narrowed to what is kept.
#[derive(Debug, Deserialize)]
struct RawPlace {
    lat: String,
    lon: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default, rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    boundingbox: Option<Vec<String>>,
}

/// Read a `jsonv2` array. A place whose coordinates are missing, unparseable or
/// outside the world is dropped rather than shown as a point on the map.
pub fn parse_results(body: &str) -> Result<Vec<AddressResult>, GeocodeError> {
    let raw: Vec<RawPlace> = serde_json::from_str(body)
        .map_err(|e| GeocodeError::Malformed(format!("not a place list: {e}")))?;
    let mut results = Vec::new();
    for place in raw {
        let (Ok(lat), Ok(lon)) = (
            place.lat.trim().parse::<f64>(),
            place.lon.trim().parse::<f64>(),
        ) else {
            continue;
        };
        if !lat.is_finite()
            || !lon.is_finite()
            || !(-90.0..=90.0).contains(&lat)
            || !(-180.0..=180.0).contains(&lon)
        {
            continue;
        }
        let Some(name) = place
            .display_name
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
        else {
            continue;
        };
        results.push(AddressResult {
            display_name: name,
            lat,
            lon,
            kind: place.kind.filter(|k| !k.trim().is_empty()),
            bbox: parse_bbox(place.boundingbox.as_deref()),
        });
    }
    Ok(results)
}

/// Nominatim sends `[south, north, west, east]`; the window wants the usual
/// `(west, south, east, north)`.
fn parse_bbox(values: Option<&[String]>) -> Option<[f64; 4]> {
    let values = values?;
    let n: Vec<f64> = values
        .iter()
        .filter_map(|v| v.trim().parse().ok())
        .collect();
    if n.len() != 4 || !n.iter().all(|v| v.is_finite()) {
        return None;
    }
    Some([n[2], n[0], n[3], n[1]])
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// The answers, and the single timestamp that keeps the app inside the rate
/// limit across restarts.
struct Cache {
    conn: Connection,
}

impl Cache {
    fn open(root: &Path) -> Result<Self, GeocodeError> {
        let path = cache_path(root);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(cache_io)?;
        }
        let conn = Connection::open(&path).map_err(cache_err)?;
        conn.busy_timeout(Duration::from_millis(5_000))
            .map_err(cache_err)?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;
             CREATE TABLE IF NOT EXISTS geocode_cache (
                 key TEXT PRIMARY KEY,
                 query TEXT NOT NULL,
                 fetched_at INTEGER NOT NULL,
                 payload TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS geocode_meta (
                 k TEXT PRIMARY KEY,
                 v TEXT NOT NULL
             );",
        )
        .map_err(cache_err)?;
        Ok(Self { conn })
    }

    fn get(
        &self,
        key: &str,
        now: i64,
        ttl_secs: i64,
    ) -> Result<Option<Vec<AddressResult>>, GeocodeError> {
        let row: Option<(i64, String)> = self
            .conn
            .query_row(
                "SELECT fetched_at, payload FROM geocode_cache WHERE key = ?1",
                params![key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(cache_err)?;
        let Some((fetched_at, payload)) = row else {
            return Ok(None);
        };
        if now - fetched_at > ttl_secs {
            let _ = self
                .conn
                .execute("DELETE FROM geocode_cache WHERE key = ?1", params![key]);
            return Ok(None);
        }
        match serde_json::from_str::<Vec<AddressResult>>(&payload) {
            Ok(results) => Ok(Some(results)),
            // A damaged row is not worth failing a search over: drop it and ask.
            Err(_) => {
                let _ = self
                    .conn
                    .execute("DELETE FROM geocode_cache WHERE key = ?1", params![key]);
                Ok(None)
            }
        }
    }

    fn put(
        &self,
        key: &str,
        query: &str,
        now: i64,
        results: &[AddressResult],
        ttl_secs: i64,
    ) -> Result<(), GeocodeError> {
        let payload = serde_json::to_string(results)
            .map_err(|e| GeocodeError::Cache(format!("the answer could not be stored: {e}")))?;
        self.conn
            .execute(
                "INSERT OR REPLACE INTO geocode_cache (key, query, fetched_at, payload)
                 VALUES (?1, ?2, ?3, ?4)",
                params![key, query, now, payload],
            )
            .map_err(cache_err)?;
        // Older than twice the window: no search will ever read it again.
        let _ = self.conn.execute(
            "DELETE FROM geocode_cache WHERE fetched_at < ?1",
            params![now - ttl_secs.saturating_mul(2)],
        );
        let _ = self.conn.execute(
            "DELETE FROM geocode_cache WHERE key NOT IN (
                 SELECT key FROM geocode_cache ORDER BY fetched_at DESC LIMIT ?1)",
            params![CACHE_ENTRIES],
        );
        Ok(())
    }

    fn last_request(&self) -> Result<Option<i64>, GeocodeError> {
        let value: Option<String> = self
            .conn
            .query_row(
                "SELECT v FROM geocode_meta WHERE k = 'last_request_ms'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(cache_err)?;
        Ok(value.and_then(|v| v.parse().ok()))
    }

    fn note_request(&self, at_ms: i64) -> Result<(), GeocodeError> {
        self.conn
            .execute(
                "INSERT OR REPLACE INTO geocode_meta (k, v) VALUES ('last_request_ms', ?1)",
                params![at_ms.to_string()],
            )
            .map_err(cache_err)?;
        Ok(())
    }
}

fn cache_err(e: rusqlite::Error) -> GeocodeError {
    GeocodeError::Cache(e.to_string())
}

fn cache_io(e: std::io::Error) -> GeocodeError {
    GeocodeError::Cache(e.to_string())
}
