//! The `engineering.usage` relay record: one per device, carrying daily per-engine
//! token and cost aggregates without local filesystem paths or secrets.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::merge::{Field, Record, Stamp};
use super::settings_record::{MAX_VALUE_BYTES, record_bytes};
pub use crate::util::local_device_name;
use crate::util::sanitize_text;

pub const ZONE: &str = "engineering.usage";
pub const RECORD_TYPE: &str = "usage_snapshot";
pub const MAX_RECORD_BYTES: usize = 256 * 1024;

const MAX_DEVICE_ID_LEN: usize = 64;
const MAX_DEVICE_NAME_LEN: usize = 128;
const MAX_SCANNED_AT_LEN: usize = 64;
const MAX_ENGINE_NAME_LEN: usize = 64;
const MAX_MODEL_LEN: usize = 128;
const MAX_TIER_LEN: usize = 32;
const MAX_TOP_LEVEL_FIELDS: usize = 32;
const MAX_ENGINES: usize = 32;
const MAX_ENTRIES_PER_ENGINE: usize = 20_000;

const FORBIDDEN_KEYS: &[&str] = &[
    "history_path",
    "api_key",
    "token",
    "secret",
    "password",
    "credential",
    "private_key",
    "vault_key",
    "access_token",
    "refresh_token",
    "session_token",
    "cookies",
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UsageDeviceSnapshot {
    pub device_id: String,
    pub device_name: String,
    pub os: String,
    pub scanned_at: String,
    pub engines: Vec<SyncedEngineUsage>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SyncedEngineUsage {
    pub engine: String,
    pub status: String,
    pub entries: Vec<SyncedUsageEntry>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SyncedUsageEntry {
    pub day: String,
    pub model: String,
    pub tier: String,
    /// Account/connection alias inside the engine family, when it is not the engine's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    /// Tokens reported without a token-type split.
    #[serde(default)]
    pub unknown: u64,
    /// Rate-card estimate for this entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_cost: Option<f64>,
    /// Provider-reported cost for this entry, separate from the estimate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_cost: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_currency: Option<String>,
}

/// Normalizes a raw identifier to lowercase ASCII `a-z0-9_-`, max 64 chars,
/// replacing invalid characters with `-` and falling back to `"device"`.
pub fn sanitize_device_id(raw: &str) -> String {
    let mapped: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else if c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = mapped.trim_matches('-');
    let truncated = if trimmed.len() > MAX_DEVICE_ID_LEN {
        &trimmed[..MAX_DEVICE_ID_LEN]
    } else {
        trimmed
    };
    let final_id = truncated.trim_matches('-');
    if final_id.is_empty() {
        "device".to_owned()
    } else {
        final_id.to_owned()
    }
}

/// Returns the normalized local OS label.
pub fn local_os() -> String {
    normalize_os(std::env::consts::OS).to_owned()
}

/// Exact UTF-8 byte length of the serialized top-level field map for `snapshot`.
pub fn serialized_bytes(snapshot: &UsageDeviceSnapshot) -> usize {
    let fields = build_fields_map(snapshot);
    serde_json::to_vec(&fields)
        .map(|bytes| bytes.len())
        .unwrap_or(usize::MAX)
}

/// Trims oldest `day` entries globally across engines (and drops engines whose
/// `entries` become empty unless `status == "no_history"`) until serialized field
/// map size fits within `max_bytes`.
pub fn fit_within_limit(snapshot: &mut UsageDeviceSnapshot, max_bytes: usize) {
    if snapshot.engines.len() > MAX_ENGINES {
        snapshot.engines.truncate(MAX_ENGINES);
    }
    if serialized_bytes(snapshot) <= max_bytes {
        return;
    }

    let days: Vec<String> = snapshot
        .engines
        .iter()
        .flat_map(|engine| engine.entries.iter().map(|entry| entry.day.clone()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();

    if !days.is_empty() {
        let mut lo = 1usize;
        let mut hi = days.len();
        let mut best = None;
        while lo <= hi {
            let mid = lo + (hi - lo) / 2;
            let cutoff = &days[mid - 1];
            let mut candidate = snapshot.clone();
            drop_days_through(&mut candidate, cutoff);
            if serialized_bytes(&candidate) <= max_bytes {
                best = Some(mid);
                hi = mid - 1;
            } else {
                lo = mid + 1;
            }
        }
        let drop_count = best.unwrap_or(days.len());
        drop_days_through(snapshot, &days[drop_count - 1]);
    }

    while serialized_bytes(snapshot) > max_bytes && !snapshot.engines.is_empty() {
        snapshot.engines.pop();
    }
}

fn drop_days_through(snapshot: &mut UsageDeviceSnapshot, cutoff_day: &str) {
    for engine in &mut snapshot.engines {
        engine
            .entries
            .retain(|entry| entry.day.as_str() > cutoff_day);
    }
    snapshot
        .engines
        .retain(|engine| !engine.entries.is_empty() || engine.status == "no_history");
}

/// Converts a snapshot into a relay `Record` with the five canonical top-level fields.
pub fn to_record(snapshot: &UsageDeviceSnapshot, stamp: Stamp) -> Record {
    build_fields_map(snapshot)
        .into_iter()
        .map(|(key, value)| {
            (
                key.to_owned(),
                Field {
                    value,
                    stamp: stamp.clone(),
                },
            )
        })
        .collect()
}

/// Parses and strictly validates a relay `Record` into a `UsageDeviceSnapshot`.
pub fn from_record(record: &Record) -> Option<UsageDeviceSnapshot> {
    if record.len() > MAX_TOP_LEVEL_FIELDS || record_bytes(record) > MAX_RECORD_BYTES {
        return None;
    }
    for (key, field) in record {
        if is_forbidden_key(key) {
            return None;
        }
        if matches!(
            key.as_str(),
            "device_id" | "device_name" | "os" | "scanned_at"
        ) && field.value.to_string().len() > MAX_VALUE_BYTES
        {
            return None;
        }
    }

    let device_id = record.get("device_id")?.value.as_str()?;
    if !is_valid_identifier(device_id, MAX_DEVICE_ID_LEN) {
        return None;
    }

    let device_name = record.get("device_name")?.value.as_str()?;
    if !is_valid_text(device_name, MAX_DEVICE_NAME_LEN) {
        return None;
    }

    let os = record.get("os")?.value.as_str()?;
    if !is_valid_os(os) {
        return None;
    }

    let scanned_at = record.get("scanned_at")?.value.as_str()?;
    if !is_valid_text(scanned_at, MAX_SCANNED_AT_LEN) {
        return None;
    }

    let engines_val = &record.get("engines")?.value;
    let engines_arr = engines_val.as_array()?;
    if engines_arr.len() > MAX_ENGINES {
        return None;
    }

    let mut engines = Vec::with_capacity(engines_arr.len());
    for item in engines_arr {
        engines.push(parse_engine(item)?);
    }

    let snapshot = UsageDeviceSnapshot {
        device_id: device_id.to_owned(),
        device_name: device_name.to_owned(),
        os: os.to_owned(),
        scanned_at: scanned_at.to_owned(),
        engines,
    };
    if serialized_bytes(&snapshot) > MAX_RECORD_BYTES {
        return None;
    }
    Some(snapshot)
}

fn build_fields_map(snapshot: &UsageDeviceSnapshot) -> BTreeMap<&'static str, Value> {
    let device_id = sanitize_device_id(&snapshot.device_id);
    let device_name = sanitize_text(&snapshot.device_name, MAX_DEVICE_NAME_LEN, "Orbyn device");
    let os = normalize_os(&snapshot.os).to_owned();
    let scanned_at = sanitize_text(&snapshot.scanned_at, MAX_SCANNED_AT_LEN, "");
    let engines: Vec<SyncedEngineUsage> = snapshot
        .engines
        .iter()
        .map(sanitize_engine_for_emit)
        .collect();

    let mut fields = BTreeMap::new();
    fields.insert("device_id", Value::String(device_id));
    fields.insert("device_name", Value::String(device_name));
    fields.insert("os", Value::String(os));
    fields.insert("scanned_at", Value::String(scanned_at));
    fields.insert(
        "engines",
        serde_json::to_value(engines).unwrap_or_else(|_| Value::Array(Vec::new())),
    );
    fields
}

fn sanitize_engine_for_emit(engine: &SyncedEngineUsage) -> SyncedEngineUsage {
    let name = sanitize_device_id(&engine.engine);
    let status = if engine.status == "no_history" {
        "no_history".to_owned()
    } else {
        "scanned".to_owned()
    };
    let entries = engine
        .entries
        .iter()
        .map(|entry| SyncedUsageEntry {
            day: strip_control(&entry.day),
            model: sanitize_text(&entry.model, MAX_MODEL_LEN, "unknown"),
            tier: sanitize_text(&entry.tier, MAX_TIER_LEN, "other"),
            account: entry
                .account
                .as_deref()
                .map(|account| sanitize_text(account, MAX_ENGINE_NAME_LEN, "unknown")),
            input: entry.input,
            output: entry.output,
            cache_read: entry.cache_read,
            cache_write: entry.cache_write,
            unknown: entry.unknown,
            estimated_cost: entry
                .estimated_cost
                .filter(|cost| cost.is_finite() && *cost >= 0.0),
            reported_cost: entry
                .reported_cost
                .filter(|cost| cost.is_finite() && *cost >= 0.0),
            reported_currency: entry
                .reported_currency
                .as_deref()
                .map(|currency| sanitize_text(currency, 16, "USD").to_ascii_uppercase()),
        })
        .collect();
    SyncedEngineUsage {
        engine: name,
        status,
        entries,
    }
}

fn parse_engine(value: &Value) -> Option<SyncedEngineUsage> {
    let obj = value.as_object()?;
    if obj.keys().any(|k| is_forbidden_key(k)) {
        return None;
    }

    let engine = obj.get("engine")?.as_str()?;
    if !is_valid_identifier(engine, MAX_ENGINE_NAME_LEN) {
        return None;
    }

    let status = obj.get("status")?.as_str()?;
    if !matches!(status, "scanned" | "no_history") {
        return None;
    }

    let entries_arr = obj.get("entries")?.as_array()?;
    if entries_arr.len() > MAX_ENTRIES_PER_ENGINE {
        return None;
    }

    let mut entries = Vec::with_capacity(entries_arr.len());
    for item in entries_arr {
        entries.push(parse_entry(item)?);
    }

    Some(SyncedEngineUsage {
        engine: engine.to_owned(),
        status: status.to_owned(),
        entries,
    })
}

fn parse_entry(value: &Value) -> Option<SyncedUsageEntry> {
    let obj = value.as_object()?;
    if obj.keys().any(|k| is_forbidden_key(k)) {
        return None;
    }

    let day = obj.get("day")?.as_str()?;
    if !is_valid_day(day) {
        return None;
    }

    let model = obj.get("model")?.as_str()?;
    if !is_valid_text(model, MAX_MODEL_LEN) {
        return None;
    }

    let tier = obj.get("tier")?.as_str()?;
    if !is_valid_text(tier, MAX_TIER_LEN) {
        return None;
    }

    let input = obj.get("input")?.as_u64()?;
    let output = obj.get("output")?.as_u64()?;
    let cache_read = obj.get("cache_read")?.as_u64()?;
    let cache_write = obj.get("cache_write")?.as_u64()?;

    let estimated_cost = match obj.get("estimated_cost") {
        None | Some(Value::Null) => None,
        Some(cost_val) => {
            let cost = cost_val.as_f64()?;
            if !cost.is_finite() || cost < 0.0 {
                return None;
            }
            Some(cost)
        }
    };

    let account = match obj.get("account") {
        None | Some(Value::Null) => None,
        Some(value) => {
            let account = value.as_str()?;
            if !is_valid_text(account, MAX_ENGINE_NAME_LEN) {
                return None;
            }
            Some(account.to_owned())
        }
    };

    let unknown = match obj.get("unknown") {
        None | Some(Value::Null) => 0,
        Some(value) => value.as_u64()?,
    };

    let reported_cost = match obj.get("reported_cost") {
        None | Some(Value::Null) => None,
        Some(cost_val) => {
            let cost = cost_val.as_f64()?;
            if !cost.is_finite() || cost < 0.0 {
                return None;
            }
            Some(cost)
        }
    };

    let reported_currency = match obj.get("reported_currency") {
        None | Some(Value::Null) => None,
        Some(value) => {
            let currency = value.as_str()?;
            if !is_valid_text(currency, 16) {
                return None;
            }
            Some(currency.to_ascii_uppercase())
        }
    };

    Some(SyncedUsageEntry {
        day: day.to_owned(),
        model: model.to_owned(),
        tier: tier.to_owned(),
        account,
        input,
        output,
        cache_read,
        cache_write,
        unknown,
        estimated_cost,
        reported_cost,
        reported_currency,
    })
}

fn is_forbidden_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    FORBIDDEN_KEYS.contains(&lower.as_str())
}

fn is_valid_identifier(value: &str, max_len: usize) -> bool {
    !value.is_empty()
        && value.len() <= max_len
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

fn is_valid_text(value: &str, max_chars: usize) -> bool {
    !value.trim().is_empty()
        && value.chars().count() <= max_chars
        && !value.chars().any(char::is_control)
}

fn is_valid_os(os: &str) -> bool {
    matches!(os, "macos" | "windows" | "linux" | "unknown")
}

fn normalize_os(os: &str) -> &'static str {
    match os {
        "macos" => "macos",
        "windows" => "windows",
        "linux" => "linux",
        _ => "unknown",
    }
}

fn is_valid_day(day: &str) -> bool {
    let bytes = day.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    if !bytes[..4].iter().all(u8::is_ascii_digit)
        || !bytes[5..7].iter().all(u8::is_ascii_digit)
        || !bytes[8..10].iter().all(u8::is_ascii_digit)
    {
        return false;
    }
    let Ok(month) = day[5..7].parse::<u8>() else {
        return false;
    };
    let Ok(day_num) = day[8..10].parse::<u8>() else {
        return false;
    };
    (1..=12).contains(&month) && (1..=31).contains(&day_num)
}

fn strip_control(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn stamp() -> Stamp {
        Stamp {
            wall_ms: 1_760_000_000_000,
            counter: 0,
            device: "0123456789abcdef".to_owned(),
        }
    }

    fn sample_entry(day: &str, model: &str) -> SyncedUsageEntry {
        SyncedUsageEntry {
            day: day.to_owned(),
            model: model.to_owned(),
            tier: "standard".to_owned(),
            account: None,
            input: 1200,
            output: 340,
            cache_read: 500,
            cache_write: 100,
            unknown: 0,
            estimated_cost: Some(0.042),
            reported_cost: None,
            reported_currency: None,
        }
    }

    fn sample_snapshot() -> UsageDeviceSnapshot {
        UsageDeviceSnapshot {
            device_id: "mac-studio".to_owned(),
            device_name: "Mac Studio".to_owned(),
            os: "macos".to_owned(),
            scanned_at: "2026-12-07T10:00:00Z".to_owned(),
            engines: vec![
                SyncedEngineUsage {
                    engine: "claude".to_owned(),
                    status: "scanned".to_owned(),
                    entries: vec![
                        sample_entry("2026-12-06", "claude-sonnet-4-5"),
                        sample_entry("2026-12-07", "claude-opus-4-1"),
                    ],
                },
                SyncedEngineUsage {
                    engine: "codex".to_owned(),
                    status: "no_history".to_owned(),
                    entries: Vec::new(),
                },
            ],
        }
    }

    #[test]
    fn round_trip_preserves_valid_snapshot_and_omits_forbidden_fields() {
        let snapshot = sample_snapshot();
        let record = to_record(&snapshot, stamp());

        assert_eq!(record.len(), 5);
        for key in ["device_id", "device_name", "os", "scanned_at", "engines"] {
            assert!(record.contains_key(key), "missing key {key}");
        }
        let serialized =
            serde_json::to_string(&record.values().map(|f| &f.value).collect::<Vec<_>>()).unwrap();
        assert!(!serialized.contains("history_path"));

        let parsed = from_record(&record).expect("valid record parses");
        assert_eq!(parsed, snapshot);
    }

    #[test]
    fn sanitize_device_id_normalizes_truncates_and_falls_back() {
        assert_eq!(
            sanitize_device_id("Anh's MacBook Pro!"),
            "anh-s-macbook-pro"
        );
        assert_eq!(sanitize_device_id("---My_PC-01---"), "my_pc-01");
        assert_eq!(sanitize_device_id(""), "device");
        assert_eq!(sanitize_device_id("!!!---!!!"), "device");
        assert_eq!(sanitize_device_id(&"A".repeat(80)), "a".repeat(64));
        assert_eq!(
            sanitize_device_id(&format!("{}!b", "a".repeat(63))),
            "a".repeat(63)
        );
    }

    #[test]
    fn local_os_and_device_name_are_valid() {
        let os = local_os();
        assert!(matches!(
            os.as_str(),
            "macos" | "windows" | "linux" | "unknown"
        ));
        let name = local_device_name();
        assert!(!name.trim().is_empty());
        assert!(!name.chars().any(char::is_control));
        assert!(!name.contains('/'));
        assert!(!name.contains('\\'));
    }

    #[test]
    fn fit_within_limit_drops_oldest_days_and_empty_scanned_engines_first() {
        let mut entries_claude = Vec::new();
        let mut entries_codex = Vec::new();
        for i in 1..=30 {
            let day = format!("2026-11-{i:02}");
            entries_claude.push(sample_entry(&day, "claude-sonnet-4-5-20250929-long-model"));
            if i <= 10 {
                entries_codex.push(sample_entry(&day, "gpt-5-codex"));
            }
        }
        let mut snapshot = UsageDeviceSnapshot {
            device_id: "workstation".to_owned(),
            device_name: "Workstation".to_owned(),
            os: "linux".to_owned(),
            scanned_at: "2026-12-07T10:00:00Z".to_owned(),
            engines: vec![
                SyncedEngineUsage {
                    engine: "claude".to_owned(),
                    status: "scanned".to_owned(),
                    entries: entries_claude,
                },
                SyncedEngineUsage {
                    engine: "codex".to_owned(),
                    status: "scanned".to_owned(),
                    entries: entries_codex,
                },
                SyncedEngineUsage {
                    engine: "muse".to_owned(),
                    status: "no_history".to_owned(),
                    entries: Vec::new(),
                },
            ],
        };

        let full_bytes = serialized_bytes(&snapshot);
        let target_bytes = full_bytes / 2;
        fit_within_limit(&mut snapshot, target_bytes);

        assert!(serialized_bytes(&snapshot) <= target_bytes);
        // `codex` only had days 1..=10, so once cutoff passes day 10 it becomes empty and is dropped,
        // while `no_history` (`muse`) is retained and `claude` keeps only the newest days.
        assert!(snapshot.engines.iter().any(|e| e.engine == "muse"));
        assert!(!snapshot.engines.iter().any(|e| e.engine == "codex"));
        let claude = snapshot
            .engines
            .iter()
            .find(|e| e.engine == "claude")
            .expect("claude stays");
        assert!(!claude.entries.is_empty());
        assert!(claude.entries.iter().any(|e| e.day == "2026-11-30"));
        assert!(!claude.entries.iter().any(|e| e.day == "2026-11-01"));
    }

    #[test]
    fn fit_within_limit_enforces_256_kib_budget() {
        let mut entries = Vec::new();
        for month in 1..=12 {
            for day in 1..=28 {
                for m in 0..10 {
                    entries.push(sample_entry(
                        &format!("2026-{month:02}-{day:02}"),
                        &format!("anthropic/claude-sonnet-4-5-variant-{m}-extra-model-name"),
                    ));
                }
            }
        }
        let mut snapshot = UsageDeviceSnapshot {
            device_id: "big-box".to_owned(),
            device_name: "Big Box".to_owned(),
            os: "macos".to_owned(),
            scanned_at: "2026-12-07T10:00:00Z".to_owned(),
            engines: vec![SyncedEngineUsage {
                engine: "claude".to_owned(),
                status: "scanned".to_owned(),
                entries,
            }],
        };

        assert!(serialized_bytes(&snapshot) > MAX_RECORD_BYTES);
        fit_within_limit(&mut snapshot, MAX_RECORD_BYTES);
        assert!(serialized_bytes(&snapshot) <= MAX_RECORD_BYTES);
        let record = to_record(&snapshot, stamp());
        assert!(record_bytes(&record) <= MAX_RECORD_BYTES);
        assert!(from_record(&record).is_some());
    }

    #[test]
    fn from_record_ignores_benign_unknown_metadata() {
        let mut record = to_record(&sample_snapshot(), stamp());
        record.insert(
            "schema_version".to_owned(),
            Field {
                value: json!(2),
                stamp: stamp(),
            },
        );
        let parsed = from_record(&record).expect("unknown benign metadata ignored");
        assert_eq!(parsed.device_id, "mac-studio");
    }

    #[test]
    fn from_record_rejects_malformed_and_forbidden_fields() {
        let base = to_record(&sample_snapshot(), stamp());

        // Missing or blank device_id
        let mut missing_id = base.clone();
        missing_id.remove("device_id");
        assert!(from_record(&missing_id).is_none());

        let mut blank_id = base.clone();
        blank_id.get_mut("device_id").unwrap().value = json!("   ");
        assert!(from_record(&blank_id).is_none());

        let mut bad_id = base.clone();
        bad_id.get_mut("device_id").unwrap().value = json!("../escape");
        assert!(from_record(&bad_id).is_none());

        // Control characters in strings
        let mut ctrl_name = base.clone();
        ctrl_name.get_mut("device_name").unwrap().value = json!("Mac\nBook");
        assert!(from_record(&ctrl_name).is_none());

        // Invalid OS
        let mut bad_os = base.clone();
        bad_os.get_mut("os").unwrap().value = json!("plan9");
        assert!(from_record(&bad_os).is_none());

        // Invalid status
        let mut bad_status = base.clone();
        bad_status.get_mut("engines").unwrap().value = json!([{
            "engine": "claude",
            "status": "hacked",
            "entries": []
        }]);
        assert!(from_record(&bad_status).is_none());

        // Invalid engine name
        let mut bad_engine = base.clone();
        bad_engine.get_mut("engines").unwrap().value = json!([{
            "engine": "../claude",
            "status": "scanned",
            "entries": []
        }]);
        assert!(from_record(&bad_engine).is_none());

        // Invalid day format
        let mut bad_day = base.clone();
        bad_day.get_mut("engines").unwrap().value = json!([{
            "engine": "claude",
            "status": "scanned",
            "entries": [{
                "day": "2026-13-01",
                "model": "m",
                "tier": "standard",
                "input": 1,
                "output": 2,
                "cache_read": 0,
                "cache_write": 0
            }]
        }]);
        assert!(from_record(&bad_day).is_none());

        // Negative cost
        let mut neg_cost = base.clone();
        neg_cost.get_mut("engines").unwrap().value = json!([{
            "engine": "claude",
            "status": "scanned",
            "entries": [{
                "day": "2026-12-07",
                "model": "m",
                "tier": "standard",
                "input": 1,
                "output": 2,
                "cache_read": 0,
                "cache_write": 0,
                "estimated_cost": -0.5
            }]
        }]);
        assert!(from_record(&neg_cost).is_none());

        // Non-numeric cost
        let mut str_cost = base.clone();
        str_cost.get_mut("engines").unwrap().value = json!([{
            "engine": "claude",
            "status": "scanned",
            "entries": [{
                "day": "2026-12-07",
                "model": "m",
                "tier": "standard",
                "input": 1,
                "output": 2,
                "cache_read": 0,
                "cache_write": 0,
                "estimated_cost": "NaN"
            }]
        }]);
        assert!(from_record(&str_cost).is_none());

        // Forbidden history_path at top level or nested
        let mut top_secret = base.clone();
        top_secret.insert(
            "history_path".to_owned(),
            Field {
                value: json!("~/.claude"),
                stamp: stamp(),
            },
        );
        assert!(from_record(&top_secret).is_none());

        let mut nested_secret = base.clone();
        nested_secret.get_mut("engines").unwrap().value = json!([{
            "engine": "claude",
            "status": "scanned",
            "history_path": "~/.claude",
            "entries": []
        }]);
        assert!(from_record(&nested_secret).is_none());

        // Unknown bloat over 256 KiB
        let mut bloated = base;
        bloated.insert(
            "bloat".to_owned(),
            Field {
                value: json!("x".repeat(MAX_RECORD_BYTES + 1)),
                stamp: stamp(),
            },
        );
        assert!(from_record(&bloated).is_none());
    }

    #[test]
    fn to_record_filters_non_finite_and_negative_costs() {
        let mut snap = sample_snapshot();
        let e0 = &mut snap.engines[0].entries;
        (e0[0].estimated_cost, e0[1].estimated_cost) = (Some(f64::NAN), Some(-1.0));
        e0[0].account = Some("a".repeat(MAX_ENGINE_NAME_LEN + 20));
        e0[1].account = Some("\x07\x08".to_owned());
        let parsed = from_record(&to_record(&snap, stamp())).expect("sanitized record is valid");
        let e = &parsed.engines[0].entries;
        assert_eq!((e[0].estimated_cost, e[1].estimated_cost), (None, None));
        assert_eq!(e[0].account, Some("a".repeat(MAX_ENGINE_NAME_LEN)));
        assert_eq!(e[1].account.as_deref(), Some("unknown"));
    }
}
