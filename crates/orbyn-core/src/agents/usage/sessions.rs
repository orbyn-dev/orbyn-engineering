//! Per-session usage: the session's request rows grouped by thread, with current context
//! occupancy and cumulative usage as two separate readings. Nothing is inferred as zero: a
//! thread that has runs but no reported usage reads Unknown, while a thread that has not
//! started is a measured zero.

use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts::{UsageSessionPage, UsageSessionRow};

use super::UsageCenter;
use super::summarize::period_start;
use crate::error::Result;
use crate::store::{Store, StoredUsageRequest};

fn sum_known(
    rows: &[StoredUsageRequest],
    pick: impl Fn(&StoredUsageRequest) -> Option<u64>,
) -> Option<u64> {
    let mut total: Option<u64> = None;
    for row in rows {
        if let Some(value) = pick(row) {
            total = Some(total.unwrap_or(0).saturating_add(value));
        }
    }
    total
}

fn parse_seconds(at: &str) -> Option<f64> {
    time::OffsetDateTime::parse(at, &time::format_description::well_known::Rfc3339)
        .ok()
        .map(|at| at.unix_timestamp_nanos() as f64 / 1_000_000_000.0)
}

fn joined(values: BTreeSet<String>) -> Option<String> {
    let list: Vec<String> = values
        .into_iter()
        .filter(|value| !value.trim().is_empty())
        .collect();
    (!list.is_empty()).then(|| list.join(", "))
}

impl UsageCenter {
    /// Per-session readings for the period, or one thread when `thread` is set. A selected
    /// thread with no runs reads a measured zero; a thread with runs but no request-level
    /// usage reads Unknown rather than zero.
    pub fn session_page(
        &self,
        store: &Store,
        days: Option<u32>,
        thread: Option<&str>,
    ) -> Result<UsageSessionPage> {
        let since = days.map(period_start);
        let effective = store.effective_usage_requests(since.as_deref())?;
        let raw = store.usage_requests_since(since.as_deref())?;
        let runs: BTreeMap<String, (i64, String)> = store
            .thread_run_counts_since(since.as_deref())?
            .into_iter()
            .map(|(id, count, last)| (id, (count, last)))
            .collect();

        let mut run_thread: BTreeMap<String, String> = BTreeMap::new();
        let mut groups: BTreeMap<String, Vec<StoredUsageRequest>> = BTreeMap::new();
        let mut unattributed = 0usize;
        for row in effective
            .into_iter()
            .filter(|row| row.operation == "billable")
        {
            let Some(run) = row.run.clone() else {
                unattributed += 1;
                continue;
            };
            let thread_id = if let Some(id) = run_thread.get(&run) {
                id.clone()
            } else {
                let Ok(record) = store.run(&run) else {
                    unattributed += 1;
                    continue;
                };
                run_thread.insert(run, record.thread_id.clone());
                record.thread_id
            };
            if let Some(only) = thread
                && thread_id != only
            {
                continue;
            }
            groups.entry(thread_id).or_default().push(row);
        }
        if let Some(only) = thread {
            if !groups.contains_key(only) && store.thread(only).is_ok() {
                groups.entry(only.to_owned()).or_default();
            }
        } else {
            // Threads with runs but no request rows belong in the list too: they read Unknown,
            // never a measured zero.
            for id in runs.keys() {
                groups.entry(id.clone()).or_default();
            }
        }

        // Decode speed from runs whose cumulative snapshots bound a decode window: the output
        // delta between the first and last snapshot over the time between them. Single-frame
        // calls carry no timing evidence and stay Unknown.
        let mut snapshots: BTreeMap<String, Vec<(i64, f64, u64)>> = BTreeMap::new();
        for row in &raw {
            if row.operation != "billable" || row.semantics != "cumulative" {
                continue;
            }
            if let (Some(run), Some(output), Some(at)) = (
                row.run.as_deref(),
                row.output_tokens,
                parse_seconds(&row.at),
            ) {
                snapshots
                    .entry(run.to_owned())
                    .or_default()
                    .push((row.id, at, output));
            }
        }
        let mut timed_runs: BTreeMap<String, (u64, f64)> = BTreeMap::new();
        for (run, mut list) in snapshots {
            list.sort_by_key(|(id, _, _)| *id);
            let (Some(first), Some(last)) = (list.first(), list.last()) else {
                continue;
            };
            if last.0 == first.0 {
                continue;
            }
            let seconds = last.1 - first.1;
            if seconds > 0.0 {
                timed_runs.insert(run, (last.2.saturating_sub(first.2), seconds));
            }
        }

        let mut sessions: Vec<UsageSessionRow> = Vec::new();
        let mut coverage: BTreeSet<String> = BTreeSet::new();
        let mut overlaps = false;
        let mut unknown_split_total = 0u32;
        let mut unknown_sessions = 0usize;
        for (thread_id, rows) in groups {
            let Ok(info) = store.thread(&thread_id) else {
                continue;
            };
            let context = store.usage(&thread_id).ok().flatten();
            let context_used = context.as_ref().and_then(|usage| usage.total_tokens);
            let context_window = context.as_ref().and_then(|usage| usage.context_window);
            let context_percent = context_used.zip(context_window).and_then(|(used, window)| {
                (window > 0).then(|| (used as f64 / window as f64) * 100.0)
            });
            let bot = rows.iter().find_map(|row| row.bot.clone()).or_else(|| {
                store
                    .crew_task_for_worker(&thread_id)
                    .ok()
                    .flatten()
                    .map(|(_, run)| run.member)
            });
            if rows.is_empty() {
                let started = runs.get(&thread_id).filter(|(count, _)| *count > 0);
                let (measured_zero, unknown, last_at) = if let Some((_, last)) = started {
                    unknown_sessions += 1;
                    (false, true, last.clone())
                } else if thread == Some(thread_id.as_str()) {
                    (true, false, info.updated_at.clone())
                } else {
                    continue;
                };
                sessions.push(UsageSessionRow {
                    thread_id,
                    project_id: info.project_id,
                    title: info.title,
                    bot,
                    engine: info.engine,
                    account: String::new(),
                    session: None,
                    turns: measured_zero.then_some(0),
                    steps: measured_zero.then_some(0),
                    cumulative_tokens: measured_zero.then_some(0),
                    uncached_input_tokens: None,
                    cache_read_tokens: None,
                    cache_write_tokens: None,
                    output_tokens: None,
                    cache_hit: None,
                    unknown_requests: 0,
                    speed_tokens_per_second: None,
                    context_used_tokens: context_used,
                    context_window_tokens: context_window,
                    context_percent,
                    last_at,
                    measured_zero,
                    unknown,
                });
                continue;
            }

            let mut turns: BTreeSet<&str> = BTreeSet::new();
            let mut harnesses: BTreeSet<String> = BTreeSet::new();
            let mut accounts: BTreeSet<String> = BTreeSet::new();
            let mut sessions_seen: BTreeSet<String> = BTreeSet::new();
            let mut unknown_requests = 0u32;
            let mut last_at = String::new();
            let mut timed_output = 0u64;
            let mut timed_seconds = 0.0f64;
            for row in &rows {
                if let Some(run) = row.run.as_deref() {
                    turns.insert(run);
                    if let Some((output, seconds)) = timed_runs.get(run) {
                        timed_output = timed_output.saturating_add(*output);
                        timed_seconds += *seconds;
                    }
                }
                harnesses.insert(row.harness.clone());
                accounts.insert(row.account.clone());
                if let Some(session) = &row.session {
                    sessions_seen.insert(session.clone());
                }
                if row.input_tokens.is_none() {
                    unknown_requests += 1;
                }
                if row.at > last_at {
                    last_at.clone_from(&row.at);
                }
                if matches!(
                    row.overlap.as_str(),
                    "unreconciled" | "included_in_parent" | "includes_children"
                ) {
                    overlaps = true;
                }
            }
            unknown_split_total = unknown_split_total.saturating_add(unknown_requests);
            let cumulative = sum_known(&rows, |row| row.total_tokens);
            let unknown = cumulative.is_none();
            if unknown {
                unknown_sessions += 1;
            }
            let mut read = 0u64;
            let mut denom = 0u64;
            let mut read_known = false;
            for row in &rows {
                let Some(cache_read) = row.cache_read_tokens else {
                    continue;
                };
                let effective = row.prompt_tokens.or_else(|| {
                    row.input_tokens.map(|input| {
                        input
                            .saturating_add(cache_read)
                            .saturating_add(row.cache_write_tokens.unwrap_or(0))
                    })
                });
                let Some(effective) = effective else {
                    continue;
                };
                read_known = true;
                read = read.saturating_add(cache_read);
                denom = denom.saturating_add(effective);
            }
            let cache_hit = (read_known && denom > 0).then(|| read as f64 / denom as f64);
            let speed = (timed_seconds > 0.0).then(|| timed_output as f64 / timed_seconds);
            sessions.push(UsageSessionRow {
                thread_id,
                project_id: info.project_id,
                title: info.title,
                bot,
                engine: joined(harnesses).unwrap_or_else(|| info.engine.clone()),
                account: joined(accounts).unwrap_or_default(),
                session: joined(sessions_seen),
                turns: Some(u32::try_from(turns.len()).unwrap_or(u32::MAX)),
                steps: Some(u32::try_from(rows.len()).unwrap_or(u32::MAX)),
                cumulative_tokens: cumulative,
                uncached_input_tokens: sum_known(&rows, |row| row.input_tokens),
                cache_read_tokens: sum_known(&rows, |row| row.cache_read_tokens),
                cache_write_tokens: sum_known(&rows, |row| row.cache_write_tokens),
                output_tokens: sum_known(&rows, |row| row.output_tokens),
                cache_hit,
                unknown_requests,
                speed_tokens_per_second: speed,
                context_used_tokens: context_used,
                context_window_tokens: context_window,
                context_percent,
                last_at,
                measured_zero: false,
                unknown,
            });
        }
        sessions.sort_by(|left, right| {
            right
                .last_at
                .cmp(&left.last_at)
                .then_with(|| left.title.cmp(&right.title))
        });
        if unattributed > 0 {
            coverage.insert(format!(
                "{unattributed} billable requests have no run or thread attribution and are not listed by session."
            ));
        }
        if overlaps {
            coverage.insert(
                "Cumulative usage is per session: a parent total may include a worker's usage. Do not add rows together where overlap is Unreconciled; each request counts once."
                    .to_owned(),
            );
        }
        if unknown_split_total > 0 {
            coverage.insert(format!(
                "{unknown_split_total} billable requests have an unknown token split; cumulative tokens include a reported total, and cache hit covers only the known rows."
            ));
        }
        if unknown_sessions > 0 {
            coverage.insert(
                "A session with runs but no reported usage reads Unknown; a session with no runs is a measured zero. They are different states."
                    .to_owned(),
            );
        }
        if sessions.iter().any(|session| {
            session.steps.unwrap_or(0) > 0 && session.speed_tokens_per_second.is_none()
        }) {
            coverage.insert(
                "Speed is measured from the first and last cumulative snapshot of a run; single-frame calls show Unknown rather than a guessed rate."
                    .to_owned(),
            );
        }
        if !sessions.is_empty() {
            coverage.insert(
                "Context occupancy is the thread's current prompt fill and is separate from cumulative usage; an absent reading stays Unknown."
                    .to_owned(),
            );
        }
        Ok(UsageSessionPage {
            sessions,
            coverage: coverage.into_iter().collect(),
        })
    }
}
