//! Per-run and cumulative per-thread token usage recording and aggregation.

use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts::ThreadUsage;
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::Value;

use super::lifecycle::guard_active;
use crate::Store;
use crate::error::{CoreError, Result};

/// Cumulative token counts aggregated across the runs of a thread.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CumulativeTokens {
    pub tokens_in: Option<u64>,
    pub tokens_out: Option<u64>,
    pub tokens_cached: Option<u64>,
    pub tokens_total: Option<u64>,
}

/// How one stream reading affects the billable total, independently of the live gauge.
pub enum RunUsageUpdate<'a> {
    Keep,
    Set(std::borrow::Cow<'a, ThreadUsage>),
    /// A replay can invalidate an earlier, provisional context reading.
    ClearIf(fn(&ThreadUsage) -> bool),
}

fn clear_run_usage_if(
    tx: &Transaction<'_>,
    run_id: &str,
    matches: impl FnOnce(&ThreadUsage) -> bool,
) -> Result<()> {
    let text: Option<String> = tx
        .prepare_cached("SELECT usage FROM runs WHERE id = ?1")?
        .query_row([run_id], |row| row.get(0))?;
    if let Some(text) = text
        && matches(&serde_json::from_str(&text)?)
    {
        tx.prepare_cached("UPDATE runs SET usage = NULL WHERE id = ?1")?
            .execute([run_id])?;
    }
    Ok(())
}

impl Store {
    pub fn record_usage(&self, run_id: &str, usage: &ThreadUsage) -> Result<()> {
        self.record_usage_with_summary(run_id, usage, None)
    }

    /// Keep the live thread reading and its optional, distinct run total in one write.
    pub fn record_usage_with_summary(
        &self,
        run_id: &str,
        usage: &ThreadUsage,
        summary: Option<&ThreadUsage>,
    ) -> Result<()> {
        let text = serde_json::to_string(usage)?;
        let summary = summary.map(serde_json::to_string).transpose()?;
        self.commit(|tx, _| {
            let guard = guard_active(tx, &self.epoch, run_id)?;
            tx.execute(
                "UPDATE threads SET usage = ?2 WHERE id = ?1",
                params![guard.thread_id, text],
            )?;
            tx.execute(
                "UPDATE runs SET usage = ?2 WHERE id = ?1",
                params![run_id, summary.as_deref().unwrap_or(&text)],
            )?;
            Ok(())
        })
    }

    /// Apply a provider request and its deduplicated run total under one ownership check.
    /// A supplied gauge also updates the thread and publishes a matching event. Billing-only
    /// readings leave the previous gauge and the thread event stream alone.
    pub fn record_stream_usage<'a>(
        &self,
        run_id: &str,
        request: Option<&crate::NewUsageRequest>,
        gauge: Option<&ThreadUsage>,
        summarize: impl FnOnce(Option<bool>) -> RunUsageUpdate<'a>,
    ) -> Result<()> {
        self.commit(|tx, appended| {
            let guard = guard_active(tx, &self.epoch, run_id)?;
            let inserted = request
                .map(|row| self.insert_usage_request(tx, row))
                .transpose()?;
            match summarize(inserted) {
                RunUsageUpdate::Keep => {}
                RunUsageUpdate::Set(total) => {
                    tx.prepare_cached("UPDATE runs SET usage = ?2 WHERE id = ?1")?
                        .execute(params![run_id, serde_json::to_string(total.as_ref())?])?;
                }
                RunUsageUpdate::ClearIf(matches) => clear_run_usage_if(tx, run_id, matches)?,
            }
            if let Some(gauge) = gauge {
                tx.prepare_cached("UPDATE threads SET usage = ?2 WHERE id = ?1")?
                    .execute(params![guard.thread_id, serde_json::to_string(gauge)?])?;
                crate::insert_event(
                    tx,
                    appended,
                    &guard.thread_id,
                    Some(run_id),
                    &orbyn_contracts::AgUiEvent::Custom {
                        name: "usage".into(),
                        value: serde_json::to_value(gauge)?,
                    },
                )?;
            }
            Ok(())
        })
    }

    /// Clear a provisional reading only if the current run still holds that kind of usage.
    pub fn clear_run_usage_if(
        &self,
        run_id: &str,
        matches: impl FnOnce(&ThreadUsage) -> bool,
    ) -> Result<()> {
        self.commit(|tx, _| {
            guard_active(tx, &self.epoch, run_id)?;
            clear_run_usage_if(tx, run_id, matches)
        })
    }

    /// Record a live reading already billed to an earlier run, under the active run guard.
    pub fn record_thread_usage_only(&self, run_id: &str, usage: &ThreadUsage) -> Result<()> {
        let text = serde_json::to_string(usage)?;
        self.commit(|tx, _| {
            let guard = guard_active(tx, &self.epoch, run_id)?;
            tx.execute(
                "UPDATE threads SET usage = ?2 WHERE id = ?1",
                params![guard.thread_id, text],
            )?;
            Ok(())
        })
    }

    /// Updates only `threads.usage`, leaving `runs.usage` untouched.
    pub fn set_thread_usage(&self, thread_id: &str, usage: Option<&ThreadUsage>) -> Result<()> {
        let text = usage.map(serde_json::to_string).transpose()?;
        self.commit(|tx, _| {
            let changed = tx.execute(
                "UPDATE threads SET usage = ?2 WHERE id = ?1",
                params![thread_id, text],
            )?;
            if changed == 0 {
                return Err(CoreError::NotFound("thread".into()));
            }
            Ok(())
        })
    }

    /// Records `usage` on the run row only, leaving `threads.usage` untouched.
    pub fn record_run_usage_only(&self, run_id: &str, usage: &ThreadUsage) -> Result<()> {
        let text = serde_json::to_string(usage)?;
        self.commit(|tx, _| {
            guard_active(tx, &self.epoch, run_id)?;
            tx.execute(
                "UPDATE runs SET usage = ?2 WHERE id = ?1",
                params![run_id, text],
            )?;
            Ok(())
        })
    }

    /// Cumulative token counts across all runs on `thread_id` that recorded usage.
    pub fn thread_cumulative_tokens(&self, thread_id: &str) -> Result<CumulativeTokens> {
        let conn = self.reader();
        let mut statement = conn.prepare(
            "SELECT engine, engine_session, usage FROM runs
             WHERE thread_id = ?1 AND usage IS NOT NULL
             ORDER BY rowid ASC",
        )?;
        let mut rows = statement.query([thread_id])?;
        let mut acc = ThreadTokenAcc::default();
        while let Some(row) = rows.next()? {
            let engine: String = row.get(0)?;
            let engine_session: Option<String> = row.get(1)?;
            let raw: String = row.get(2)?;
            if let Ok(usage) = serde_json::from_str::<ThreadUsage>(&raw) {
                acc.push(&engine, engine_session, &usage);
            }
        }
        Ok(acc.finish())
    }

    /// Batch cumulative token counts for `thread_ids`, keyed by `thread_id`.
    pub fn threads_cumulative_tokens(
        &self,
        thread_ids: &[String],
    ) -> Result<BTreeMap<String, CumulativeTokens>> {
        if thread_ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        let mut unique: Vec<&str> = Vec::with_capacity(thread_ids.len());
        let mut seen = BTreeSet::new();
        for id in thread_ids {
            if seen.insert(id.as_str()) {
                unique.push(id.as_str());
            }
        }
        let conn = self.reader();
        let mut accs: BTreeMap<String, ThreadTokenAcc> = BTreeMap::new();
        for chunk in unique.chunks(500) {
            let marks = vec!["?"; chunk.len()].join(",");
            let mut statement = conn.prepare(&format!(
                "SELECT thread_id, engine, engine_session, usage FROM runs
                 WHERE thread_id IN ({marks}) AND usage IS NOT NULL
                 ORDER BY rowid ASC"
            ))?;
            let mut rows = statement.query(rusqlite::params_from_iter(chunk.iter().copied()))?;
            while let Some(row) = rows.next()? {
                let thread_id: String = row.get(0)?;
                let engine: String = row.get(1)?;
                let engine_session: Option<String> = row.get(2)?;
                let raw: String = row.get(3)?;
                if let Ok(usage) = serde_json::from_str::<ThreadUsage>(&raw) {
                    accs.entry(thread_id)
                        .or_default()
                        .push(&engine, engine_session, &usage);
                }
            }
        }
        Ok(accs
            .into_iter()
            .map(|(thread_id, acc)| (thread_id, acc.finish()))
            .collect())
    }

    pub fn usage(&self, thread_id: &str) -> Result<Option<ThreadUsage>> {
        let text: Option<String> = self
            .reader()
            .query_row(
                "SELECT usage FROM threads WHERE id = ?1",
                [thread_id],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| CoreError::NotFound("thread".into()))?;
        Ok(text.and_then(|text| serde_json::from_str(&text).ok()))
    }

    /// Run count and latest run start per thread since a UTC day, for the session breakdown.
    /// Threads with no runs in the window are absent.
    pub fn thread_run_counts_since(
        &self,
        since: Option<&str>,
    ) -> Result<Vec<(String, i64, String)>> {
        let conn = self.reader();
        let mut statement = conn.prepare(
            "SELECT thread_id, COUNT(*), MAX(started_at) FROM runs
             WHERE (?1 IS NULL OR started_at >= ?1) GROUP BY thread_id",
        )?;
        let rows = statement
            .query_map([since], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
}

fn add_opt_u64(acc: &mut Option<u64>, val: Option<u64>) {
    if let Some(val) = val {
        *acc = Some(acc.unwrap_or(0).saturating_add(val));
    }
}

fn add_tokens(acc: &mut CumulativeTokens, delta: CumulativeTokens) {
    add_opt_u64(&mut acc.tokens_in, delta.tokens_in);
    add_opt_u64(&mut acc.tokens_out, delta.tokens_out);
    add_opt_u64(&mut acc.tokens_cached, delta.tokens_cached);
    add_opt_u64(&mut acc.tokens_total, delta.tokens_total);
}

fn extract_run_tokens(engine: &str, usage: &ThreadUsage) -> CumulativeTokens {
    let raw = &usage.raw;
    if engine == "codex" && raw.pointer("/total").is_some() {
        return CumulativeTokens {
            tokens_in: raw.pointer("/total/inputTokens").and_then(Value::as_u64),
            tokens_out: raw.pointer("/total/outputTokens").and_then(Value::as_u64),
            tokens_cached: raw
                .pointer("/total/cachedInputTokens")
                .and_then(Value::as_u64),
            tokens_total: raw
                .pointer("/total/totalTokens")
                .and_then(Value::as_u64)
                .or(usage.total_tokens),
        };
    }
    if raw.get("input_tokens").is_some() || raw.get("output_tokens").is_some() {
        let in_key = raw.get("input_tokens").and_then(Value::as_u64);
        let cache_read = raw.get("cache_read_input_tokens").and_then(Value::as_u64);
        let cache_creation = raw
            .get("cache_creation_input_tokens")
            .and_then(Value::as_u64);
        let tokens_cached = match (cache_read, cache_creation) {
            (None, None) => None,
            _ => Some(
                cache_read
                    .unwrap_or(0)
                    .saturating_add(cache_creation.unwrap_or(0)),
            ),
        };
        let tokens_in = if in_key.is_some() || tokens_cached.is_some() {
            Some(
                in_key
                    .unwrap_or(0)
                    .saturating_add(tokens_cached.unwrap_or(0)),
            )
        } else {
            None
        };
        let tokens_out = raw.get("output_tokens").and_then(Value::as_u64);
        let tokens_total = usage.total_tokens.or_else(|| {
            Some(
                tokens_in
                    .unwrap_or(0)
                    .saturating_add(tokens_out.unwrap_or(0)),
            )
        });
        return CumulativeTokens {
            tokens_in,
            tokens_out,
            tokens_cached,
            tokens_total,
        };
    }
    if raw.get("inputTokens").is_some() || raw.get("outputTokens").is_some() {
        let in_key = raw.get("inputTokens").and_then(Value::as_u64);
        let tokens_out = raw.get("outputTokens").and_then(Value::as_u64);
        let cache_read = raw.get("cacheReadTokens").and_then(Value::as_u64);
        let cache_write = raw.get("cacheWriteTokens").and_then(Value::as_u64);
        let tokens_cached = match (cache_read, cache_write) {
            (None, None) => None,
            _ => Some(
                cache_read
                    .unwrap_or(0)
                    .saturating_add(cache_write.unwrap_or(0)),
            ),
        };
        let disjoint = raw
            .get("inputAccounting")
            .or_else(|| raw.get("input_accounting"))
            .and_then(Value::as_str)
            == Some("disjoint");
        let tokens_in = if disjoint {
            if in_key.is_some() || tokens_cached.is_some() {
                Some(
                    in_key
                        .unwrap_or(0)
                        .saturating_add(tokens_cached.unwrap_or(0)),
                )
            } else {
                None
            }
        } else {
            in_key
        };
        let tokens_total = usage.total_tokens.or_else(|| {
            Some(
                tokens_in
                    .unwrap_or(0)
                    .saturating_add(tokens_out.unwrap_or(0)),
            )
        });
        return CumulativeTokens {
            tokens_in,
            tokens_out,
            tokens_cached,
            tokens_total,
        };
    }
    CumulativeTokens {
        tokens_in: None,
        tokens_out: None,
        tokens_cached: None,
        tokens_total: usage.total_tokens,
    }
}

#[derive(Default)]
struct ThreadTokenAcc {
    sum: CumulativeTokens,
    codex_by_session: BTreeMap<String, CumulativeTokens>,
    codex_sessionless_latest: Option<CumulativeTokens>,
}

impl ThreadTokenAcc {
    fn push(&mut self, engine: &str, engine_session: Option<String>, usage: &ThreadUsage) {
        if engine == "codex" {
            if let Some(session) = engine_session
                && usage.raw.pointer("/total").is_some()
            {
                self.codex_by_session
                    .insert(session, extract_run_tokens(engine, usage));
                return;
            }
            if usage.raw.pointer("/last").is_some() {
                let last_in = usage
                    .raw
                    .pointer("/last/inputTokens")
                    .and_then(Value::as_u64);
                let last_out = usage
                    .raw
                    .pointer("/last/outputTokens")
                    .and_then(Value::as_u64);
                let last_cached = usage
                    .raw
                    .pointer("/last/cachedInputTokens")
                    .and_then(Value::as_u64);
                let last_total = usage
                    .raw
                    .pointer("/last/totalTokens")
                    .and_then(Value::as_u64)
                    .or_else(|| match (last_in, last_out) {
                        (Some(i), Some(o)) => Some(i.saturating_add(o)),
                        _ => None,
                    })
                    .or(usage.total_tokens);
                add_tokens(
                    &mut self.sum,
                    CumulativeTokens {
                        tokens_in: last_in,
                        tokens_out: last_out,
                        tokens_cached: last_cached,
                        tokens_total: last_total,
                    },
                );
                return;
            }
            if usage.raw.pointer("/total").is_some() {
                self.codex_sessionless_latest = Some(extract_run_tokens(engine, usage));
                return;
            }
        }
        add_tokens(&mut self.sum, extract_run_tokens(engine, usage));
    }

    fn finish(mut self) -> CumulativeTokens {
        for tokens in self.codex_by_session.into_values() {
            add_tokens(&mut self.sum, tokens);
        }
        if let Some(tokens) = self.codex_sessionless_latest {
            add_tokens(&mut self.sum, tokens);
        }
        self.sum
    }
}
