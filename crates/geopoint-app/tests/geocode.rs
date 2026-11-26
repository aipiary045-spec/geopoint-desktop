//! The address client without a network.
//!
//! Every test here drives the real code — spacing, cache, URL, JSON, error
//! mapping — through a fake `GeocodeTransport`, so the only thing not covered is
//! `ureq` itself. The provider's own answers are fixtures copied from the
//! `jsonv2` shape Nominatim documents.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use geopoint_app::geocode::{self, GeocodeError, GeocodeTransport, HttpReply, Options};

/// A transport that hands back queued answers and records what it was asked.
struct Fake {
    replies: Mutex<VecDeque<HttpReply>>,
    urls: Mutex<Vec<String>>,
    agents: Mutex<Vec<String>>,
    /// Set to make every call fail at the transport layer (DNS, TLS, offline).
    broken: bool,
}

impl Fake {
    fn new(replies: Vec<HttpReply>) -> Self {
        Self {
            replies: Mutex::new(replies.into()),
            urls: Mutex::new(Vec::new()),
            agents: Mutex::new(Vec::new()),
            broken: false,
        }
    }

    fn offline() -> Self {
        Self {
            broken: true,
            ..Self::new(Vec::new())
        }
    }

    fn calls(&self) -> usize {
        self.urls.lock().unwrap().len()
    }

    fn urls(&self) -> Vec<String> {
        self.urls.lock().unwrap().clone()
    }

    fn agents(&self) -> Vec<String> {
        self.agents.lock().unwrap().clone()
    }
}

impl GeocodeTransport for Fake {
    fn get(&self, url: &str, user_agent: &str) -> Result<HttpReply, String> {
        self.urls.lock().unwrap().push(url.to_string());
        self.agents.lock().unwrap().push(user_agent.to_string());
        if self.broken {
            return Err("dns error: name resolution failed".to_string());
        }
        self.replies
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| "the test queued no answer".to_string())
    }
}

fn ok(body: &str) -> HttpReply {
    HttpReply {
        status: 200,
        body: body.to_string(),
        retry_after: None,
    }
}

/// Two places in the shape `format=jsonv2` returns, with the fields narrowed.
fn places() -> String {
    r#"[
      {
        "place_id": 1001,
        "lat": "52.5162699",
        "lon": "13.3777034",
        "type": "attraction",
        "display_name": "Brandenburg Gate, Pariser Platz, Mitte, Berlin, Germany",
        "boundingbox": ["52.5157", "52.5169", "13.3769", "13.3785"]
      },
      {
        "place_id": 1002,
        "lat": "48.8584",
        "lon": "2.2945",
        "type": "tower",
        "display_name": "Eiffel Tower, Avenue Anatole France, Paris, France"
      }
    ]"#
    .to_string()
}

fn options() -> Options {
    Options {
        endpoint: "https://geo.example".to_string(),
        user_agent: "GeoPoint/test".to_string(),
        min_interval_ms: 0,
        ttl_secs: 3600,
    }
}

/// Move every cached answer into the past, so the TTL has something to expire.
fn age_cache(root: &Path, seconds: i64) {
    let conn = rusqlite::Connection::open(geocode::cache_path(root)).unwrap();
    conn.execute(
        "UPDATE geocode_cache SET fetched_at = fetched_at - ?1",
        [seconds],
    )
    .unwrap();
}

#[test]
fn a_search_asks_once_and_then_answers_from_the_cache() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::new(vec![ok(&places())]);
    let first = geocode::search(dir.path(), &options(), &fake, "Brandenburg Gate", 5).unwrap();
    assert_eq!(first.results.len(), 2);
    assert!(!first.cached);
    assert_eq!(
        first.results[0].display_name,
        "Brandenburg Gate, Pariser Platz, Mitte, Berlin, Germany"
    );

    // Different case and spacing is the same address: the key is normalised.
    let second = geocode::search(dir.path(), &options(), &fake, "brandenburg   GATE", 5).unwrap();
    assert!(second.cached, "the second answer comes from disk");
    assert_eq!(second.results, first.results);
    assert_eq!(fake.calls(), 1, "the provider was asked once");
}

#[test]
fn a_cached_answer_expires_after_its_window() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::new(vec![ok(&places()), ok(&places())]);
    let mut options = options();
    options.ttl_secs = 60;
    geocode::search(dir.path(), &options, &fake, "Berlin", 5).unwrap();
    age_cache(dir.path(), 120);
    let again = geocode::search(dir.path(), &options, &fake, "Berlin", 5).unwrap();
    assert!(!again.cached);
    assert_eq!(fake.calls(), 2);
}

#[test]
fn the_request_names_the_app_and_carries_the_query() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::new(vec![ok(&places())]);
    geocode::search(dir.path(), &options(), &fake, "1600 Pennsylvania Ave", 5).unwrap();
    let url = &fake.urls()[0];
    assert!(
        url.starts_with("https://geo.example/search?q=1600%20Pennsylvania%20Ave&format=jsonv2"),
        "unexpected request url: {url}"
    );
    assert!(url.contains("limit=5"), "{url}");
    assert!(
        url.contains("addressdetails=1"),
        "address details are needed for the label"
    );
    assert_eq!(
        fake.agents()[0],
        "GeoPoint/test",
        "the policy needs an identifying agent"
    );
}

#[test]
fn a_unicode_query_is_percent_encoded() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::new(vec![ok("[]")]);
    geocode::search(dir.path(), &options(), &fake, "Záhrada 日本", 3).unwrap();
    let url = &fake.urls()[0];
    assert!(url.contains("Z%C3%A1hrada%20%E6%97%A5%E6%9C%AC"), "{url}");
    // The raw text never travels in the URL.
    assert!(!url.contains('á'), "{url}");
}

#[test]
fn a_rate_limited_answer_says_when_to_try_again() {
    let dir = tempfile::tempdir().unwrap();
    let limited = HttpReply {
        status: 429,
        body: String::new(),
        retry_after: Some(7),
    };
    let fake = Fake::new(vec![limited.clone()]);
    match geocode::search(dir.path(), &options(), &fake, "Paris", 5) {
        Err(GeocodeError::Busy(seconds)) => assert_eq!(seconds, 7),
        other => panic!("expected Busy(7), got {other:?}"),
    }

    // Without the header the app still asks for a second rather than retrying
    // instantly, which is the policy's minimum.
    let fake = Fake::new(vec![HttpReply {
        status: 429,
        body: String::new(),
        retry_after: None,
    }]);
    match geocode::search(dir.path(), &options(), &fake, "Lyon", 5) {
        Err(GeocodeError::Busy(seconds)) => assert_eq!(seconds, 1),
        other => panic!("expected Busy(1), got {other:?}"),
    }
}

#[test]
fn a_refusal_names_the_status_and_is_not_cached() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::new(vec![
        HttpReply {
            status: 403,
            body: "blocked".to_string(),
            retry_after: None,
        },
        ok(&places()),
    ]);
    match geocode::search(dir.path(), &options(), &fake, "Berlin", 5) {
        Err(GeocodeError::Refused(403)) => {}
        other => panic!("expected Refused(403), got {other:?}"),
    }
    // A failure is not an answer: the next search asks again.
    let retried = geocode::search(dir.path(), &options(), &fake, "Berlin", 5).unwrap();
    assert!(!retried.cached);
    assert_eq!(fake.calls(), 2);
}

#[test]
fn a_transport_failure_reads_as_offline() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::offline();
    match geocode::search(dir.path(), &options(), &fake, "Paris", 5) {
        Err(GeocodeError::Offline(message)) => {
            assert!(
                message.contains("dns"),
                "the reason is carried through: {message}"
            );
        }
        other => panic!("expected Offline, got {other:?}"),
    }
    // The advice the user sees is coordinates, not a stack trace.
    let text = GeocodeError::Offline("x".into()).to_string();
    assert!(text.contains("coordinates"), "{text}");
}

#[test]
fn an_unreadable_answer_is_malformed() {
    let dir = tempfile::tempdir().unwrap();
    for body in ["not json at all", r#"{"error": "no search term"}"#] {
        let fake = Fake::new(vec![ok(body)]);
        match geocode::search(dir.path(), &options(), &fake, "Paris", 5) {
            Err(GeocodeError::Malformed(_)) => {}
            other => panic!("expected Malformed for {body}, got {other:?}"),
        }
    }
}

#[test]
fn places_without_usable_coordinates_are_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let body = r#"[
      {"lat": "48.85", "lon": "2.29", "type": "city", "display_name": "Paris, France"},
      {"lat": "not a number", "lon": "2.29", "display_name": "Broken"},
      {"lat": "999", "lon": "2.29", "display_name": "Out of the world"},
      {"lat": "10", "lon": "10"},
      {"lat": "10", "lon": "10", "display_name": "   "}
    ]"#;
    let fake = Fake::new(vec![ok(body)]);
    let found = geocode::search(dir.path(), &options(), &fake, "Paris", 5).unwrap();
    assert_eq!(found.results.len(), 1, "{:?}", found.results);
    assert_eq!(found.results[0].display_name, "Paris, France");
    assert_eq!(found.results[0].kind.as_deref(), Some("city"));
}

#[test]
fn a_bounding_box_is_reordered_west_south_east_north() {
    let found = geocode::parse_results(&places()).unwrap();
    assert_eq!(found[0].bbox, Some([13.3769, 52.5157, 13.3785, 52.5169]));
    assert_eq!(found[1].bbox, None, "a place without a box keeps none");
}

#[test]
fn the_limit_is_clamped_to_what_the_policy_allows() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::new(vec![ok("[]"), ok("[]")]);
    geocode::search(dir.path(), &options(), &fake, "one", 0).unwrap();
    geocode::search(dir.path(), &options(), &fake, "two", 500).unwrap();
    let urls = fake.urls();
    assert!(urls[0].contains("limit=1"), "{}", urls[0]);
    assert!(urls[1].contains("limit=10"), "{}", urls[1]);
}

#[test]
fn an_empty_query_never_reaches_the_provider() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::new(vec![ok("[]")]);
    for text in ["", "   ", " , , "] {
        match geocode::search(dir.path(), &options(), &fake, text, 5) {
            Err(GeocodeError::EmptyQuery) => {}
            other => panic!("expected EmptyQuery for {text:?}, got {other:?}"),
        }
    }
    assert_eq!(fake.calls(), 0);
}

#[test]
fn two_different_searches_are_never_inside_one_second() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::new(vec![ok("[]"), ok("[]")]);
    let mut options = options();
    options.min_interval_ms = 120;
    geocode::search(dir.path(), &options, &fake, "first", 5).unwrap();
    let started = Instant::now();
    geocode::search(dir.path(), &options, &fake, "second", 5).unwrap();
    assert!(
        started.elapsed() >= Duration::from_millis(100),
        "the second request waited {:?}",
        started.elapsed()
    );
}

#[test]
fn the_spacing_rule_is_a_pure_function() {
    // First ever request: no wait.
    assert_eq!(geocode::spacing_wait(None, 10_000, 1_000), 0);
    // A request 400 ms ago waits the remaining 600 ms.
    assert_eq!(geocode::spacing_wait(Some(9_600), 10_000, 1_000), 600);
    // A second apart is enough.
    assert_eq!(geocode::spacing_wait(Some(9_000), 10_000, 1_000), 0);
    // A clock that moved backwards is treated as "just asked", never as a
    // free request.
    assert_eq!(geocode::spacing_wait(Some(11_000), 10_000, 1_000), 1_000);
    // A provider that asks for no spacing is obeyed.
    assert_eq!(geocode::spacing_wait(Some(9_999), 10_000, 0), 0);
}

#[test]
fn a_damaged_cache_row_is_ignored_rather_than_fatal() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::new(vec![ok(&places()), ok(&places())]);
    geocode::search(dir.path(), &options(), &fake, "Berlin", 5).unwrap();
    let conn = rusqlite::Connection::open(geocode::cache_path(dir.path())).unwrap();
    conn.execute("UPDATE geocode_cache SET payload = 'not json'", [])
        .unwrap();
    let again = geocode::search(dir.path(), &options(), &fake, "Berlin", 5).unwrap();
    assert!(!again.cached);
    assert_eq!(fake.calls(), 2, "a damaged row is refetched");
}

#[test]
fn the_cache_is_keyed_by_provider() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::new(vec![ok(&places()), ok(&places())]);
    geocode::search(dir.path(), &options(), &fake, "Berlin", 5).unwrap();
    let mut other = options();
    other.endpoint = "https://nominatim.internal.example".to_string();
    let second = geocode::search(dir.path(), &other, &fake, "Berlin", 5).unwrap();
    assert!(!second.cached, "another provider's answer is not reused");
    assert_eq!(fake.calls(), 2);
}

#[test]
fn an_endpoint_needs_a_scheme() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::new(vec![ok("[]")]);
    let mut options = options();
    options.endpoint = "nominatim.example".to_string();
    match geocode::search(dir.path(), &options, &fake, "Berlin", 5) {
        Err(GeocodeError::BadEndpoint) => {}
        other => panic!("expected BadEndpoint, got {other:?}"),
    }
    assert_eq!(fake.calls(), 0);
}

#[test]
fn the_attribution_is_the_one_the_results_must_show() {
    assert!(geocode::ATTRIBUTION.contains("OpenStreetMap"));
    assert!(geocode::ATTRIBUTION.contains("ODbL"));
    assert!(geocode::user_agent().starts_with("GeoPoint/"));
    assert_eq!(
        geocode::Options::with_endpoint(None).endpoint,
        geocode::DEFAULT_ENDPOINT
    );
    assert_eq!(
        geocode::Options::with_endpoint(Some(" https://my.example/ ")).endpoint,
        "https://my.example/"
    );
}
