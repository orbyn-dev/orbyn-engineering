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

mod decode;

fn joined(values: BTreeSet<String>) -> Option<String> {
    let list: Vec<String> = values
        .into_iter()
        .filter(|value| !value.trim().is_empty())
        .collect();
    (!list.is_empty()).then(|| list.join(", "))
}

fn add_known(total: &mut Option<u64>, value: Option<u64>) {
    if let Some(value) = value {
        *total = Some(total.unwrap_or(0).saturating_add(value));
    }
}

#[derive(Default)]
struct SessionAccum {
    steps: u32,
    harnesses: BTreeSet<String>,
    accounts: BTreeSet<String>,
    sessions_seen: BTreeSet<String>,
    turns: BTreeSet<String>,
    bot: Option<String>,
    unknown_requests: u32,
    last_at: String,
    overlaps: bool,
    cumulative: Option<u64>,
    input: Option<u64>,
    cache_read: Option<u64>,
    cache_write: Option<u64>,
    output: Option<u64>,
    read: u64,
    denom: u64,
    read_known: bool,
    timed_output: u64,
    timed_seconds: f64,
}

impl SessionAccum {
    fn add(&mut self, row: &StoredUsageRequest, timed: Option<(u64, f64)>) {
        self.steps = self.steps.saturating_add(1);
        self.harnesses.insert(row.harness.clone());
        self.accounts.insert(row.account.clone());
        if let Some(session) = &row.session {
            self.sessions_seen.insert(session.clone());
        }
        if row.input_tokens.is_none() {
            self.unknown_requests = self.unknown_requests.saturating_add(1);
        }
        if row.at > self.last_at {
            self.last_at.clone_from(&row.at);
        }
        if matches!(
            row.overlap.as_str(),
            "unreconciled" | "included_in_parent" | "includes_children"
        ) {
            self.overlaps = true;
        }
        if let Some(run) = row.run.as_deref() {
            self.turns.insert(run.to_owned());
        }
        if let Some((output, seconds)) = timed {
            self.timed_output = self.timed_output.saturating_add(output);
            self.timed_seconds += seconds;
        }
        if self.bot.is_none() {
            self.bot.clone_from(&row.bot);
        }
        add_known(&mut self.cumulative, row.total_tokens);
        add_known(&mut self.input, row.input_tokens);
        add_known(&mut self.cache_read, row.cache_read_tokens);
        add_known(&mut self.cache_write, row.cache_write_tokens);
        add_known(&mut self.output, row.output_tokens);
        if let Some(cache_read) = row.cache_read_tokens {
            let effective = row.prompt_tokens.or_else(|| {
                row.input_tokens.map(|input| {
                    input
                        .saturating_add(cache_read)
                        .saturating_add(row.cache_write_tokens.unwrap_or(0))
                })
            });
            if let Some(effective) = effective {
                self.read_known = true;
                self.read = self.read.saturating_add(cache_read);
                self.denom = self.denom.saturating_add(effective);
            }
        }
    }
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
        let runs: BTreeMap<String, (i64, String)> = store
            .thread_run_counts_since(since.as_deref())?
            .into_iter()
            .map(|(id, count, last)| (id, (count, last)))
            .collect();

        let timing = decode::windows(store, since.as_deref())?;
        let mut run_thread: BTreeMap<String, String> = BTreeMap::new();
        let mut groups: BTreeMap<String, SessionAccum> = BTreeMap::new();
        let mut unattributed = 0usize;
        for row in store.effective_usage_requests_iter(since.as_deref()) {
            let row = row?;
            if row.operation != "billable" {
                continue;
            }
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
            let timed = timing.get(&row.id).copied();
            groups.entry(thread_id).or_default().add(&row, timed);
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

        let mut sessions: Vec<UsageSessionRow> = Vec::new();
        let mut coverage: BTreeSet<String> = BTreeSet::new();
        let mut overlaps = false;
        let mut unknown_split_total = 0u32;
        let mut unknown_sessions = 0usize;
        for (thread_id, accum) in groups {
            let Ok(info) = store.thread(&thread_id) else {
                continue;
            };
            let context = match store.usage(&thread_id) {
                Ok(usage) => usage,
                Err(crate::error::CoreError::NotFound(_)) => continue,
                Err(error) => return Err(error),
            };
            let context_used = context.as_ref().and_then(super::context_tokens);
            let context_window = context.as_ref().and_then(|usage| usage.context_window);
            let context_percent = context_used
                .zip(context_window.filter(|&window| window > 0))
                .map(|(used, window)| (used as f64 / window as f64) * 100.0);
            let bot = match accum.bot.clone() {
                Some(bot) => Some(bot),
                None => store
                    .crew_task_for_worker(&thread_id)?
                    .map(|(_, run)| run.member),
            };
            if accum.steps == 0 {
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

            let SessionAccum {
                steps,
                harnesses,
                accounts,
                sessions_seen,
                turns,
                bot: _,
                unknown_requests,
                last_at,
                overlaps: thread_overlaps,
                cumulative,
                input,
                cache_read,
                cache_write,
                output,
                read,
                denom,
                read_known,
                timed_output,
                timed_seconds,
            } = accum;
            if thread_overlaps {
                overlaps = true;
            }
            unknown_split_total = unknown_split_total.saturating_add(unknown_requests);
            let unknown = cumulative.is_none();
            if unknown {
                unknown_sessions += 1;
            }
            let cache_hit = if read_known && denom > 0 {
                Some(read as f64 / denom as f64)
            } else {
                None
            };
            let speed = if timed_seconds > 0.0 {
                Some(timed_output as f64 / timed_seconds)
            } else {
                None
            };
            sessions.push(UsageSessionRow {
                thread_id,
                project_id: info.project_id,
                title: info.title,
                bot,
                engine: joined(harnesses).unwrap_or_else(|| info.engine.clone()),
                account: joined(accounts).unwrap_or_default(),
                session: joined(sessions_seen),
                turns: Some(u32::try_from(turns.len()).unwrap_or(u32::MAX)),
                steps: Some(steps),
                cumulative_tokens: cumulative,
                uncached_input_tokens: input,
                cache_read_tokens: cache_read,
                cache_write_tokens: cache_write,
                output_tokens: output,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Admission, NewProject, NewThread, NewUsageRequest};
    use crate::testing::TempDir;

    #[test]
    fn harness_context_excludes_repeated_prompts() {
        let (dir, store, id) = usage_thread();
        let center = UsageCenter::new(dir.path()).unwrap();
        let usage = orbyn_contracts::ThreadUsage {
            total_tokens: Some(270),
            context_window: Some(500),
            raw: serde_json::json!({"schema":"orbyn-harness-usage-v1","context_used_tokens":150}),
        };
        store.set_thread_usage(&id, Some(&usage)).unwrap();
        let page = center.session_page(&store, None, Some(&id)).unwrap();
        assert_eq!(page.sessions[0].context_used_tokens, Some(150));
        assert_eq!(page.sessions[0].context_percent, Some(30.0));
    }

    fn usage_thread() -> (TempDir, Store, String) {
        let dir = TempDir::new();
        let store = Store::open(&dir.path().join("store.sqlite3"), "test").unwrap();
        let project = store
            .add_project(NewProject {
                path: dir.path().to_str().unwrap(),
                name: "p",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        store.trust_project(&project.id, "test").unwrap();
        let thread = store
            .create_thread(NewThread {
                project_id: project.id,
                title: "t".into(),
                engine: "codex".into(),
                model: None,
                cwd: dir.path().to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        (dir, store, thread.id)
    }

    fn row(key: &str, run: &str, at: &str, semantics: &str, out: u64) -> NewUsageRequest {
        NewUsageRequest {
            request_key: key.into(),
            account: "acct".into(),
            harness: "codex".into(),
            run: Some(run.into()),
            at: at.into(),
            day: "2026-06-01".into(),
            evidence: "direct".into(),
            activity: "turn".into(),
            tier: "standard".into(),
            input_tokens: Some(10),
            output_tokens: Some(out),
            total_tokens: Some(10 + out),
            semantics: semantics.into(),
            operation: "billable".into(),
            overlap: "none".into(),
            ..Default::default()
        }
    }

    #[test]
    fn decode_speed_requires_a_continuous_counter_in_one_attempt() {
        let (dir, store, thread_id) = usage_thread();
        let run = store
            .admit_run(Admission {
                thread_id: &thread_id,
                prompt: "measure",
                actor: "t",
            })
            .unwrap();
        let center = UsageCenter::new(dir.path()).unwrap();
        let speed = || {
            center
                .session_page(&store, None, Some(&thread_id))
                .unwrap()
                .sessions[0]
                .speed_tokens_per_second
        };
        let snapshot = |second: u32, attempt: u32, output: u64| {
            let mut request = row(
                &format!("sample-{second}"),
                &run.id,
                &format!("2026-06-01T00:01:{second:02}Z"),
                "cumulative",
                output,
            );
            request.attempt = attempt;
            assert!(store.record_usage_request(&request).unwrap());
        };
        // Single observations from other counters in the same run must stay isolated.
        for (key, account, harness, session) in [
            ("other-account", "different", "codex", None),
            ("other-harness", "acct", "other", None),
            ("other-session", "acct", "codex", Some("session")),
        ] {
            let mut sample = row(key, &run.id, "2026-06-01T00:00:00Z", "cumulative", 0);
            sample.account = account.into();
            sample.harness = harness.into();
            sample.session = session.map(str::to_owned);
            assert!(store.record_usage_request(&sample).unwrap());
        }
        snapshot(0, 0, 10);
        assert_eq!(speed(), None, "different counters cannot form a window");
        snapshot(1, 1, 100);
        assert_eq!(
            speed(),
            None,
            "one snapshot per attempt cannot measure speed"
        );
        snapshot(2, 1, 30);
        assert_eq!(speed(), None, "a reset is not a measured zero");
        snapshot(3, 1, 120);
        assert_eq!(speed(), None, "a recovered counter still spans a reset");
        snapshot(4, 2, 5);
        snapshot(5, 2, 25);
        assert_eq!(
            speed(),
            Some(20.0),
            "only the continuous attempt contributes"
        );
    }

    #[test]
    fn multi_row_run_counts_decode_timing_window_once_per_run() {
        let (dir, store, thread_id) = usage_thread();
        let run1 = store
            .admit_run(Admission {
                thread_id: &thread_id,
                prompt: "r1",
                actor: "t",
            })
            .unwrap();
        store
            .finish_run(&run1.id, orbyn_contracts::RunState::Completed, None)
            .unwrap();
        let run2 = store
            .admit_run(Admission {
                thread_id: &thread_id,
                prompt: "r2",
                actor: "t",
            })
            .unwrap();

        // Run 1: cumulative window 100 tok / 10s (= 10 tok/s) plus 3 extra increment billable rows.
        store
            .record_usage_request(&row(
                "r1-c1",
                &run1.id,
                "2026-06-01T00:00:00Z",
                "cumulative",
                0,
            ))
            .unwrap();
        store
            .record_usage_request(&row(
                "r1-c2",
                &run1.id,
                "2026-06-01T00:00:10Z",
                "cumulative",
                100,
            ))
            .unwrap();
        for idx in 0..3 {
            store
                .record_usage_request(&row(
                    &format!("r1-inc-{idx}"),
                    &run1.id,
                    &format!("2026-06-01T00:00:0{}Z", idx + 1),
                    "increment",
                    5,
                ))
                .unwrap();
        }
        // Run 2: cumulative window 100 tok / 1s (= 100 tok/s).
        store
            .record_usage_request(&row(
                "r2-c1",
                &run2.id,
                "2026-06-01T00:00:20Z",
                "cumulative",
                0,
            ))
            .unwrap();
        store
            .record_usage_request(&row(
                "r2-c2",
                &run2.id,
                "2026-06-01T00:00:21Z",
                "cumulative",
                100,
            ))
            .unwrap();

        let page = UsageCenter::new(dir.path())
            .unwrap()
            .session_page(&store, None, Some(&thread_id))
            .unwrap();
        let speed = page.sessions[0].speed_tokens_per_second.unwrap();
        let expected = 200.0 / 11.0;
        assert!(
            (speed - expected).abs() < 1e-6,
            "expected {expected} tok/s (each run summed once), got {speed}"
        );
    }

    #[test]
    fn session_page_propagates_crew_worker_lookup_store_errors() {
        let dir = TempDir::new();
        let db_path = dir.path().join("s.sqlite3");
        let store = Store::open(&db_path, "test").unwrap();
        let project = store
            .add_project(NewProject {
                path: dir.path().to_str().unwrap(),
                name: "p",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let thread = store
            .create_thread(NewThread {
                project_id: project.id,
                title: "t".into(),
                engine: "codex".into(),
                model: None,
                cwd: dir.path().to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch("DROP TABLE crew_runs").unwrap();

        let err = UsageCenter::new(dir.path())
            .unwrap()
            .session_page(&store, None, Some(&thread.id))
            .expect_err("crew_runs store failure must propagate from session_page");
        assert!(
            matches!(err, crate::error::CoreError::Store(_)),
            "expected store error, got {err:?}"
        );
    }
}
