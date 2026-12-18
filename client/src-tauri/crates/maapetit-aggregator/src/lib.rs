//! Desktop-only public GET queries and persistent caching.


use chrono::{DateTime, NaiveDateTime, Utc};
use futures_util::future::{BoxFuture, FutureExt, Shared};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    io::Read,
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::sync::{Mutex, Semaphore};

const ORIGIN: &str = "https://xbgd.sanha2333.cn";
const CAPACITY: usize = 120;
const CATALOG_CAPACITY: usize = 32;
const COOLDOWN: i64 = 8_000;
const MAX_BYTES: usize = 16 * 1024 * 1024;
const SNAPSHOT_BYTES: usize = 1536 * 1024;
const SNAPSHOT_ENTRIES: usize = 32;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AggregatorEndpoint {
    #[default]
    ShopItems,
    ShopHot,
    ShopItemCatalog,
    VegetablePreset,
    VegetablePrices,
    VegetableExport,
    FeaturedFlowers,
    ConsignmentItems,
    WantedItems,
    WantedOffers,
    MyPosts,
}
impl AggregatorEndpoint {
    fn name(self) -> &'static str {
        match self {
            Self::ShopItems => "shop_items",
            Self::ShopHot => "shop_hot",
            Self::ShopItemCatalog => "shop_item_catalog",
            Self::VegetablePreset => "vegetable_preset",
            Self::VegetablePrices => "vegetable_prices",
            Self::VegetableExport => "vegetable_export",
            Self::FeaturedFlowers => "featured_flowers",
            Self::ConsignmentItems => "consignment_items",
            Self::WantedItems => "wanted_items",
            Self::WantedOffers => "wanted_offers",
            Self::MyPosts => "my_posts",
        }
    }
    fn path(self) -> &'static str {
        match self {
            Self::ShopItems => "/api/shop/shop/items",
            Self::ShopHot => "/api/shop/shop/items/hot",
            Self::ShopItemCatalog => "/api/shop/item-catalog/search",
            Self::VegetablePreset => "/api/admin/vegetable-preset/public",
            Self::VegetablePrices => "/api/tickets",
            Self::VegetableExport => "/api/tickets/vegetable-prices/export",
            Self::FeaturedFlowers => "/api/featured-flowers",
            Self::ConsignmentItems => "/api/shop/consignment/items",
            Self::WantedItems => "/api/shop/wanted/items",
            Self::WantedOffers => "/api/shop/wanted/items",
            Self::MyPosts => "/api/my-posts",
        }
    }
    fn parse(s: &str) -> Result<Self, AggregatorError> {
        serde_json::from_value(json!(s)).map_err(|_| AggregatorError::invalid("Unknown endpoint"))
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AggregatorFetchRequest {
    pub endpoint: AggregatorEndpoint,
    pub page: Option<i64>,
    pub limit: Option<i64>,
    pub search: Option<String>,
    pub crop: Option<String>,
    pub flower: Option<String>,
    pub sort: Option<String>,
    pub order: Option<String>,
    pub habitat: Option<bool>,
    pub cursor: Option<String>,
    pub days: Option<i64>,
    pub force_refresh: Option<bool>,
    pub id: Option<String>,
    pub owner_token: Option<String>,
    /// Only for `my_posts`: owner tokens this device holds, grouped like the site expects.
    pub owner_tokens: Option<AggregatorOwnerTokens>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AggregatorOwnerTokens {
    #[serde(default)]
    pub tickets: Vec<String>,
    #[serde(default)]
    pub shop: Vec<String>,
    #[serde(default)]
    pub wanted: Vec<String>,
    #[serde(default)]
    pub consignment: Vec<String>,
    #[serde(default)]
    pub featured_flowers: Vec<String>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AggregatorFetchResponse {
    pub endpoint: AggregatorEndpoint,
    pub cache_key: String,
    pub source: String,
    pub stale: bool,
    pub degraded_reason: Option<String>,
    pub fetched_at: i64,
    pub expires_at: i64,
    pub cooldown_until: i64,
    pub etag: Option<String>,
    pub upstream_status: Option<u16>,
    pub window_key: String,
    pub data: Value,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AggregatorCacheStatus {
    memory_entries: usize,
    disk_entries: usize,
    in_flight_requests: usize,
    backoff_until: Option<i64>,
    total_upstream_requests: u64,
    total_cache_hits: u64,
    total_not_modified_hits: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AggregatorError {
    pub code: String,
    pub message: String,
    pub retry_after_ms: i64,
    #[serde(skip)]
    pub status: u16,
}
impl AggregatorError {
    fn invalid(message: &str) -> Self {
        Self {
            code: "INVALID_REQUEST".into(),
            message: message.into(),
            retry_after_ms: 0,
            status: 400,
        }
    }
    fn upstream(status: u16, retry: i64) -> Self {
        Self {
            code: if status == 429 {
                "RATE_LIMITED"
            } else {
                "UPSTREAM_UNAVAILABLE"
            }
            .into(),
            message: format!("Aggregator upstream unavailable ({status})"),
            retry_after_ms: retry,
            status: if status == 429 { 429 } else { 502 },
        }
    }
}

struct Normalized {
    endpoint: AggregatorEndpoint,
    query: BTreeMap<String, String>,
    key: String,
    page: usize,
    limit: usize,
    habitat: bool,
    search: String,
    ttl: i64,
}
fn bounded_text(s: &Option<String>, max: usize) -> String {
    s.as_deref()
        .unwrap_or("")
        .trim()
        .chars()
        .take(max)
        .collect()
}
fn normalize(r: &AggregatorFetchRequest) -> Result<Normalized, AggregatorError> {
    let e = r.endpoint;
    let page = r.page.unwrap_or(1).clamp(1, 1000) as usize;
    let limit = r
        .limit
        .unwrap_or(match e {
            AggregatorEndpoint::ShopHot => 10,
            AggregatorEndpoint::ShopItemCatalog => 8,
            AggregatorEndpoint::VegetablePrices | AggregatorEndpoint::FeaturedFlowers => 30,
            _ => 24,
        })
        .clamp(
            1,
            if matches!(
                e,
                AggregatorEndpoint::ShopHot | AggregatorEndpoint::ShopItemCatalog
            ) {
                20
            } else {
                50
            },
        ) as usize;
    let habitat = e == AggregatorEndpoint::ShopItems && r.habitat == Some(true);
    let search = bounded_text(&r.search, 64).to_lowercase();
    let mut q = BTreeMap::new();
    if !matches!(
        e,
        AggregatorEndpoint::VegetablePreset
            | AggregatorEndpoint::ShopHot
            | AggregatorEndpoint::ShopItemCatalog
            | AggregatorEndpoint::VegetableExport
            | AggregatorEndpoint::WantedOffers
            | AggregatorEndpoint::MyPosts
    ) {
        q.insert(
            "page".into(),
            if habitat {
                "1".into()
            } else {
                page.to_string()
            },
        );
        q.insert(
            "limit".into(),
            if habitat {
                "50".into()
            } else {
                limit.to_string()
            },
        );
    }
    let mut text = |name: &str, v: &Option<String>, max| {
        let s = bounded_text(v, max);
        if !s.is_empty() {
            q.insert(name.into(), s);
        }
    };
    match e {
        AggregatorEndpoint::ShopItems if !habitat => text("search", &r.search, 64),
        AggregatorEndpoint::ShopItemCatalog => {
            let keyword = bounded_text(&r.search, 64);
            if keyword.is_empty() {
                return Err(AggregatorError::invalid("Search keyword required"));
            }
            q.insert("q".into(), keyword);
            q.insert("limit".into(), limit.to_string());
        }
        AggregatorEndpoint::WantedItems => {
            text("search", &r.search, 64)
        }
        AggregatorEndpoint::ConsignmentItems => {
            text("search", &r.search, 64);
            text("cursor", &r.cursor, 128);
        }
        AggregatorEndpoint::FeaturedFlowers => text("flower", &r.flower, 32),
        AggregatorEndpoint::VegetablePrices => text("crop", &r.crop, 32),
        _ => {}
    }
    if habitat {
        q.insert("habitat".into(), "1".into());
    }
    if e == AggregatorEndpoint::ShopHot {
        q.insert("days".into(), r.days.unwrap_or(7).clamp(1, 30).to_string());
        q.insert("limit".into(), limit.to_string());
    }
    if e == AggregatorEndpoint::VegetablePrices {
        let sort = r.sort.as_deref().unwrap_or("price");
        let order = r.order.as_deref().unwrap_or("desc");
        if !["price", "created_at"].contains(&sort) || !["desc", "asc"].contains(&order) {
            return Err(AggregatorError::invalid("Invalid sort/order"));
        }
        q.insert("type".into(), "vegetable_price".into());
        q.insert("sort".into(), sort.into());
        q.insert("order".into(), order.into());
    }
    let ttl = match e {
        AggregatorEndpoint::VegetablePreset => 900_000,
        AggregatorEndpoint::ShopHot => 600_000,
        AggregatorEndpoint::ShopItemCatalog => 300_000,
        AggregatorEndpoint::FeaturedFlowers | AggregatorEndpoint::ConsignmentItems | AggregatorEndpoint::WantedItems => 180_000,
        AggregatorEndpoint::ShopItems if habitat => 300_000,
        AggregatorEndpoint::ShopItems => 120_000,
        AggregatorEndpoint::VegetablePrices => 90_000,
        AggregatorEndpoint::VegetableExport => 30_000,
        AggregatorEndpoint::WantedOffers | AggregatorEndpoint::MyPosts => 0,
    };
    let key = format!(
        "{}:{}",
        e.name(),
        serde_json::to_string(&q).map_err(|_| AggregatorError::invalid("Invalid query"))?
    );
    Ok(Normalized {
        endpoint: e,
        query: q,
        key,
        page,
        limit,
        habitat,
        search,
        ttl,
    })
}

fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}
fn window_key(e: AggregatorEndpoint, now: i64) -> String {
    let start = window_start_ms(e, now);
    if start == 0 {
        return String::new();
    }
    let local = DateTime::<Utc>::from_timestamp_millis(start + 8 * 3_600_000);
    local
        .map(|d| {
            if e == AggregatorEndpoint::ShopItems {
                d.format("%Y-%m-%d").to_string()
            } else {
                d.format("%Y-%m-%d#%H").to_string()
            }
        })
        .unwrap_or_default()
}
fn window_start_ms(e: AggregatorEndpoint, now: i64) -> i64 {
    let local = now + 8 * 3_600_000;
    let day = local.div_euclid(86_400_000) * 86_400_000;
    let hour = local.rem_euclid(86_400_000) / 3_600_000;
    let start = match e {
        AggregatorEndpoint::ShopItems => {
            day + 6 * 3_600_000 - if hour < 6 { 86_400_000 } else { 0 }
        }
        AggregatorEndpoint::VegetablePrices
        | AggregatorEndpoint::VegetablePreset
        | AggregatorEndpoint::VegetableExport => {
            if hour >= 20 {
                day + 20 * 3_600_000
            } else if hour >= 12 {
                day + 12 * 3_600_000
            } else {
                day - 86_400_000 + 20 * 3_600_000
            }
        }
        _ => return 0,
    };
    start - 8 * 3_600_000
}
fn window_error() -> AggregatorError {
    AggregatorError {
        code: "WINDOW_RESET".into(),
        message: "Current window has no synchronized data; refresh required".into(),
        retry_after_ms: 0,
        status: 503,
    }
}
fn item_timestamp(item: &Value) -> Option<i64> {
    ["published_at", "created_at"]
        .iter()
        .filter_map(|key| item.get(key).and_then(Value::as_str))
        .find_map(|s| {
            DateTime::parse_from_rfc3339(s)
                .ok()
                .map(|d| d.timestamp_millis())
                .or_else(|| {
                    ["%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S%.f"]
                        .iter()
                        .find_map(|fmt| {
                            NaiveDateTime::parse_from_str(s, fmt)
                                .ok()
                                .map(|d| d.and_utc().timestamp_millis() - 8 * 3_600_000)
                        })
                })
        })
}
fn filter_window_items(e: AggregatorEndpoint, data: &mut Value, now: i64) {
    if !matches!(
        e,
        AggregatorEndpoint::VegetablePrices | AggregatorEndpoint::ShopItems
    ) {
        return;
    }
    let start = window_start_ms(e, now);
    if let Some(items) = data.get_mut("items").and_then(Value::as_array_mut) {
        let before = items.len();
        items.retain(|v| item_timestamp(v).is_none_or(|t| t >= start));
        let removed = before - items.len();
        if removed > 0 {
            if let Some(p) = data.get_mut("pagination").and_then(Value::as_object_mut) {
                let total = p
                    .get("total")
                    .and_then(Value::as_u64)
                    .unwrap_or(before as u64)
                    .saturating_sub(removed as u64);
                p.insert("total".into(), json!(total));
                if let Some(limit) = p.get("limit").and_then(Value::as_u64).filter(|v| *v > 0) {
                    p.insert("totalPages".into(), json!(total.div_ceil(limit)));
                }
            }
        }
    }
}

fn export_text(body: &[u8]) -> Result<Value, AggregatorError> {
    match serde_json::from_slice::<Value>(body) {
        Ok(value) => {
            if value.get("success").and_then(Value::as_bool) == Some(false) {
                return Err(AggregatorError::upstream(502, 0));
            }
            value
                .pointer("/data/text")
                .or_else(|| value.get("text"))
                .or_else(|| value.get("data").filter(|v| v.is_string()))
                .and_then(Value::as_str)
                .map(|s| json!({"text":s}))
                .ok_or_else(|| AggregatorError::upstream(502, 0))
        }
        Err(_) => Ok(json!({"text":String::from_utf8_lossy(body)})),
    }
}

fn sanitize(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|k, _| {
                let k = k.to_ascii_lowercase();
                k != "ownertoken" && !k.ends_with("_token") && !k.ends_with("token")
            });
            if let Some(p) = map.get_mut("pagination").and_then(Value::as_object_mut) {
                let total = p
                    .get("total")
                    .and_then(|v| {
                        v.as_f64()
                            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                    })
                    .filter(|n| n.is_finite() && *n >= 0.0)
                    .unwrap_or(0.0);
                p.insert(
                    "total".into(),
                    json!(total.min(9_007_199_254_740_991.0) as u64),
                );
            }
            for v in map.values_mut() {
                sanitize(v);
            }
        }
        Value::Array(a) => {
            for v in a {
                sanitize(v);
            }
        }
        _ => {}
    }
}
fn normalize_body(e: AggregatorEndpoint, mut body: Value) -> Result<Value, AggregatorError> {
    if body.get("success").and_then(Value::as_bool) == Some(false) {
        return Err(AggregatorError::upstream(502, 15_000));
    }
    sanitize(&mut body);
    if e == AggregatorEndpoint::VegetablePreset {
        let crops = body
            .get("data")
            .filter(|v| v.is_array())
            .cloned()
            .or_else(|| body.pointer("/data/crops").cloned())
            .unwrap_or_else(|| json!([]));
        return Ok(
            json!({"crops":crops,"locked":body.get("locked").or_else(||body.pointer("/data/locked")).and_then(Value::as_bool).unwrap_or(false)}),
        );
    }
    let mut data = body.get("data").cloned().unwrap_or(body);
    if e == AggregatorEndpoint::VegetablePrices {
        if let Some(m) = data.as_object_mut() {
            if !m.contains_key("items") {
                if let Some(t) = m.get("tickets").cloned() {
                    m.insert("items".into(), t);
                }
            }
            m.remove("tickets");
        }
    }
    Ok(data)
}
fn present(mut response: AggregatorFetchResponse, n: &Normalized) -> AggregatorFetchResponse {
    if n.habitat {
        if let Some(items) = response.data.get("items").and_then(Value::as_array) {
            let items: Vec<_> = items.iter().filter(|item| n.search.is_empty() || ["item_name", "author_name", "star_code", "author_uid", "catalog_category", "notes"].iter().any(|key| item.get(key).and_then(Value::as_str).is_some_and(|s| s.to_lowercase().contains(&n.search)))).collect();
            let total = items.len();
            let start = (n.page - 1) * n.limit;
            let slice: Vec<_> = items.into_iter().skip(start).take(n.limit).cloned().collect();
            response.data["items"] = json!(slice);
            response.data["pagination"] = json!({"page":n.page,"limit":n.limit,"total":total,"totalPages":total.div_ceil(n.limit)});
        }
    }
    response
}

#[derive(Clone, Deserialize, Serialize)]
struct CacheEntry {
    response: AggregatorFetchResponse,
    #[serde(skip)]
    disk: bool,
}
type Flight = Shared<BoxFuture<'static, Result<AggregatorFetchResponse, AggregatorError>>>;
#[derive(Default)]
struct Inner {
    entries: HashMap<String, CacheEntry>,
    lru: VecDeque<String>,
    flights: HashMap<String, (u64, Flight)>,
    sequence: u64,
    generation: u64,
    endpoint_generations: HashMap<&'static str, u64>,
    windows: HashMap<&'static str, String>,
    failures: u32,
    backoff_until: i64,
    backoff_status: u16,
    total_upstream_requests: u64,
    total_cache_hits: u64,
    total_not_modified_hits: u64,
    disk_entries: usize,
    dirty: bool,
    persist_scheduled: bool,
    #[cfg(test)]
    disk_writes: usize,
}
fn purge_windows(inner: &mut Inner, now: i64) -> bool {
    let mut dirty = false;
    for endpoint in [
        AggregatorEndpoint::ShopItems,
        AggregatorEndpoint::VegetablePrices,
        AggregatorEndpoint::VegetablePreset,
        AggregatorEndpoint::VegetableExport,
    ] {
        let current = window_key(endpoint, now);
        if inner
            .windows
            .get(endpoint.name())
            .is_some_and(|previous| previous != &current)
        {
            *inner
                .endpoint_generations
                .entry(endpoint.name())
                .or_default() += 1;
            inner
                .flights
                .retain(|k, _| !k.starts_with(&format!("{}:", endpoint.name())));
        }
        inner.windows.insert(endpoint.name(), current.clone());
        inner.entries.retain(|_, entry| {
            let keep = entry.response.endpoint != endpoint || entry.response.window_key == current;
            dirty |= !keep;
            keep
        });
    }
    // Token-scoped reads must never survive a snapshot, even if a file was hand-edited.
    inner.entries.retain(|_, entry| {
        let keep = !matches!(
            entry.response.endpoint,
            AggregatorEndpoint::WantedOffers | AggregatorEndpoint::MyPosts
        );
        dirty |= !keep;
        keep
    });
    inner.lru.retain(|k| inner.entries.contains_key(k));
    dirty
}
fn persistable(entry: &CacheEntry) -> bool {
    if matches!(
        entry.response.endpoint,
        AggregatorEndpoint::WantedOffers
            | AggregatorEndpoint::MyPosts
            | AggregatorEndpoint::ShopItemCatalog
    ) {
        return false;
    }
    let Some((_, query)) = entry.response.cache_key.split_once(':') else { return false; };
    let Ok(query) = serde_json::from_str::<BTreeMap<String, String>>(query) else { return false; };
    !query.contains_key("search") && !query.contains_key("cursor")
        && query.get("page").is_none_or(|p| p.parse::<usize>().is_ok_and(|p| p <= 2))
}
fn snapshot_candidates(inner: &Inner) -> Vec<CacheEntry> {
    inner.lru.iter().rev().filter_map(|k| inner.entries.get(k)).filter(|e| persistable(e)).take(SNAPSHOT_ENTRIES).cloned().collect()
}
fn read_file_bounded(path: &std::path::Path, max: usize) -> std::io::Result<Vec<u8>> {
    let file = std::fs::File::open(path)?;
    if file.metadata()?.len() > max as u64 { return Err(std::io::Error::other("Cache file too large")); }
    let mut bytes = Vec::new(); file.take(max as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > max { return Err(std::io::Error::other("Cache file too large")); }
    Ok(bytes)
}
fn atomic_write(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    static TEMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let parent = path.parent().ok_or_else(|| std::io::Error::other("Missing cache directory"))?;
    std::fs::create_dir_all(parent)?;
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let temp = path.with_extension(format!("{}.{}.tmp", std::process::id(), seq));
    let result = std::fs::write(&temp, bytes).and_then(|_| std::fs::rename(&temp, path));
    if result.is_err() { let _ = std::fs::remove_file(temp); }
    result
}
fn write_snapshot(dir: &std::path::Path, entries: Vec<CacheEntry>) -> std::io::Result<usize> {
    // Serialize only off the async/cache-lock path and never exceed the byte cap.
    let mut output = vec![b'[']; let mut count = 0;
    for entry in entries.into_iter().take(SNAPSHOT_ENTRIES).rev() {
        let bytes = serde_json::to_vec(&entry)?;
        if output.len() + bytes.len() + usize::from(count > 0) + 1 > SNAPSHOT_BYTES { continue; }
        if count > 0 { output.push(b','); } output.extend(bytes); count += 1;
    }
    output.push(b']'); atomic_write(&dir.join("snapshot.json"), &output)?; Ok(count)
}
async fn flush_snapshot(inner: Arc<Mutex<Inner>>, writer: Arc<Mutex<()>>, directory: PathBuf) {
    let _writer = writer.lock().await;
    let candidates = {
        let mut i = inner.lock().await;
        if !i.dirty { return; }
        i.dirty = false; snapshot_candidates(&i)
    };
    match tokio::task::spawn_blocking(move || write_snapshot(&directory, candidates)).await {
        Ok(Ok(count)) => {
            let mut i = inner.lock().await; i.disk_entries = count;
            #[cfg(test)] { i.disk_writes += 1; }
        }
        _ => { inner.lock().await.dirty = true; log::warn!("Aggregator cache snapshot unavailable; using memory cache"); }
    }
}
pub struct AggregatorState {
    client: reqwest::Client,
    directory: Option<PathBuf>,
    inner: Arc<Mutex<Inner>>,
    snapshot_writer: Arc<Mutex<()>>,
    upstream_semaphore: Semaphore,
    active: AtomicUsize,
    #[cfg(test)]
    origin: String,
    #[cfg(test)]
    clock: std::sync::atomic::AtomicI64,
}
impl AggregatorState {
    pub fn new(directory: Option<PathBuf>) -> Result<Self, String> {
        let client = reqwest::Client::builder()
            .no_proxy().https_only(true).redirect(reqwest::redirect::Policy::none())
            .pool_max_idle_per_host(2)
            .pool_idle_timeout(Duration::from_secs(30))
            .no_gzip()
            .timeout(Duration::from_secs(20))
            .connect_timeout(Duration::from_secs(8))
            .build()
            .map_err(|e| e.to_string())?;
        let mut inner = Inner::default();
        let mut dirty = false;
        if let Some(dir) = &directory {
            // Bounded, sanitized snapshots are cache only; corrupt files are ignored.
            if let Ok(bytes) = read_file_bounded(&dir.join("snapshot.json"), SNAPSHOT_BYTES) {
                if let Ok(entries) = serde_json::from_slice::<Vec<CacheEntry>>(&bytes) {
                    inner.disk_entries = entries.len();
                    dirty |= entries.len() > SNAPSHOT_ENTRIES;
                    for mut entry in entries.into_iter().rev().take(SNAPSHOT_ENTRIES).rev() {
                        if !persistable(&entry) { dirty = true; continue; }
                        let previous = entry.response.data.clone();
                        sanitize(&mut entry.response.data);
                        dirty |= previous != entry.response.data;
                        if window_start_ms(entry.response.endpoint, now_ms()) == 0
                            && !entry.response.window_key.is_empty()
                        {
                            entry.response.window_key.clear();
                            dirty = true;
                        }
                        entry.disk = true;
                        let key = entry.response.cache_key.clone();
                        inner.lru.retain(|k| k != &key);
                        inner.lru.push_back(key.clone());
                        inner.entries.insert(key, entry);
                    }
                }
            }
        }
        dirty |= purge_windows(&mut inner, now_ms());
        // Startup is the only synchronous disk phase; no cache mutex exists yet.
        if dirty {
            if let Some(dir) = &directory {
                if let Ok(count) = write_snapshot(dir, snapshot_candidates(&inner)) { inner.disk_entries = count; }
            }
        }
        let state = Self {
            client,
            directory,
            inner: Arc::new(Mutex::new(inner)),
            snapshot_writer: Arc::new(Mutex::new(())),
            upstream_semaphore: Semaphore::new(2),
            active: AtomicUsize::new(0),
            #[cfg(test)]
            origin: ORIGIN.into(),
            #[cfg(test)]
            clock: std::sync::atomic::AtomicI64::new(0),
        };
        Ok(state)
    }
    fn now(&self) -> i64 {
        #[cfg(test)]
        {
            let n = self.clock.load(Ordering::Relaxed);
            if n != 0 {
                return n;
            }
        }
        now_ms()
    }
    fn origin(&self) -> &str {
        #[cfg(test)]
        {
            &self.origin
        }
        #[cfg(not(test))]
        {
            ORIGIN
        }
    }
    fn persist(&self, inner: &mut Inner) {
        let Some(directory) = self.directory.clone() else { return; };
        inner.dirty = true;
        if inner.persist_scheduled { return; }
        inner.persist_scheduled = true;
        let cache = self.inner.clone(); let writer = self.snapshot_writer.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(5)).await;
            cache.lock().await.persist_scheduled = false;
            flush_snapshot(cache, writer, directory).await;
        });
    }
    async fn persist_now(&self) {
        if let Some(directory) = self.directory.clone() {
            flush_snapshot(self.inner.clone(), self.snapshot_writer.clone(), directory).await;
        }
    }
    pub async fn status(&self) -> AggregatorCacheStatus {
        let mut i = self.inner.lock().await;
        if purge_windows(&mut i, self.now()) {
            i.dirty = true; drop(i); self.persist_now().await; i = self.inner.lock().await;
        }
        AggregatorCacheStatus {
            memory_entries: i.entries.len(), disk_entries: i.disk_entries,
            in_flight_requests: self.active.load(Ordering::Relaxed),
            backoff_until: (i.backoff_until > self.now()).then_some(i.backoff_until),
            total_upstream_requests: i.total_upstream_requests,
            total_cache_hits: i.total_cache_hits, total_not_modified_hits: i.total_not_modified_hits,
        }
    }
    pub async fn clear(&self, endpoint: Option<String>) -> Result<AggregatorCacheStatus, AggregatorError> {
        let endpoints = endpoint.as_deref().map(AggregatorEndpoint::parse).transpose()?;
        self.clear_endpoints(&endpoints.into_iter().collect::<Vec<_>>()).await;
        Ok(self.status().await)
    }
    async fn clear_endpoints(&self, endpoints: &[AggregatorEndpoint]) {
        let mut i = self.inner.lock().await;
        if endpoints.is_empty() { i.generation += 1; i.entries.clear(); i.flights.clear(); }
        else {
            for endpoint in endpoints { *i.endpoint_generations.entry(endpoint.name()).or_default() += 1; }
            i.entries.retain(|_, v| !endpoints.contains(&v.response.endpoint));
            i.flights.retain(|k, _| !endpoints.iter().any(|e| k.starts_with(&format!("{}:", e.name()))));
        }
        let keys: std::collections::HashSet<_> = i.entries.keys().cloned().collect();
        i.lru.retain(|k| keys.contains(k)); i.dirty = true; drop(i);
        self.persist_now().await;
    }
    pub async fn fetch(
        self: &Arc<Self>,
        request: AggregatorFetchRequest,
    ) -> Result<AggregatorFetchResponse, AggregatorError> {
        if matches!(request.endpoint, AggregatorEndpoint::MyPosts | AggregatorEndpoint::WantedOffers)
            || request.owner_token.is_some() || request.owner_tokens.is_some() {
            return Err(AggregatorError::invalid("仅支持公开查询"));
        }
        let n = normalize(&request)?;
        let now = self.now();
        let mut i = self.inner.lock().await;
        if purge_windows(&mut i, now) {
            i.dirty = true; drop(i); self.persist_now().await; i = self.inner.lock().await;
        }
        let cached = i.entries.get(&n.key).cloned();
        if i.backoff_until > now {
            i.total_cache_hits += u64::from(cached.is_some());
            return fallback(
                cached,
                AggregatorError::upstream(i.backoff_status, i.backoff_until - now),
            )
            .map(|r| present(r, &n));
        }
        if let Some(ref c) = cached {
            if (request.force_refresh != Some(true) && now < c.response.expires_at)
                || now < c.response.cooldown_until
            {
                i.total_cache_hits += 1;
                i.lru.retain(|k| k != &n.key);
                i.lru.push_back(n.key.clone());
                let mut r = c.response.clone();
                r.source = if c.disk { "disk_cache" } else { "memory_cache" }.into();
                r.stale = now >= r.expires_at;
                return Ok(present(r, &n));
            }
        }
        let flight = if let Some((_, f)) = i.flights.get(&n.key) {
            f.clone()
        } else {
            i.sequence += 1;
            let id = i.sequence;
            let generation = (
                i.generation,
                i.endpoint_generations
                    .get(n.endpoint.name())
                    .copied()
                    .unwrap_or(0),
            );
            let host = self.clone();
            let req = request.clone();
            let key = n.key.clone();
            let (sender, receiver) = tokio::sync::oneshot::channel();
            // The host finishes even if every IPC/HTTP caller disconnects. The stored
            // receiver does not own an Arc back to the host, so cancellation cannot
            // leave a reference cycle or a permanently counted in-flight request.
            tokio::spawn(async move {
                let result = host.perform(req, cached, generation).await;
                let mut inner = host.inner.lock().await;
                if inner
                    .flights
                    .get(&key)
                    .is_some_and(|(current, _)| *current == id)
                {
                    inner.flights.remove(&key);
                }
                let _ = sender.send(result);
            });
            let flight = async move {
                receiver
                    .await
                    .unwrap_or_else(|_| Err(AggregatorError::upstream(503, 15_000)))
            }
            .boxed()
            .shared();
            i.flights.insert(n.key.clone(), (id, flight.clone()));
            flight
        };
        drop(i);
        let result = flight.await;
        result.and_then(|r| {
            if r.window_key == window_key(n.endpoint, self.now()) {
                Ok(present(r, &n))
            } else {
                Err(window_error())
            }
        })
    }
    async fn perform(
        &self,
        request: AggregatorFetchRequest,
        cached: Option<CacheEntry>,
        generation: (u64, u64),
    ) -> Result<AggregatorFetchResponse, AggregatorError> {
        if matches!(request.endpoint, AggregatorEndpoint::MyPosts | AggregatorEndpoint::WantedOffers)
            || request.owner_token.is_some() || request.owner_tokens.is_some() {
            return Err(AggregatorError::invalid("仅支持公开查询"));
        }
        let n = normalize(&request)?;
        let requested_window = window_key(n.endpoint, self.now());
        let cached = cached.filter(|c| c.response.window_key == requested_window);
        let _permit = self.upstream_semaphore.acquire().await.map_err(|_| AggregatorError::upstream(503, 0))?;
        self.active.fetch_add(1, Ordering::Relaxed);
        {
            self.inner.lock().await.total_upstream_requests += 1;
        }
        let mut req = self
            .client
            .get(format!("{}{}", self.origin(), n.endpoint.path()))
            .header(reqwest::header::ACCEPT_ENCODING, "gzip")
            .query(&n.query);
        // ETag is valid only for the same normalized query AND reset window.
        if let Some(etag) = cached.as_ref().and_then(|c| c.response.etag.as_ref()) {
            req = req.header(reqwest::header::IF_NONE_MATCH, etag);
        }
        let result = self.read_response(req, cached.as_ref(), &n).await;
        self.active.fetch_sub(1, Ordering::Relaxed);
        let mut i = self.inner.lock().await;
        if requested_window != window_key(n.endpoint, self.now()) {
            return Err(window_error());
        }
        let cached = cached.filter(|c| c.response.window_key == requested_window);
        match result {
            Ok(r) => {
                i.failures = 0;
                i.backoff_until = 0;
                if r.source == "network_304" {
                    i.total_not_modified_hits += 1;
                }
                if (
                    i.generation,
                    i.endpoint_generations
                        .get(n.endpoint.name())
                        .copied()
                        .unwrap_or(0),
                ) == generation
                {
                    let entry = CacheEntry {
                        response: r.clone(),
                        disk: false,
                    };
                    let should_persist = r.source != "network_304" && persistable(&entry);
                    i.lru.retain(|k| k != &n.key);
                    i.lru.push_back(n.key.clone());
                    i.entries.insert(n.key.clone(), entry);
                    if n.endpoint == AggregatorEndpoint::ShopItemCatalog {
                        let catalog_count = i
                            .entries
                            .values()
                            .filter(|e| e.response.endpoint == AggregatorEndpoint::ShopItemCatalog)
                            .count();
                        let mut excess = catalog_count.saturating_sub(CATALOG_CAPACITY);
                        while excess > 0 {
                            let Some(pos) = i.lru.iter().position(|k| {
                                i.entries.get(k).is_some_and(|e| {
                                    e.response.endpoint == AggregatorEndpoint::ShopItemCatalog
                                })
                            }) else {
                                break;
                            };
                            if let Some(k) = i.lru.remove(pos) {
                                i.entries.remove(&k);
                            }
                            excess -= 1;
                        }
                    }
                    while i.entries.len() > CAPACITY {
                        if let Some(k) = i.lru.pop_front() {
                            i.entries.remove(&k);
                        }
                    }
                    if should_persist {
                        self.persist(&mut i);
                    }
                }
                Ok(r)
            }
            Err(mut e) => {
                if e.status == 429
                    || (e.status >= 500 && n.endpoint != AggregatorEndpoint::ShopItemCatalog)
                {
                    let delay = e
                        .retry_after_ms
                        .max(15_000_i64 * (1_i64 << i.failures.min(3)));
                    i.failures = (i.failures + 1).min(4);
                    i.backoff_until = self.now().saturating_add(delay);
                    i.backoff_status = e.status;
                    e.retry_after_ms = delay;
                }
                fallback(cached, e)
            }
        }
    }
    async fn read_response(
        &self,
        req: reqwest::RequestBuilder,
        cached: Option<&CacheEntry>,
        n: &Normalized,
    ) -> Result<AggregatorFetchResponse, AggregatorError> {
        let resp = req
            .send()
            .await
            .map_err(|_| AggregatorError::upstream(503, 0))?;
        let status = resp.status().as_u16();
        let now = self.now();
        let etag = resp
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        if status == 304 {
            let mut r = cached
                .ok_or_else(|| AggregatorError::upstream(502, 0))?
                .response
                .clone();
            r.source = "network_304".into();
            r.stale = false;
            r.degraded_reason = None;
            r.upstream_status = Some(304);
            r.fetched_at = now;
            r.expires_at = now + n.ttl;
            r.cooldown_until = now + COOLDOWN;
            r.window_key = window_key(n.endpoint, now);
            if etag.is_some() {
                r.etag = etag;
            }
            return Ok(r);
        }
        if !resp.status().is_success() {
            let retry = resp
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .map(|s| retry_after(s, now))
                .unwrap_or(0);
            return Err(AggregatorError::upstream(status, retry));
        }
        // Bound body size, including chunked responses, before JSON parsing.
        let body = read_bounded_body(resp).await?;
        let mut data = if n.endpoint == AggregatorEndpoint::VegetableExport {
            export_text(&body)?
        } else {
            normalize_body(
                n.endpoint,
                serde_json::from_slice(&body).map_err(|_| AggregatorError::upstream(502, 0))?,
            )?
        };
        filter_window_items(n.endpoint, &mut data, now);
        Ok(AggregatorFetchResponse {
            endpoint: n.endpoint,
            cache_key: n.key.clone(),
            source: "network_fresh".into(),
            stale: false,
            degraded_reason: None,
            fetched_at: now,
            expires_at: now + n.ttl,
            cooldown_until: now + COOLDOWN,
            etag,
            upstream_status: Some(status),
            window_key: window_key(n.endpoint, now),
            data,
        })
    }
}
fn decode_gzip(bytes: &[u8], max: usize) -> Result<Vec<u8>, AggregatorError> {
    let decoder = flate2::read::GzDecoder::new(bytes);
    let mut body = Vec::new();
    decoder.take(max as u64 + 1).read_to_end(&mut body).map_err(|_| AggregatorError::upstream(502, 0))?;
    if body.len() > max { return Err(AggregatorError::upstream(502, 0)); }
    Ok(body)
}
async fn read_bounded_body(response: reqwest::Response) -> Result<Vec<u8>, AggregatorError> {
    read_limited_body(response, MAX_BYTES).await
}
async fn read_limited_body(mut response: reqwest::Response, max: usize) -> Result<Vec<u8>, AggregatorError> {
    let gzip = response.headers().get(reqwest::header::CONTENT_ENCODING).and_then(|s| s.to_str().ok()).is_some_and(|s| s.eq_ignore_ascii_case("gzip"));
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| AggregatorError::upstream(503, 0))? {
        if body.len() + chunk.len() > max { return Err(AggregatorError::upstream(502, 0)); }
        body.extend_from_slice(&chunk);
    }
    if gzip { tokio::task::spawn_blocking(move || decode_gzip(&body, max)).await.map_err(|_| AggregatorError::upstream(502, 0))? } else { Ok(body) }
}
fn retry_after(s: &str, now: i64) -> i64 {
    s.parse::<i64>()
        .ok()
        .map(|n| n.saturating_mul(1000).max(0))
        .or_else(|| {
            DateTime::parse_from_rfc2822(s)
                .ok()
                .map(|d| (d.timestamp_millis() - now).max(0))
        })
        .unwrap_or(0)
}
fn fallback(
    cached: Option<CacheEntry>,
    e: AggregatorError,
) -> Result<AggregatorFetchResponse, AggregatorError> {
    if let Some(c) = cached {
        let mut r = c.response;
        r.source = "stale_fallback".into();
        r.stale = true;
        r.degraded_reason = Some(e.message);
        r.upstream_status = Some(e.status);
        Ok(r)
    } else {
        Err(e)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn private_queries_are_rejected_before_network_access() {
        let state = Arc::new(AggregatorState::new(None).unwrap());
        for request in [
            AggregatorFetchRequest { endpoint: AggregatorEndpoint::MyPosts, ..Default::default() },
            AggregatorFetchRequest { endpoint: AggregatorEndpoint::WantedOffers, ..Default::default() },
            AggregatorFetchRequest { owner_token: Some("sensitive".into()), ..Default::default() },
        ] {
            assert_eq!(state.fetch(request).await.unwrap_err().code,"INVALID_REQUEST");
        }
    }
}
