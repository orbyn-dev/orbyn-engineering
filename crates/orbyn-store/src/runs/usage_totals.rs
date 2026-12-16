//! Aggregated run usage totals grouped by engine, day, model, and tier.

use std::collections::BTreeMap;

use orbyn_contracts::ThreadUsage;
use rusqlite::OptionalExtension;
#[cfg(any(test, feature = "test-support"))]
use rusqlite::params;
use serde_json::Value;

use crate::Store;
use crate::error::Result;
#[cfg(any(test, feature = "test-support"))]
use crate::util::new_id;

/// Aggregated token usage from stored run usage records, grouped by engine, day, model, and tier.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunUsageTotal {
    pub engine: String,
    pub day: String,
    pub model: String,
    pub tier: String,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

#[derive(Clone, Debug)]
struct RunUsageRow {
    engine: String,
    day: String,
    model: String,
    tier: String,
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
}

fn resolve_usage_engine(raw_engine: &str, instance_drivers: &BTreeMap<String, String>) -> String {
    if raw_engine == "_local_acp" {
        "acp".to_owned()
    } else if let Some(driver) = instance_drivers.get(raw_engine) {
        driver.clone()
    } else {
        raw_engine.to_owned()
    }
}

fn normalize_tier(raw: &Value, sub: Option<&Value>) -> String {
    let speed = raw
        .get("speed")
        .and_then(Value::as_str)
        .or_else(|| sub.and_then(|obj| obj.get("speed")).and_then(Value::as_str));
    if speed.map(str::trim) == Some("fast") {
        return "fast".to_owned();
    }
    let name = raw
        .get("service_tier")
        .or_else(|| raw.get("serviceTier"))
        .and_then(Value::as_str)
        .or_else(|| {
            sub.and_then(|obj| obj.get("service_tier").or_else(|| obj.get("serviceTier")))
                .and_then(Value::as_str)
        })
        .map(str::trim)
        .filter(|value| !value.is_empty());
    match name {
        None | Some("default" | "auto") => "standard".to_owned(),
        Some(tier @ ("standard" | "fast" | "priority" | "batch" | "flex")) => tier.to_owned(),
        Some(_) => "other".to_owned(),
    }
}

fn non_empty_str(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn extract_usage_model(raw: &Value, thread_model: Option<&str>) -> String {
    non_empty_str(raw.get("model"))
        .or_else(|| non_empty_str(raw.get("modelId")))
        .or_else(|| non_empty_str(raw.get("model_id")))
        .or_else(|| non_empty_str(raw.pointer("/model/id")))
        .or_else(|| non_empty_str(raw.get("model/id")))
        .or_else(|| thread_model.map(str::trim).filter(|text| !text.is_empty()))
        .unwrap_or("unknown")
        .to_owned()
}

fn extract_usage_counters(
    raw: &Value,
    total_tokens: Option<u64>,
    codex_obj: Option<&Value>,
) -> (u64, u64, u64, u64) {
    let (mut input, output, cache_read, cache_write) = if let Some(obj) = codex_obj {
        let raw_in = obj.get("inputTokens").and_then(Value::as_u64).unwrap_or(0);
        let cached = obj
            .get("cachedInputTokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let output = obj.get("outputTokens").and_then(Value::as_u64).unwrap_or(0);
        let cache_write = obj
            .get("cacheWriteTokens")
            .or_else(|| obj.get("cache_write_input_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        (raw_in.saturating_sub(cached), output, cached, cache_write)
    } else if raw.get("input_tokens").is_some()
        || raw.get("output_tokens").is_some()
        || raw.get("cache_read_input_tokens").is_some()
        || raw.get("cache_creation_input_tokens").is_some()
    {
        (
            raw.get("input_tokens").and_then(Value::as_u64).unwrap_or(0),
            raw.get("output_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            raw.get("cache_read_input_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            raw.get("cache_creation_input_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        )
    } else if raw.get("inputTokens").is_some()
        || raw.get("outputTokens").is_some()
        || raw.get("cacheReadTokens").is_some()
        || raw.get("cachedInputTokens").is_some()
        || raw.get("cacheWriteTokens").is_some()
    {
        (
            raw.get("inputTokens").and_then(Value::as_u64).unwrap_or(0),
            raw.get("outputTokens").and_then(Value::as_u64).unwrap_or(0),
            raw.get("cacheReadTokens")
                .or_else(|| raw.get("cachedInputTokens"))
                .and_then(Value::as_u64)
                .unwrap_or(0),
            raw.get("cacheWriteTokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        )
    } else {
        (0, 0, 0, 0)
    };

    if input == 0 && output == 0 && cache_read == 0 && cache_write == 0 {
        let fallback = raw
            .get("used")
            .and_then(Value::as_u64)
            .filter(|&count| count > 0)
            .or_else(|| total_tokens.filter(|&count| count > 0));
        if let Some(total) = fallback {
            input = total;
        }
    }

    (input, output, cache_read, cache_write)
}

impl Store {
    /// Aggregates per-run token usage across stored runs, deduplicating Codex cumulative
    /// snapshots per `(thread_id, engine_session)` and mapping provider instances back to their
    /// base driver.
    pub fn run_usage_totals(&self, since: Option<&str>) -> Result<Vec<RunUsageTotal>> {
        let conn = self.reader();
        let instance_drivers: BTreeMap<String, String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'pref:provider_instances'",
                [],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .and_then(|text| {
                serde_json::from_str::<Vec<orbyn_contracts::ProviderInstance>>(&text).ok()
            })
            .unwrap_or_default()
            .into_iter()
            .map(|inst| {
                let driver = if inst.driver == "_local_acp" {
                    "acp".to_owned()
                } else {
                    inst.driver
                };
                (inst.id, driver)
            })
            .collect();

        let mut statement = conn.prepare(
            "SELECT r.thread_id, r.engine, r.engine_session, COALESCE(r.ended_at, r.started_at) AS at,
                    r.usage, t.model
             FROM runs r
             LEFT JOIN threads t ON t.id = r.thread_id
             WHERE r.usage IS NOT NULL
             ORDER BY r.rowid ASC",
        )?;
        let raw_rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<String>>(5)?,
            ))
        })?;

        let mut direct_rows: Vec<RunUsageRow> = Vec::new();
        let mut codex_by_session: BTreeMap<(String, String), RunUsageRow> = BTreeMap::new();
        let mut codex_sessionless_latest: BTreeMap<String, RunUsageRow> = BTreeMap::new();

        for row in raw_rows {
            let (thread_id, raw_engine, engine_session, at, usage_text, thread_model) = row?;
            let Ok(usage) = serde_json::from_str::<ThreadUsage>(&usage_text) else {
                continue;
            };
            let engine = resolve_usage_engine(&raw_engine, &instance_drivers);
            let day = at.get(..10).unwrap_or("unknown").to_owned();
            let model = extract_usage_model(&usage.raw, thread_model.as_deref());

            let codex_total = if engine == "codex" {
                usage.raw.pointer("/total")
            } else {
                None
            };
            let codex_last = if engine == "codex" {
                usage.raw.pointer("/last")
            } else {
                None
            };

            let (codex_obj, dedup_mode) = if engine == "codex" {
                if engine_session.is_some() && codex_total.is_some() {
                    (codex_total, Some(true))
                } else if codex_last.is_some() {
                    (codex_last, None)
                } else if codex_total.is_some() {
                    (codex_total, Some(false))
                } else {
                    (None, None)
                }
            } else {
                (None, None)
            };

            let tier = normalize_tier(&usage.raw, codex_obj);
            let (input, output, cache_read, cache_write) =
                extract_usage_counters(&usage.raw, usage.total_tokens, codex_obj);
            if input == 0 && output == 0 && cache_read == 0 && cache_write == 0 {
                continue;
            }

            let parsed = RunUsageRow {
                engine,
                day,
                model,
                tier,
                input,
                output,
                cache_read,
                cache_write,
            };
            match dedup_mode {
                Some(true) => {
                    if let Some(session) = engine_session {
                        codex_by_session.insert((thread_id, session), parsed);
                    }
                }
                Some(false) => {
                    codex_sessionless_latest.insert(thread_id, parsed);
                }
                None => {
                    direct_rows.push(parsed);
                }
            }
        }

        type RunUsageKey = (String, String, String, String);
        type TokenTuple = (u64, u64, u64, u64);
        let mut aggregated: BTreeMap<RunUsageKey, TokenTuple> = BTreeMap::new();
        for row in direct_rows
            .into_iter()
            .chain(codex_by_session.into_values())
            .chain(codex_sessionless_latest.into_values())
        {
            if since.is_some_and(|start| row.day.as_str() < start) {
                continue;
            }
            let entry = aggregated
                .entry((row.engine, row.day, row.model, row.tier))
                .or_insert((0, 0, 0, 0));
            entry.0 = entry.0.saturating_add(row.input);
            entry.1 = entry.1.saturating_add(row.output);
            entry.2 = entry.2.saturating_add(row.cache_read);
            entry.3 = entry.3.saturating_add(row.cache_write);
        }

        Ok(aggregated
            .into_iter()
            .map(
                |((engine, day, model, tier), (input, output, cache_read, cache_write))| {
                    RunUsageTotal {
                        engine,
                        day,
                        model,
                        tier,
                        input,
                        output,
                        cache_read,
                        cache_write,
                    }
                },
            )
            .collect())
    }

    /// Inserts a completed run with `usage` at a caller-supplied timestamp for tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn insert_completed_run_usage(
        &self,
        thread_id: &str,
        engine: &str,
        engine_session: Option<&str>,
        ended_at: &str,
        usage: &ThreadUsage,
    ) {
        let id = new_id();
        let usage_json = serde_json::to_string(usage).unwrap();
        self.writer()
            .execute(
                "INSERT INTO runs (id, thread_id, engine, engine_session, state, owner_epoch, started_at, ended_at, usage)
                 VALUES (?1, ?2, ?3, ?4, 'completed', ?5, ?6, ?6, ?7)",
                params![id, thread_id, engine, engine_session, self.epoch, ended_at, usage_json],
            )
            .unwrap();
    }
}
