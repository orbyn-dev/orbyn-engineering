//! Usage from each engine's own local session history. Only timestamps, models
//! and token counts leave a file, and only history files are opened: no credential
//! file is ever read. Files are large, so they are streamed and unchanged ones
//! are served from memory. Claude and Codex write one log per conversation; Muse
//! writes a `session.jsonl` per session, including its subagents.

mod limits;
#[cfg(test)]
#[path = "usage/limits_tests.rs"]
pub(crate) mod limits_tests;
mod profile;

use profile::{display_path, history_home};
pub(crate) use profile::{history_root, pi_history_root};

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::atomic::AtomicU32;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use orbyn_contracts::{
    DailyUsage, EngineLimits, EngineScanProgress, EngineUsage, LimitWindow, ModelPrice, ModelUsage,
    PooledWindow, ServerSettings, TierUsage, TokenCosts, UsageReport, UsageScanProgress,
};
use serde_json::Value;

use crate::error::{CoreError, Result};
use crate::util::{new_id, now, parse_time, write_private};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

impl Tokens {
    fn add(&mut self, other: Tokens) {
        self.input += other.input;
        self.output += other.output;
        self.cache_read += other.cache_read;
        self.cache_write += other.cache_write;
    }

    fn total(self) -> u64 {
        self.input + self.output + self.cache_read + self.cache_write
    }
}

/// `(day, model, tier) -> tokens` for one file.
type FileTotals = BTreeMap<(String, String, String), Tokens>;

pub const STANDARD_TIER: &str = "standard";

/// The engine whose spend is billed to its account instead of written to a local history.
pub(crate) const CURSOR: &str = "cursor";

/// The tiers history names. Anything else is counted as `other`, never dropped.
fn tier_of(name: Option<&str>) -> String {
    match name.map(str::trim).filter(|name| !name.is_empty()) {
        None => STANDARD_TIER.to_owned(),
        Some(name @ ("standard" | "fast" | "priority" | "batch" | "flex")) => name.to_owned(),
        Some("default" | "auto") => STANDARD_TIER.to_owned(),
        Some(_) => "other".to_owned(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Engine {
    Claude,
    Codex,
    Muse,
}

fn number(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or(0)
}

fn day_of(entry: &Value) -> String {
    entry
        .get("timestamp")
        .and_then(Value::as_str)
        .and_then(|stamp| stamp.get(..10))
        .unwrap_or("unknown")
        .to_owned()
}

/// Claude writes a message repeatedly as it streams, so the last line of each
/// message stands. Input and cache counts are already separate. Fast mode is
/// `speed: fast`; otherwise the `service_tier` names the tier.
pub fn scan_claude(reader: impl BufRead) -> FileTotals {
    let mut messages: HashMap<String, (String, String, String, Tokens)> = HashMap::new();
    for line in reader.lines().map_while(Result::ok) {
        if !line.contains("\"usage\"") {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let Some(message) = entry.get("message") else {
            continue;
        };
        let Some(usage) = message.get("usage") else {
            continue;
        };
        let Some(id) = message.get("id").and_then(Value::as_str) else {
            continue;
        };
        let model = message
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_owned();
        let tier = if usage.get("speed").and_then(Value::as_str) == Some("fast") {
            "fast".to_owned()
        } else {
            tier_of(usage.get("service_tier").and_then(Value::as_str))
        };
        messages.insert(
            id.to_owned(),
            (
                day_of(&entry),
                model,
                tier,
                Tokens {
                    input: number(usage, "input_tokens"),
                    output: number(usage, "output_tokens"),
                    cache_read: number(usage, "cache_read_input_tokens"),
                    cache_write: number(usage, "cache_creation_input_tokens"),
                },
            ),
        );
    }
    let mut totals = FileTotals::new();
    for (day, model, tier, tokens) in messages.into_values() {
        totals.entry((day, model, tier)).or_default().add(tokens);
    }
    totals
}

/// Codex logs a running total with each turn, and repeats it unchanged. Its input
/// count includes cached input, so that part is moved out. A turn context's
/// `service_tier` names the tier of the turns after it.
pub fn scan_codex(reader: impl BufRead) -> FileTotals {
    let mut totals = FileTotals::new();
    let mut model = "unknown".to_owned();
    let mut tier = STANDARD_TIER.to_owned();
    let mut last_total = None;
    for line in reader.lines().map_while(Result::ok) {
        if !line.contains("token_count") && !line.contains("turn_context") {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let payload = entry.get("payload").unwrap_or(&Value::Null);
        if entry.get("type").and_then(Value::as_str) == Some("turn_context") {
            if let Some(name) = payload.get("model").and_then(Value::as_str) {
                model = name.to_owned();
            }
            tier = tier_of(payload.get("service_tier").and_then(Value::as_str));
            continue;
        }
        if payload.get("type").and_then(Value::as_str) != Some("token_count") {
            continue;
        }
        let Some(info) = payload.get("info").filter(|info| !info.is_null()) else {
            continue;
        };
        let total = info
            .pointer("/total_token_usage/total_tokens")
            .and_then(Value::as_u64);
        if total == last_total {
            continue;
        }
        last_total = total;
        let Some(last) = info.get("last_token_usage") else {
            continue;
        };
        let cached = number(last, "cached_input_tokens");
        totals
            .entry((day_of(&entry), model.clone(), tier.clone()))
            .or_default()
            .add(Tokens {
                input: number(last, "input_tokens").saturating_sub(cached),
                output: number(last, "output_tokens"),
                cache_read: cached,
                cache_write: number(last, "cache_write_input_tokens"),
            });
    }
    totals
}

/// One inference from a Muse session log: its identity, day, model and tokens.
type Inference = (String, String, String, Tokens);

/// Muse records each finished inference as a `runtime.session` event whose
/// counters are inclusive: the cached part is already inside `input_tokens` and
/// reasoning is already inside `output_tokens`. A runtime envelope can be copied
/// into another session's log, so each inference keeps the id that identifies the
/// inference (`source_run_record_id`, else its own `id`) and is counted once over
/// the whole history. The record shape is the one T3's
/// `packages/provider-muse/src/server/usage.ts` reads (MIT, commit 9168ca73d),
/// including its field precedence and its rejection of unsupported schemas.
pub fn scan_muse(reader: impl BufRead) -> Vec<Inference> {
    let mut rows = Vec::new();
    for line in reader.lines().map_while(Result::ok) {
        if !line.contains("model_completed") && !line.contains("automated_review_completed") {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(row) = muse_row(&entry) {
            rows.push(row);
        }
    }
    rows
}

/// A non-empty string field, for records whose identifiers cannot be blank.
fn text(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
}

fn muse_row(entry: &Value) -> Option<Inference> {
    if number(entry, "schema_version") != 1
        || entry.get("record_type").and_then(Value::as_str) != Some("event")
        || entry.get("payload_type").and_then(Value::as_str) != Some("runtime.session")
        || !matches!(number(entry, "payload_schema_version"), 1 | 3)
    {
        return None;
    }
    let id = text(entry.get("id"))?;
    let stream = entry.get("stream")?;
    if stream.get("kind").and_then(Value::as_str) != Some("session")
        || text(stream.get("id")).is_none()
    {
        return None;
    }
    let day = day_of_micros(entry.get("recorded_at").and_then(Value::as_u64)?)?;
    let event = entry.pointer("/payload/event")?;
    if !matches!(
        event.get("kind").and_then(Value::as_str),
        Some("model_completed" | "automated_review_completed")
    ) {
        return None;
    }
    let model = match event.get("model")? {
        Value::String(name) if !name.is_empty() => name.clone(),
        model => text(model.get("model_id"))?.to_owned(),
    };
    let usage = event.get("usage")?;
    let input = number(usage, "input_tokens");
    let cache_read = ["cache_read_tokens", "cached_input_tokens", "cached_tokens"]
        .into_iter()
        .find_map(|key| usage.get(key).and_then(Value::as_u64))
        .unwrap_or(0)
        .min(input);
    let cache_write = number(usage, "cache_write_tokens").min(input - cache_read);
    let output = number(usage, "output_tokens");
    // A record without tokens proves no spend, so it is not counted at all.
    if input + output == 0 {
        return None;
    }
    let key = entry
        .pointer("/payload/source_run_record_id")
        .and_then(Value::as_str)
        .filter(|key| !key.is_empty())
        .unwrap_or(id);
    Some((
        key.to_owned(),
        day,
        model,
        Tokens {
            input: input - cache_read - cache_write,
            output,
            cache_read,
            cache_write,
        },
    ))
}

/// Muse's `recorded_at` is microseconds from the Unix epoch. A value that names
/// no day is dropped rather than counted on a made-up one.
fn day_of_micros(micros: u64) -> Option<String> {
    let nanos = i128::from(micros).checked_mul(1_000)?;
    let at = time::OffsetDateTime::from_unix_timestamp_nanos(nanos).ok()?;
    Some(at.date().to_string())
}

fn jsonl_files(root: &Path, name: Option<&str>, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        // History is plain folders; a symlink could lead anywhere.
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            jsonl_files(&path, name, found);
        } else if kind.is_file()
            && path.extension().is_some_and(|ext| ext == "jsonl")
            && name.is_none_or(|name| path.file_name().is_some_and(|file| file == name))
        {
            found.push(path);
        }
    }
}

/// What a file held when last read, keyed by its size and modified time.
#[derive(Clone)]
struct Cached {
    size: u64,
    modified: Option<SystemTime>,
    scan: Scan,
}

/// One file's scan. Muse keeps a row per inference, because the same inference can
/// appear in another session's log and must still count once over the history.
#[derive(Clone)]
enum Scan {
    Totals(FileTotals),
    Inferences(Vec<Inference>),
}

impl Scan {
    /// Adds this file to the history being combined. `counted` holds the Muse
    /// inference ids already seen in other files.
    fn add(self, combined: &mut FileTotals, counted: &mut HashSet<String>) {
        match self {
            Scan::Totals(totals) => {
                for (key, tokens) in totals {
                    combined.entry(key).or_default().add(tokens);
                }
            }
            Scan::Inferences(rows) => {
                for (inference, day, model, tokens) in rows {
                    if counted.insert(inference) {
                        combined
                            .entry((day, model, STANDARD_TIER.to_owned()))
                            .or_default()
                            .add(tokens);
                    }
                }
            }
        }
    }
}

#[derive(Default, Clone)]
struct ScanCache {
    files: HashMap<PathBuf, Cached>,
}

/// How far one engine's scan has got, readable while it runs. `total` is 0 until the engine's
/// files are listed, so a reader can tell "not counted yet" from "counted, none left".
///
/// Both counts live in one atomic (`done` in the high half, `total` in the low half), so a read
/// always sees a pair one scan wrote, never `done` from the last scan beside the `total` a new
/// scan has just cleared.
#[derive(Default)]
struct EngineProgress {
    counts: AtomicU64,
}

impl EngineProgress {
    const DONE_UNIT: u64 = 1 << 32;

    fn reset(&self) {
        self.counts.store(0, Ordering::Relaxed);
    }

    /// Records the listed file count. Only the scan that owns this engine calls it, right after
    /// `reset`, so `done` is still zero.
    fn set_total(&self, total: u32) {
        self.counts.store(u64::from(total), Ordering::Relaxed);
    }

    /// Counts one more file as ended. The low half never carries into the high one.
    fn file_done(&self) {
        self.counts.fetch_add(Self::DONE_UNIT, Ordering::Relaxed);
    }

    fn snapshot(&self) -> (u32, u32) {
        let counts = self.counts.load(Ordering::Relaxed);
        // The halves are the point of the split, so the truncation is exact.
        ((counts >> 32) as u32, counts as u32)
    }
}

fn scan_engine(
    engine: Engine,
    cache: &mut ScanCache,
    stop: Option<&tokio_util::sync::CancellationToken>,
    progress: &EngineProgress,
) -> ScanResult {
    let Some(root) = history_root(engine).filter(|root| root.is_dir()) else {
        progress.reset();
        return ("no_history".to_owned(), 0, 0, FileTotals::new(), None);
    };
    scan_root(engine, &root, cache, stop, progress, &mut || {})
}

/// One file's scan, from memory when its size and modified time are unchanged. `None` is a file
/// that could not be read.
fn read_file(engine: Engine, path: &Path, cache: &mut ScanCache) -> Option<Scan> {
    let meta = std::fs::metadata(path).ok()?;
    let (size, modified) = (meta.len(), meta.modified().ok());
    let cached = cache
        .files
        .get(path)
        .filter(|entry| entry.size == size && entry.modified == modified)
        .map(|entry| entry.scan.clone());
    if cached.is_some() {
        return cached;
    }
    let reader = BufReader::new(std::fs::File::open(path).ok()?);
    let scan = match engine {
        Engine::Claude => Scan::Totals(scan_claude(reader)),
        Engine::Codex => Scan::Totals(scan_codex(reader)),
        Engine::Muse => Scan::Inferences(scan_muse(reader)),
    };
    cache.files.insert(
        path.to_path_buf(),
        Cached {
            size,
            modified,
            scan: scan.clone(),
        },
    );
    Some(scan)
}

/// Scans one history folder. `on_file` runs after each file is counted, which a test uses to
/// look at the progress between files.
fn scan_root(
    engine: Engine,
    root: &Path,
    cache: &mut ScanCache,
    stop: Option<&tokio_util::sync::CancellationToken>,
    progress: &EngineProgress,
    on_file: &mut dyn FnMut(),
) -> ScanResult {
    progress.reset();
    let shown = display_path(root, history_home().as_deref());
    let mut files = Vec::new();
    // Muse names every session log `session.jsonl`, and its folders hold other
    // `.jsonl` files that are not inference history.
    jsonl_files(
        root,
        (engine == Engine::Muse).then_some("session.jsonl"),
        &mut files,
    );
    progress.set_total(u32::try_from(files.len()).unwrap_or(u32::MAX));
    let (mut scanned, mut skipped) = (0, 0);
    let mut combined = FileTotals::new();
    let mut counted = HashSet::new();
    for path in files {
        // A warm-up ends between files when the service is quitting.
        if stop.is_some_and(tokio_util::sync::CancellationToken::is_cancelled) {
            break;
        }
        match read_file(engine, &path, cache) {
            Some(scan) => {
                scanned += 1;
                scan.add(&mut combined, &mut counted);
            }
            None => skipped += 1,
        }
        progress.file_done();
        on_file();
    }
    (
        "scanned".to_owned(),
        scanned,
        skipped,
        combined,
        Some(shown),
    )
}

/// One engine's read: status, files read, files skipped, tokens, and the folder it came from.
type ScanResult = (String, u32, u32, FileTotals, Option<String>);

fn cost_split(tokens: Tokens, price: &ModelPrice) -> TokenCosts {
    let rate = |count: u64, per_million: f64| count as f64 / 1_000_000.0 * per_million;
    TokenCosts {
        input: rate(tokens.input, price.input),
        output: rate(tokens.output, price.output),
        cache_read: rate(tokens.cache_read, price.cache_read),
        cache_write: rate(tokens.cache_write, price.cache_write),
    }
}

fn split_total(costs: &TokenCosts) -> f64 {
    costs.input + costs.output + costs.cache_read + costs.cache_write
}

/// A tier's own rate, or the model's standard rate for the standard tier. Another
/// tier never borrows the standard rate, since engines bill those differently.
fn price_for<'a>(settings: &'a ServerSettings, model: &str, tier: &str) -> Option<&'a ModelPrice> {
    let tier_of_price =
        |price: &ModelPrice| price.tier.as_deref().unwrap_or(STANDARD_TIER).to_owned();
    settings
        .model_prices
        .iter()
        .find(|price| price.model == model && tier_of_price(price) == tier)
}

/// One day's tokens and the priced part of their cost.
#[derive(Clone, Copy, Default)]
struct Day {
    tokens: u64,
    cost: Option<f64>,
}

impl Day {
    fn add(&mut self, tokens: Tokens, cost: Option<f64>) {
        self.tokens += tokens.total();
        if let Some(cost) = cost {
            self.cost = Some(self.cost.unwrap_or(0.0) + cost);
        }
    }
}

fn daily(days: BTreeMap<String, Day>) -> Vec<DailyUsage> {
    days.into_iter()
        .map(|(date, day)| DailyUsage {
            date,
            tokens: day.tokens,
            estimated_cost: day.cost,
        })
        .collect()
}

fn model_usage(
    model: String,
    tiers: BTreeMap<String, Tokens>,
    days: BTreeMap<String, Day>,
    settings: &ServerSettings,
) -> ModelUsage {
    let mut tokens = Tokens::default();
    let mut split: Option<TokenCosts> = None;
    let mut unpriced = 0;
    let tiers = tiers
        .into_iter()
        .map(|(tier, counted)| {
            tokens.add(counted);
            let costs = price_for(settings, &model, &tier).map(|price| cost_split(counted, price));
            match &costs {
                Some(costs) => {
                    let sum = split.get_or_insert(TokenCosts {
                        input: 0.0,
                        output: 0.0,
                        cache_read: 0.0,
                        cache_write: 0.0,
                    });
                    sum.input += costs.input;
                    sum.output += costs.output;
                    sum.cache_read += costs.cache_read;
                    sum.cache_write += costs.cache_write;
                }
                None => unpriced += counted.total(),
            }
            TierUsage {
                tier,
                tokens: counted.total(),
                estimated_cost: costs.as_ref().map(split_total),
            }
        })
        .collect();
    ModelUsage {
        estimated_cost: split.as_ref().map(split_total),
        cost_split: split,
        tiers,
        unpriced_tokens: unpriced,
        days: daily(days),
        model,
        input_tokens: tokens.input,
        output_tokens: tokens.output,
        cache_read_tokens: tokens.cache_read,
        cache_write_tokens: tokens.cache_write,
    }
}

/// `YYYY-MM-DD` of the first day inside a period of `days`, today included.
fn period_start(days: u32) -> String {
    let today = time::OffsetDateTime::now_utc().date();
    (today - time::Duration::days(i64::from(days.max(1)) - 1)).to_string()
}

/// One row of a history, before it is priced and summed.
struct Entry {
    day: String,
    model: String,
    tier: String,
    tokens: Tokens,
}

/// What reading one engine's history found, apart from its tokens.
struct Source {
    status: String,
    scanned: u32,
    skipped: u32,
    history_path: Option<String>,
}

fn summarize_entries(
    engine: &str,
    source: Source,
    entries: impl Iterator<Item = Entry>,
    settings: &ServerSettings,
    since: Option<&str>,
) -> EngineUsage {
    let Source {
        status,
        scanned,
        skipped,
        history_path,
    } = source;
    let resolve = |model: &str| {
        settings
            .model_aliases
            .iter()
            .find(|alias| alias.model == model)
            .map_or_else(|| model.to_owned(), |alias| alias.counts_as.clone())
    };
    let mut models: BTreeMap<String, BTreeMap<String, Tokens>> = BTreeMap::new();
    let mut model_days: BTreeMap<String, BTreeMap<String, Day>> = BTreeMap::new();
    let mut days: BTreeMap<String, Day> = BTreeMap::new();
    for Entry {
        day,
        model,
        tier,
        tokens,
    } in entries
    {
        if since.is_some_and(|since| day.as_str() < since) {
            continue;
        }
        let model = resolve(&model);
        // One source of cost for every engine: the configured price table. An amount the account
        // reports is not mixed in here, since a day row and its model row would then disagree.
        let cost =
            price_for(settings, &model, &tier).map(|price| split_total(&cost_split(tokens, price)));
        model_days
            .entry(model.clone())
            .or_default()
            .entry(day.clone())
            .or_default()
            .add(tokens, cost);
        models
            .entry(model)
            .or_default()
            .entry(tier)
            .or_default()
            .add(tokens);
        days.entry(day).or_default().add(tokens, cost);
    }
    EngineUsage {
        engine: engine.to_owned(),
        status,
        files_scanned: scanned,
        files_skipped: skipped,
        history_path,
        models: models
            .into_iter()
            .map(|(model, tiers)| {
                let days = model_days.remove(&model).unwrap_or_default();
                model_usage(model, tiers, days, settings)
            })
            .collect(),
        days: daily(days),
    }
}

fn summarize(
    engine: &str,
    (status, scanned, skipped, totals, history_path): ScanResult,
    settings: &ServerSettings,
    since: Option<&str>,
) -> EngineUsage {
    let entries = totals
        .into_iter()
        .map(|((day, model, tier), tokens)| Entry {
            day,
            model,
            tier,
            tokens,
        });
    let source = Source {
        status,
        scanned,
        skipped,
        history_path,
    };
    summarize_entries(engine, source, entries, settings, since)
}

/// Cursor reports no local history: its spend is billed to the account, and the account's billed
/// events are what the store holds. Its counters arrive separate, so nothing is folded together.
/// The report is only asked for when the store holds events at all, so an engine with no history
/// is absent rather than an empty row, and a period with no events is a scanned engine of nothing.
fn summarize_billed(
    engine: &str,
    totals: Vec<crate::store::BilledTotal>,
    settings: &ServerSettings,
    since: Option<&str>,
) -> EngineUsage {
    let entries = totals.into_iter().map(|total| Entry {
        tokens: Tokens {
            input: total.input,
            output: total.output,
            cache_read: total.cache_read,
            cache_write: total.cache_write,
        },
        day: total.day,
        model: total.model,
        tier: STANDARD_TIER.to_owned(),
    });
    let source = Source {
        status: "scanned".to_owned(),
        scanned: 0,
        skipped: 0,
        history_path: None,
    };
    summarize_entries(engine, source, entries, settings, since)
}

/// The engines a scan reads, in the order a report lists them.
const SCANNED: [(&str, Engine); 3] = [
    ("claude", Engine::Claude),
    ("codex", Engine::Codex),
    ("muse", Engine::Muse),
];

/// What one scan read, shared by every read that joined it.
type Scans = Arc<Vec<(&'static str, ScanResult)>>;
type ScanFlight = tokio::sync::watch::Receiver<Option<std::result::Result<Scans, String>>>;

pub struct UsageCenter {
    host_id: String,
    cache: Arc<Mutex<ScanCache>>,
    /// The scan in flight, if any. A read that finds one waits for it instead of starting a
    /// second; this lock is never held while scanning, so the progress read can take it.
    inflight: Arc<Mutex<Option<ScanFlight>>>,
    progress: Arc<[EngineProgress; 3]>,
    #[cfg(test)]
    scans_started: std::sync::atomic::AtomicU32,
    /// Runs inside a scan, after it holds the cache, so a test can park it there.
    #[cfg(test)]
    scan_hold: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Signalled when a read finds a scan in flight and joins it, so a test knows it has.
    #[cfg(test)]
    joined: tokio::sync::Notify,
    limits: limits::LimitsReads,
    /// Replaces Cursor's own endpoint for a test with a fake server; `None` everywhere else.
    cursor_endpoint: Option<String>,
}

impl UsageCenter {
    /// Keeps a stable id for this machine in app data.
    pub fn new(data_dir: &Path) -> Result<Self> {
        let path = data_dir.join("host-id");
        let host_id = match std::fs::read_to_string(&path) {
            Ok(text) if !text.trim().is_empty() => text.trim().to_owned(),
            _ => {
                let id = new_id();
                write_private(&path, id.as_bytes())?;
                id
            }
        };
        Ok(Self {
            host_id,
            cache: Arc::default(),
            inflight: Arc::default(),
            progress: Arc::default(),
            #[cfg(test)]
            scans_started: AtomicU32::new(0),
            #[cfg(test)]
            scan_hold: None,
            #[cfg(test)]
            joined: tokio::sync::Notify::new(),
            limits: limits::LimitsReads::default(),
            cursor_endpoint: None,
        })
    }

    /// The Cursor endpoint a test points at a fake server.
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_cursor_endpoint(mut self, base: &str) -> Self {
        self.cursor_endpoint = Some(base.to_owned());
        self
    }

    #[cfg(test)]
    fn with_scan_hold(mut self, hold: Arc<dyn Fn() + Send + Sync>) -> Self {
        self.scan_hold = Some(hold);
        self
    }

    #[cfg(test)]
    fn scans_started(&self) -> u32 {
        self.scans_started.load(Ordering::Relaxed)
    }

    /// How far the scan has got. It reads atomics and the in-flight marker only, never the
    /// scan cache, so it answers while a scan holds the cache for gigabytes of history.
    pub fn scan_progress(&self) -> UsageScanProgress {
        // The marker stays held while the counters are read: a new scan installs its marker and clears
        // the counters under this same lock, and a finished one clears its marker only after its
        // counters are final, so `running` and the counts always describe the same scan.
        let flight = self
            .inflight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        UsageScanProgress {
            running: flight.is_some(),
            engines: SCANNED
                .iter()
                .zip(self.progress.iter())
                .map(|((name, _), progress)| {
                    let (done, total) = progress.snapshot();
                    EngineScanProgress {
                        engine: (*name).to_owned(),
                        files_done: done,
                        files_total: total,
                    }
                })
                .collect(),
        }
    }

    /// The scan a read waits for: the one already running, or a new one. A scan runs on its own
    /// task, so a read that gives up does not stop the others waiting on it.
    async fn scans(&self) -> Result<Scans> {
        let mut flight = {
            let mut slot = self
                .inflight
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(flight) = slot.as_ref() {
                #[cfg(test)]
                self.joined.notify_one();
                flight.clone()
            } else {
                let (sender, flight) = tokio::sync::watch::channel(None);
                *slot = Some(flight.clone());
                // Every engine starts the new scan from nothing, so one the scan has not listed yet does not show the last scan's
                // finished count while an earlier engine is still being read.
                for progress in self.progress.iter() {
                    progress.reset();
                }
                #[cfg(test)]
                self.scans_started.fetch_add(1, Ordering::Relaxed);
                let cache = self.cache.clone();
                let progress = self.progress.clone();
                let inflight = self.inflight.clone();
                #[cfg(test)]
                let hold = self.scan_hold.clone();
                tokio::spawn(async move {
                    let scanned = tokio::task::spawn_blocking(move || {
                        let mut cache = cache
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        #[cfg(test)]
                        if let Some(hold) = hold {
                            hold();
                        }
                        Arc::new(
                            SCANNED
                                .iter()
                                .zip(progress.iter())
                                .map(|((name, engine), progress)| {
                                    (*name, scan_engine(*engine, &mut cache, None, progress))
                                })
                                .collect::<Vec<_>>(),
                        )
                    })
                    .await
                    .map_err(|error| error.to_string());
                    // Cleared before the answer goes out, so a read that comes after it starts
                    // a new scan and one that was waiting still gets this one.
                    *inflight
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                    let _ = sender.send(Some(scanned));
                });
                flight
            }
        };
        let answer = flight
            .wait_for(Option::is_some)
            .await
            .map_err(|_| CoreError::Internal("the usage scan ended without an answer".into()))?
            .clone();
        answer
            .unwrap_or_else(|| Err("no answer".to_owned()))
            .map_err(CoreError::Internal)
    }

    pub(crate) fn cursor_endpoint(&self) -> Option<&str> {
        self.cursor_endpoint.as_deref()
    }

    /// Scans off the async threads, since history can run to gigabytes. Unchanged
    /// files come from memory, so a scan is cheap and a price change shows at once.
    /// `store` holds the engines whose spend only their account reports; without one
    /// their history is simply empty.
    pub async fn report(
        &self,
        store: Option<&crate::store::Store>,
        settings: &ServerSettings,
        days: Option<u32>,
    ) -> Result<UsageReport> {
        let scans = self.scans().await?;
        let since = days.map(period_start);
        let mut engines: Vec<EngineUsage> = scans
            .iter()
            .map(|(name, scan)| summarize(name, scan.clone(), settings, since.as_deref()))
            .collect();
        // Cursor's account reports its own billed events, which the store keeps, and the window of
        // its history the core has read, which the events alone cannot prove: a read that found no
        // spend writes no event. No store, and a store never read that holds no event, is no
        // history at all and no row: another engine's empty row would show spend that does not
        // exist. A store that was read is a scanned engine even with no spend on it, and a store
        // with events but none in this period is a scanned engine of nothing: both are a different
        // state from no history.
        if let Some(store) = store
            && (store.account_read(CURSOR)?.is_some() || store.billed_event_count(CURSOR)? > 0)
        {
            let billed = store.billed_totals(CURSOR, since.as_deref())?;
            engines.push(summarize_billed(CURSOR, billed, settings, since.as_deref()));
        }
        Ok(UsageReport {
            host_id: self.host_id.clone(),
            scanned_at: now(),
            engines,
        })
    }

    /// Reads history into memory ahead of the first request, which otherwise waits
    /// for gigabytes of files. It works on a copy of what is known and merges the
    /// result in at the end, so a request never waits on the cache lock for the scan.
    /// `stop` ends it between files when the service quits; what it read is kept.
    pub async fn warm(&self, stop: tokio_util::sync::CancellationToken) {
        let cache = self.cache.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let mut local = cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            // A warm-up is not a read anyone waits on, so it keeps its own count.
            let progress = EngineProgress::default();
            for (_, engine) in SCANNED {
                scan_engine(engine, &mut local, Some(&stop), &progress);
            }
            let mut shared = cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for (path, entry) in local.files {
                shared.files.entry(path).or_insert(entry);
            }
        })
        .await;
    }

    /// Forgets every scan and limit, so the next read goes back to the sources. While a scan
    /// holds the cache it is already reading them, and a read that comes now joins it, so the
    /// scans are left alone rather than waited for.
    pub fn forget(&self) {
        match self.cache.try_lock() {
            Ok(mut cache) => *cache = ScanCache::default(),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => {
                *poisoned.into_inner() = ScanCache::default();
            }
            Err(std::sync::TryLockError::WouldBlock) => {}
        }
        self.limits.forget();
    }

    pub fn set_notify(&self, notify: &crate::util::swr::Notify) {
        self.limits.set_notify(notify.clone());
    }
}

/// Claude's driver supplies sanitized windows; Codex supplies a `rateLimits`
/// block with reset times as Unix seconds.
fn limit_windows(report: &Value) -> Vec<LimitWindow> {
    if let Some(windows) = report.get("windows") {
        return serde_json::from_value(windows.clone()).unwrap_or_default();
    }
    let Some(limits) = report.get("rateLimits") else {
        return Vec::new();
    };
    ["primary", "secondary"]
        .into_iter()
        .filter_map(|id| {
            let window = limits.get(id)?;
            let minutes = window.get("windowDurationMins").and_then(Value::as_u64);
            Some(LimitWindow {
                id: id.to_owned(),
                label: window_label(minutes),
                used_percent: window.get("usedPercent")?.as_f64()?,
                window_minutes: minutes,
                resets_at: window
                    .get("resetsAt")
                    .and_then(Value::as_i64)
                    .and_then(rfc3339),
            })
        })
        .collect()
}

fn rfc3339(unix: i64) -> Option<String> {
    let at = time::OffsetDateTime::from_unix_timestamp(unix).ok()?;
    at.format(&time::format_description::well_known::Rfc3339)
        .ok()
}

fn window_label(minutes: Option<u64>) -> String {
    match minutes {
        Some(minutes) if minutes % 1440 == 0 && minutes >= 1440 => {
            format!("{} days", minutes / 1440)
        }
        Some(minutes) if minutes % 60 == 0 && minutes >= 60 => format!("{} hours", minutes / 60),
        Some(minutes) => format!("{minutes} minutes"),
        None => "Window".to_owned(),
    }
}

fn pool_windows(engines: &[EngineLimits]) -> Vec<PooledWindow> {
    let mut pooled: Vec<PooledWindow> = Vec::new();
    for engine in engines {
        for window in &engine.windows {
            let slot = pooled.iter().position(|known| {
                window.window_minutes.is_some() && known.window_minutes == window.window_minutes
            });
            let slot = slot.unwrap_or_else(|| {
                pooled.push(PooledWindow {
                    label: window.label.clone(),
                    window_minutes: window.window_minutes,
                    used_percent: 0.0,
                    resets_at: None,
                    engines: Vec::new(),
                });
                pooled.len() - 1
            });
            let entry = &mut pooled[slot];
            entry.used_percent = entry.used_percent.max(window.used_percent);
            if !entry.engines.contains(&engine.engine) {
                entry.engines.push(engine.engine.clone());
            }
            entry.resets_at = match (entry.resets_at.take(), &window.resets_at) {
                (Some(known), Some(new)) => Some(if parse_time(new) < parse_time(&known) {
                    new.clone()
                } else {
                    known
                }),
                (known, new) => known.or_else(|| new.clone()),
            };
        }
    }
    pooled.sort_by_key(|window| window.window_minutes);
    pooled
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_contracts::ModelAlias;
    use serde_json::json;
    use std::time::Duration;

    fn lines(items: &[&str]) -> std::io::Cursor<Vec<u8>> {
        std::io::Cursor::new(items.join("\n").into_bytes())
    }

    fn only(totals: &FileTotals) -> Tokens {
        assert_eq!(totals.len(), 1, "{totals:?}");
        *totals.values().next().unwrap()
    }

    #[test]
    fn windows_pool_by_length_and_keep_the_worst_number() {
        let report = |percent: f64, resets: i64| {
            json!({ "rateLimits": { "primary": {
                "usedPercent": percent, "windowDurationMins": 300, "resetsAt": resets,
            }}})
        };
        let limits = |engine: &str, report: Value| EngineLimits {
            engine: engine.into(),
            checked_at: String::new(),
            windows: limit_windows(&report),
            plan: None,
            limits: report,
        };
        let pooled = pool_windows(&[
            limits("a", report(10.0, 2_000_000_000)),
            limits("b", report(60.0, 1_900_000_000)),
        ]);
        assert_eq!(pooled.len(), 1);
        assert_eq!(pooled[0].label, "5 hours");
        assert_eq!(pooled[0].used_percent, 60.0);
        assert_eq!(pooled[0].engines, ["a", "b"]);
        assert_eq!(
            parse_time(pooled[0].resets_at.as_ref().unwrap()),
            Some(1_900_000_000)
        );
        assert!(limit_windows(&json!({ "other": 1 })).is_empty());
    }

    #[test]
    fn scoped_windows_keep_one_engine_in_a_shared_pool() {
        let report = json!({ "windows": [
            { "id": "seven_day", "label": "Weekly", "used_percent": 20.0, "window_minutes": 10080, "resets_at": null },
            { "id": "model:Example", "label": "Weekly · Example", "used_percent": 70.0, "window_minutes": 10080, "resets_at": null }
        ] });
        let pooled = pool_windows(&[EngineLimits {
            engine: "claude".into(),
            checked_at: String::new(),
            windows: limit_windows(&report),
            plan: None,
            limits: report,
        }]);
        assert_eq!(pooled.len(), 1);
        assert_eq!(pooled[0].used_percent, 70.0);
        assert_eq!(pooled[0].engines, ["claude"]);
        assert!(pooled[0].resets_at.is_none());
    }

    #[test]
    fn unknown_lengths_do_not_pool_unrelated_windows() {
        let engine = |id: &str, labels: &[&str]| EngineLimits {
            engine: id.into(),
            checked_at: String::new(),
            plan: None,
            limits: Value::Null,
            windows: labels
                .iter()
                .enumerate()
                .map(|(index, label)| LimitWindow {
                    id: index.to_string(),
                    label: (*label).into(),
                    used_percent: 20.0,
                    window_minutes: None,
                    resets_at: None,
                })
                .collect(),
        };
        let pooled = pool_windows(&[
            engine("codex", &["Window"]),
            engine("claude", &["Monthly spend"]),
        ]);
        assert_eq!(pooled.len(), 2);
        assert_eq!(pooled[0].label, "Window");
        assert_eq!(pooled[0].engines, ["codex"]);
        assert_eq!(pooled[1].label, "Monthly spend");
        assert_eq!(pooled[1].engines, ["claude"]);

        let pooled = pool_windows(&[engine("claude", &["Window", "Window"])]);
        assert_eq!(
            pooled.len(),
            2,
            "a shared label does not establish a shared budget"
        );
        assert!(
            pooled
                .iter()
                .all(|window| window.window_minutes.is_none() && window.engines == ["claude"])
        );
    }

    #[test]
    fn a_period_keeps_only_its_days() {
        let mut totals = FileTotals::new();
        let tokens = Tokens {
            input: 5,
            ..Tokens::default()
        };
        totals.insert(
            ("2000-01-01".into(), "m".into(), STANDARD_TIER.into()),
            tokens,
        );
        totals.insert((period_start(1), "m".into(), STANDARD_TIER.into()), tokens);
        let settings = crate::store::default_settings();
        let scan = ("scanned".to_owned(), 1, 0, totals, None);
        let usage = summarize("claude", scan.clone(), &settings, Some(&period_start(7)));
        assert_eq!(usage.days.len(), 1);
        assert_eq!(usage.models[0].input_tokens, 5);
        assert_eq!(
            summarize("claude", scan, &settings, None).models[0].input_tokens,
            10
        );
    }

    #[test]
    fn claude_counts_a_streamed_message_once_with_its_final_numbers() {
        let totals = scan_claude(lines(&[
            r#"{"timestamp":"2026-10-30T01:00:00Z","message":{"id":"m1","model":"opus","usage":{"input_tokens":5,"output_tokens":1}}}"#,
            r#"{"timestamp":"2026-10-30T01:00:01Z","message":{"id":"m1","model":"opus","usage":{"input_tokens":5,"output_tokens":9,"cache_read_input_tokens":3,"cache_creation_input_tokens":2}}}"#,
            "not json with \"usage\" in it",
            r#"{"message":{"usage":{"input_tokens":100}}}"#,
        ]));
        assert_eq!(
            only(&totals),
            Tokens {
                input: 5,
                output: 9,
                cache_read: 3,
                cache_write: 2
            }
        );
        assert!(totals.contains_key(&(
            "2026-10-30".to_owned(),
            "opus".to_owned(),
            "standard".to_owned()
        )));
    }

    #[test]
    fn codex_skips_repeated_totals_and_moves_cached_input_out() {
        let event = |total: u64| {
            format!(
                r#"{{"timestamp":"2026-10-30T02:00:00Z","type":"event_msg","payload":{{"type":"token_count","info":{{"total_token_usage":{{"total_tokens":{total}}},"last_token_usage":{{"input_tokens":100,"cached_input_tokens":40,"output_tokens":7}}}}}}}}"#
            )
        };
        let context = r#"{"type":"turn_context","payload":{"model":"gpt-x"}}"#;
        let empty = r#"{"type":"event_msg","payload":{"type":"token_count","info":null}}"#;
        let (a, b) = (event(107), event(214));
        let totals = scan_codex(lines(&[context, empty, &a, &a, &b]));
        assert_eq!(
            only(&totals),
            Tokens {
                input: 120,
                output: 14,
                cache_read: 80,
                cache_write: 0
            }
        );
        assert!(totals.contains_key(&(
            "2026-10-30".to_owned(),
            "gpt-x".to_owned(),
            "standard".to_owned()
        )));
    }

    #[test]
    fn prices_follow_aliases_and_an_unpriced_model_has_no_cost() {
        let mut settings = crate::store::default_settings();
        settings.model_prices = vec![ModelPrice {
            model: "base".into(),
            input: 2.0,
            output: 10.0,
            cache_read: 1.0,
            cache_write: 0.0,
            tier: None,
        }];
        settings.model_aliases = vec![ModelAlias {
            model: "base-2026".into(),
            counts_as: "base".into(),
        }];
        let mut totals = FileTotals::new();
        let tokens = Tokens {
            input: 1_000_000,
            output: 1_000_000,
            cache_read: 1_000_000,
            cache_write: 0,
        };
        totals.insert(
            ("d".into(), "base-2026".into(), STANDARD_TIER.into()),
            tokens,
        );
        totals.insert(("d".into(), "mystery".into(), STANDARD_TIER.into()), tokens);
        let usage = summarize("x", ("scanned".into(), 1, 0, totals, None), &settings, None);
        assert_eq!(usage.models[0].model, "base");
        assert_eq!(usage.models[0].estimated_cost, Some(13.0));
        assert_eq!(usage.models[1].estimated_cost, None);
        assert_eq!(usage.days[0].tokens, 6_000_000);
        assert_eq!(
            usage.models[0].days.len(),
            1,
            "each model keeps its own trend"
        );
        assert_eq!(usage.models[0].days[0].tokens, 3_000_000);
        assert_eq!(
            usage.days[0].estimated_cost,
            Some(13.0),
            "the priced part of the day"
        );
        assert_eq!(usage.models[1].days[0].estimated_cost, None);
    }

    #[test]
    fn tiers_come_from_history_and_are_priced_only_by_their_own_rate() {
        let claude = scan_claude(lines(&[
            r#"{"timestamp":"2026-10-30T01:00:00Z","message":{"id":"a","model":"m","usage":{"input_tokens":10,"speed":"standard","service_tier":"standard"}}}"#,
            r#"{"timestamp":"2026-10-30T01:00:00Z","message":{"id":"b","model":"m","usage":{"input_tokens":20,"speed":"fast","service_tier":"standard"}}}"#,
            r#"{"timestamp":"2026-10-30T01:00:00Z","message":{"id":"c","model":"m","usage":{"input_tokens":30,"service_tier":"priority"}}}"#,
            r#"{"timestamp":"2026-10-30T01:00:00Z","message":{"id":"d","model":"m","usage":{"input_tokens":40,"service_tier":"mystery"}}}"#,
        ]));
        let tiers: Vec<&str> = claude.keys().map(|(_, _, tier)| tier.as_str()).collect();
        assert_eq!(tiers, ["fast", "other", "priority", "standard"]);

        let codex = scan_codex(lines(&[
            r#"{"type":"turn_context","payload":{"model":"g","service_tier":"fast"}}"#,
            r#"{"timestamp":"2026-10-30T02:00:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":5},"last_token_usage":{"input_tokens":5}}}}"#,
        ]));
        assert!(codex.contains_key(&("2026-10-30".into(), "g".into(), "fast".into())));

        let mut settings = crate::store::default_settings();
        let price = |tier: Option<&str>, input: f64| ModelPrice {
            model: "m".into(),
            input,
            output: 0.0,
            cache_read: 0.0,
            cache_write: 0.0,
            tier: tier.map(str::to_owned),
        };
        let million = |input: u64| Tokens {
            input: input * 1_000_000,
            output: 1_000_000,
            ..Tokens::default()
        };
        settings.model_prices = vec![price(None, 1.0), price(Some("fast"), 6.0)];
        let mut tiers = BTreeMap::new();
        tiers.insert("standard".to_owned(), million(1));
        tiers.insert("fast".to_owned(), million(2));
        tiers.insert("priority".to_owned(), million(3));
        let usage = model_usage("m".into(), tiers, BTreeMap::new(), &settings);
        assert_eq!(usage.estimated_cost, Some(13.0));
        let split = usage.cost_split.unwrap();
        assert_eq!((split.input, split.output), (13.0, 0.0));
        assert_eq!(
            usage.unpriced_tokens, 4_000_000,
            "priority has no rate of its own"
        );
        let priority = usage
            .tiers
            .iter()
            .find(|tier| tier.tier == "priority")
            .unwrap();
        assert_eq!(priority.estimated_cost, None);
        assert_eq!(
            usage
                .tiers
                .iter()
                .find(|tier| tier.tier == "fast")
                .unwrap()
                .estimated_cost,
            Some(12.0)
        );
    }

    #[test]
    fn only_jsonl_files_are_considered() {
        let dir = crate::testing::TempDir::new();
        let nested = dir.path().join("a/b");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(nested.join("s.jsonl"), "").unwrap();
        std::fs::write(nested.join("auth.json"), "").unwrap();
        std::fs::write(nested.join(".credentials.json"), "").unwrap();
        let mut found = Vec::new();
        jsonl_files(dir.path(), None, &mut found);
        assert_eq!(found, [nested.join("s.jsonl")]);
    }

    /// A Muse transcript entry as Muse writes it: microsecond `recorded_at`, an
    /// inclusive usage block, and either a model name or a model object.
    fn muse_entry(id: &str, recorded_at: u64, event: Value) -> Value {
        json!({
            "schema_version": 1,
            "record_type": "event",
            "payload_type": "runtime.session",
            "payload_schema_version": 1,
            "id": id,
            "recorded_at": recorded_at,
            "stream": { "kind": "session", "id": "session-1" },
            "payload": { "source_run_record_id": "inference-1", "event": event },
        })
    }

    fn muse_rows(entries: &[Value]) -> Vec<Inference> {
        let text = entries
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        scan_muse(std::io::Cursor::new(text.into_bytes()))
    }

    #[test]
    fn muse_counts_a_finished_inference_once_with_its_inclusive_counters() {
        // The microsecond stamp is T3's own usage fixture for this record shape.
        let rows = muse_rows(&[
            muse_entry(
                "envelope-1",
                1_785_578_400_123_456,
                json!({
                    "kind": "model_completed",
                    "model": "muse-wonder-full-1.0",
                    "usage": {
                        "input_tokens": 100,
                        "cached_tokens": 60,
                        "cache_read_tokens": 60,
                        "cache_write_tokens": 10,
                        "output_tokens": 20,
                        "reasoning_tokens": 8,
                    },
                }),
            ),
            muse_entry(
                "envelope-2",
                1_785_578_400_123_456,
                json!({
                    "kind": "automated_review_completed",
                    "model": { "model_id": "review-model", "provider_id": "meta" },
                    "usage": { "input_tokens": 100, "cached_input_tokens": 60, "output_tokens": 20 },
                }),
            ),
        ]);
        assert_eq!(
            rows[0],
            (
                "inference-1".to_owned(),
                "2026-08-01".to_owned(),
                "muse-wonder-full-1.0".to_owned(),
                Tokens {
                    input: 30,
                    output: 20,
                    cache_read: 60,
                    cache_write: 10,
                },
            )
        );
        assert_eq!(rows[1].2, "review-model");
        assert_eq!(
            rows[1].3,
            Tokens {
                input: 40,
                output: 20,
                cache_read: 60,
                cache_write: 0,
            }
        );
    }

    #[test]
    fn muse_ignores_lines_that_are_not_a_supported_finished_inference() {
        let event =
            |kind: &str, usage: Value| json!({ "kind": kind, "model": "m", "usage": usage });
        let mut entries = vec![
            muse_entry(
                "kept",
                1_785_578_400_000_000,
                event("model_completed", json!({ "input_tokens": 5 })),
            ),
            // Not a record at all, or not the shape a token total comes from.
            json!({ "record_type": "event" }),
            json!("a string is not a record"),
            muse_entry(
                "x",
                1_785_578_400_000_000,
                event("workflow_completed", json!({ "input_tokens": 5 })),
            ),
            muse_entry(
                "x",
                1_785_578_400_000_000,
                event("usage_summary", json!({ "input_tokens": 5 })),
            ),
            // A record whose counters cannot prove any spend.
            muse_entry(
                "x",
                1_785_578_400_000_000,
                event("model_completed", json!({})),
            ),
            muse_entry(
                "x",
                1_785_578_400_000_000,
                event(
                    "model_completed",
                    json!({ "input_tokens": -5, "output_tokens": "20" }),
                ),
            ),
        ];
        let mut unsupported = muse_entry(
            "x",
            1_785_578_400_000_000,
            event("model_completed", json!({ "input_tokens": 5 })),
        );
        unsupported["schema_version"] = json!(2);
        entries.push(unsupported);
        let mut wrong_stream = muse_entry(
            "x",
            1_785_578_400_000_000,
            event("model_completed", json!({ "input_tokens": 5 })),
        );
        wrong_stream["stream"]["kind"] = json!("run");
        entries.push(wrong_stream);
        let mut no_model = muse_entry(
            "x",
            1_785_578_400_000_000,
            event("model_completed", json!({ "input_tokens": 5 })),
        );
        no_model["payload"]["event"]
            .as_object_mut()
            .unwrap()
            .remove("model");
        entries.push(no_model);

        let rows = muse_rows(&entries);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].0, "inference-1");
        assert_eq!(rows[0].1, "2026-08-01");
        assert_eq!(rows[0].2, "m");
        assert_eq!(rows[0].3.input, 5);
    }

    #[test]
    fn muse_counts_a_copied_inference_once_across_session_logs() {
        let row = (
            "inference-1".to_owned(),
            "2026-08-01".to_owned(),
            "m".to_owned(),
            Tokens {
                input: 5,
                ..Tokens::default()
            },
        );
        let mut combined = FileTotals::new();
        let mut counted = HashSet::new();
        Scan::Inferences(vec![row.clone()]).add(&mut combined, &mut counted);
        Scan::Inferences(vec![row]).add(&mut combined, &mut counted);
        assert_eq!(only(&combined).input, 5);
        assert!(combined.contains_key(&(
            "2026-08-01".to_owned(),
            "m".to_owned(),
            STANDARD_TIER.to_owned()
        )));
    }

    #[test]
    fn muse_reads_only_session_logs_and_a_missing_home_reports_nothing() {
        let dir = crate::testing::TempDir::new();
        let nested = dir.path().join("2026/08/01/session-1");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(nested.join("session.jsonl"), "{not json\n").unwrap();
        std::fs::write(nested.join("telemetry.jsonl"), "").unwrap();
        let mut found = Vec::new();
        jsonl_files(dir.path(), Some("session.jsonl"), &mut found);
        assert_eq!(found, [nested.join("session.jsonl")]);
        assert!(
            scan_muse(
                std::fs::File::open(&found[0])
                    .map(std::io::BufReader::new)
                    .unwrap()
            )
            .is_empty(),
            "a malformed log is not a panic and not usage"
        );
        let mut missing = Vec::new();
        jsonl_files(
            &dir.path().join("absent"),
            Some("session.jsonl"),
            &mut missing,
        );
        assert!(missing.is_empty());
    }

    #[test]
    fn a_muse_inference_with_no_day_is_dropped_rather_than_dated() {
        assert_eq!(
            day_of_micros(1_785_578_400_123_456).as_deref(),
            Some("2026-08-01")
        );
        assert_eq!(day_of_micros(0).as_deref(), Some("1970-01-01"));
        assert_eq!(day_of_micros(u64::MAX), None);
    }

    #[test]
    fn the_host_id_is_stable() {
        let dir = crate::testing::TempDir::new();
        let first = UsageCenter::new(dir.path()).unwrap().host_id;
        assert_eq!(UsageCenter::new(dir.path()).unwrap().host_id, first);
    }

    /// Cursor keeps no local history, so its spend comes from the account's billed events in the
    /// store. No store, an empty store and a period with nothing in it are three states: the first
    /// two have no row at all, and the third is a scanned engine of nothing.
    #[tokio::test]
    async fn a_billed_store_feeds_the_report_only_when_it_holds_events() {
        let dir = crate::testing::TempDir::new();
        let center = UsageCenter::new(dir.path()).unwrap();
        let settings = crate::store::default_settings();
        let cursor_row = |report: &UsageReport| {
            report
                .engines
                .iter()
                .find(|row| row.engine == CURSOR)
                .cloned()
        };

        // No store at all, and a store that never recorded an event: no row, so no spend shown.
        assert!(cursor_row(&center.report(None, &settings, None).await.unwrap()).is_none());
        let store = crate::store::Store::open(&dir.path().join("orbyn.db"), "epoch-a").unwrap();
        assert!(cursor_row(&center.report(Some(&store), &settings, None).await.unwrap()).is_none());

        let events = crate::store::parse_billed_events(
            CURSOR,
            &json!({ "usageEventsDisplay": [{
                "timestamp": "1791691200000",
                "model": "claude-4.5",
                "conversationId": "conversation-a",
                "tokenUsage": {
                    "inputTokens": 100,
                    "cacheReadTokens": 900,
                    "cacheWriteTokens": 0,
                    "outputTokens": 40,
                    "totalCents": 125,
                },
            }]}),
        );
        assert_eq!(store.record_billed_events(&events).unwrap().new, 1);

        // The events are on 2026-10-11. A one-day period that ends today holds none of them, which
        // is a scanned engine of nothing rather than no history.
        let past = center
            .report(Some(&store), &settings, Some(1))
            .await
            .unwrap();
        let row = cursor_row(&past).expect("a store with events reports the engine");
        assert_eq!(row.status, "scanned");
        assert!(row.models.is_empty(), "nothing in this period");

        let all = center.report(Some(&store), &settings, None).await.unwrap();
        let row = cursor_row(&all).expect("the engine is reported");
        assert_eq!(row.status, "scanned");
        assert_eq!(row.models.len(), 1);
        assert_eq!(row.models[0].model, "claude-4.5");
        assert_eq!(row.models[0].input_tokens, 100);
        assert_eq!(row.models[0].cache_read_tokens, 900);
        assert_eq!(row.models[0].output_tokens, 40);
        // One source of cost for every engine: the price table, which prices nothing here, so the
        // tokens are reported as unpriced rather than costed from the account's own cents. That is
        // the same answer the day row and the model row give.
        assert!(row.models[0].estimated_cost.is_none());
        assert_eq!(row.models[0].unpriced_tokens, 1040);
        assert_eq!(row.days.len(), 1);
        assert_eq!(row.days[0].tokens, 1040);
        assert_eq!(row.days[0].estimated_cost, None);
    }

    /// An account the core has read is a history even when the read found no spend: the row is a
    /// scanned engine of nothing, which is a different state from an account never read at all.
    #[tokio::test]
    async fn an_account_that_was_read_and_reported_no_spend_is_a_scanned_engine_of_nothing() {
        let dir = crate::testing::TempDir::new();
        let center = UsageCenter::new(dir.path()).unwrap();
        let settings = crate::store::default_settings();
        let store = crate::store::Store::open(&dir.path().join("orbyn.db"), "epoch-a").unwrap();
        let cursor_row = |report: &UsageReport| {
            report
                .engines
                .iter()
                .find(|row| row.engine == CURSOR)
                .cloned()
        };

        assert!(cursor_row(&center.report(Some(&store), &settings, None).await.unwrap()).is_none());

        // One whole day of the account's history was read and the account billed nothing on it.
        let day = 1_791_676_800_000;
        store
            .record_account_report(CURSOR, day, day + 86_400_000 - 1, &[], day)
            .unwrap();

        let report = center.report(Some(&store), &settings, None).await.unwrap();
        let row = cursor_row(&report).expect("an account that was read is reported");
        assert_eq!(row.status, "scanned");
        assert!(row.models.is_empty(), "no spend on it");
        assert!(row.days.is_empty(), "and no day holds any");
    }

    #[tokio::test]
    async fn a_warm_up_stopped_by_quit_returns_and_leaves_the_cache_free() {
        let dir = crate::testing::TempDir::new();
        let center = UsageCenter::new(dir.path()).unwrap();
        let stop = tokio_util::sync::CancellationToken::new();
        stop.cancel();
        tokio::time::timeout(Duration::from_secs(10), center.warm(stop))
            .await
            .expect("a cancelled warm-up ends at once");
        // A request that arrives afterwards is not left waiting on the lock.
        assert!(center.cache.try_lock().is_ok());
    }

    fn seeded_history(files: usize) -> crate::testing::TempDir {
        let dir = crate::testing::TempDir::new();
        for index in 0..files {
            let folder = dir.path().join(format!("p{index}"));
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(
                folder.join("s.jsonl"),
                r#"{"timestamp":"2026-10-30T01:00:00Z","message":{"id":"m","model":"opus","usage":{"input_tokens":1,"output_tokens":1}}}"#,
            )
            .unwrap();
        }
        dir
    }

    #[test]
    fn scan_progress_rises_file_by_file_and_settles_at_the_total() {
        let dir = seeded_history(3);
        let progress = EngineProgress::default();
        assert_eq!(progress.snapshot(), (0, 0), "nothing counted before a scan");
        let mut seen = Vec::new();
        scan_root(
            Engine::Claude,
            dir.path(),
            &mut ScanCache::default(),
            None,
            &progress,
            &mut || seen.push(progress.snapshot()),
        );
        // The total is known once the files are listed, then each file is counted as it ends.
        assert_eq!(seen, [(1, 3), (2, 3), (3, 3)]);
        assert_eq!(progress.snapshot(), (3, 3));
    }

    #[test]
    fn a_progress_read_never_mixes_two_scans() {
        // A finished scan of 20 files, then a new scan clearing it: a read may see the old pair or
        // the cleared one, never `done` from the old scan beside the new `total`.
        let progress = Arc::new(EngineProgress::default());
        let writer = {
            let progress = progress.clone();
            std::thread::spawn(move || {
                for _ in 0..200_000 {
                    progress.set_total(20);
                    for _ in 0..20 {
                        progress.file_done();
                    }
                    progress.reset();
                }
            })
        };
        while !writer.is_finished() {
            let (done, total) = progress.snapshot();
            assert!(done <= total, "mixed pair {done}/{total}");
        }
        writer.join().unwrap();
    }

    #[test]
    fn a_folder_named_like_a_log_is_not_counted() {
        let dir = seeded_history(1);
        let progress = EngineProgress::default();
        let mut cache = ScanCache::default();
        std::fs::remove_dir_all(dir.path().join("p0")).unwrap();
        std::fs::create_dir_all(dir.path().join("p0/s.jsonl")).unwrap();
        // A folder named like a log is not listed, so the total is zero and nothing is left over.
        scan_root(
            Engine::Claude,
            dir.path(),
            &mut cache,
            None,
            &progress,
            &mut || {},
        );
        assert_eq!(progress.snapshot(), (0, 0));
    }

    #[tokio::test]
    async fn the_progress_read_never_waits_on_a_scan_and_a_second_read_joins_it() {
        let dir = crate::testing::TempDir::new();
        let (held_tx, held_rx) = std::sync::mpsc::channel::<()>();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let release_rx = Mutex::new(release_rx);
        let center = Arc::new(
            UsageCenter::new(dir.path())
                .unwrap()
                .with_scan_hold(Arc::new(move || {
                    held_tx.send(()).unwrap();
                    release_rx.lock().unwrap().recv().unwrap();
                })),
        );
        let settings = crate::store::default_settings();
        assert!(!center.scan_progress().running);
        let first = {
            let (center, settings) = (center.clone(), settings.clone());
            tokio::spawn(async move { center.report(None, &settings, None).await })
        };
        // The scan holds the cache lock and is parked; the progress read still answers.
        tokio::task::spawn_blocking(move || held_rx.recv().unwrap())
            .await
            .unwrap();
        let progress = center.scan_progress();
        assert!(progress.running);
        assert_eq!(progress.engines.len(), 3);
        // A refresh while it runs joins it.
        let second = {
            let (center, settings) = (center.clone(), settings.clone());
            tokio::spawn(async move {
                center.forget();
                center.report(None, &settings, None).await
            })
        };
        // Release the first scan only once the second read has joined it.
        center.joined.notified().await;
        release_tx.send(()).unwrap();
        first.await.unwrap().unwrap();
        second.await.unwrap().unwrap();
        assert_eq!(
            center.scans_started(),
            1,
            "the refresh joined, not rescanned"
        );
        let after = center.scan_progress();
        assert!(!after.running);
        assert!(
            after
                .engines
                .iter()
                .all(|engine| engine.files_done == engine.files_total)
        );
    }

    #[tokio::test]
    async fn a_second_scan_starts_every_engine_from_zero() {
        let dir = crate::testing::TempDir::new();
        let (held_tx, held_rx) = std::sync::mpsc::channel::<()>();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let release_rx = Mutex::new(release_rx);
        let calls = std::sync::atomic::AtomicU32::new(0);
        let center = Arc::new(
            UsageCenter::new(dir.path())
                .unwrap()
                .with_scan_hold(Arc::new(move || {
                    // The first scan runs through; the second parks here, before any engine is listed.
                    if calls.fetch_add(1, Ordering::Relaxed) > 0 {
                        held_tx.send(()).unwrap();
                        release_rx.lock().unwrap().recv().unwrap();
                    }
                })),
        );
        let settings = crate::store::default_settings();
        center.report(None, &settings, None).await.unwrap();
        // The first scan left a finished count on the last engine (as a scan of 20 files would).
        center.progress[2].set_total(20);
        for _ in 0..20 {
            center.progress[2].file_done();
        }
        center.forget();
        let second = {
            let (center, settings) = (center.clone(), settings.clone());
            tokio::spawn(async move { center.report(None, &settings, None).await })
        };
        tokio::task::spawn_blocking(move || held_rx.recv().unwrap())
            .await
            .unwrap();
        let during = center.scan_progress();
        assert!(during.running);
        assert!(
            during
                .engines
                .iter()
                .all(|engine| (engine.files_done, engine.files_total) == (0, 0)),
            "{:?}",
            during.engines
        );
        release_tx.send(()).unwrap();
        second.await.unwrap().unwrap();
    }
}
