//! Scheduled tasks and the webhook delivery log.

use orbyn_contracts::{Run, ScheduledTask, TaskRun, Thread, WebhookDelivery};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::error::{CoreError, Result};
use crate::{AuditRecord, Store, insert_audit, run_row};

/// A task's delivery log keeps this many rows.
const MAX_DELIVERIES: i64 = 200;
/// A task's run history keeps this many rows.
const MAX_TASK_RUNS: i64 = 50;

/// Save and firing must commit against the same target that the caller validated.
pub(crate) fn check_task_target(tx: &Transaction<'_>, bound: &Thread) -> Result<()> {
    let tree = bound.worktree.as_ref();
    let matches: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM threads WHERE id = ?1 AND project_id = ?2
                 AND cwd = ?3 AND worktree_path IS ?4 AND worktree_branch IS ?5 AND worktree_base IS ?6)",
        params![
            bound.id,
            bound.project_id,
            bound.cwd,
            tree.map(|w| &w.path),
            tree.map(|w| &w.branch),
            tree.map(|w| &w.base)
        ],
        |row| row.get(0),
    )?;
    if !matches {
        return Err(CoreError::NotFound("thread".into()));
    }
    Ok(())
}

fn checkout(thread: &Thread) -> serde_json::Value {
    serde_json::json!({"cwd": thread.cwd, "worktree": thread.worktree})
}

fn changed() -> CoreError {
    CoreError::Stale("The scheduled checkout changed. Choose the task's target again.".into())
}

/// No matching row means the task was deleted or retargeted. A matching
/// row with a NULL checkout predates pinning or creates a new thread per run.
fn saved_checkout(conn: &Connection, task: &ScheduledTask) -> Result<Option<Option<String>>> {
    Ok(conn
        .query_row(
            "SELECT target_checkout FROM scheduled_tasks WHERE id = ?1
             AND json_extract(task, '$.project_id') = ?2 AND json_extract(task, '$.thread_id') IS ?3",
            params![task.id, task.project_id, task.thread_id],
            |row| row.get(0),
        )
        .optional()?)
}

fn check_pin(saved: Option<String>, bound: &Thread) -> Result<()> {
    if let Some(text) = saved
        && serde_json::from_str::<serde_json::Value>(&text)? != checkout(bound)
    {
        return Err(changed());
    }
    Ok(())
}

pub(crate) fn check_project_trusted(conn: &Connection, project: &str) -> Result<()> {
    if !conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM projects WHERE id = ?1 AND trusted = 1 AND removed_at IS NULL)",
        [project],
        |row| row.get::<_, bool>(0),
    )? {
        return Err(CoreError::FolderUntrusted);
    }
    Ok(())
}

pub(crate) fn check_task_checkout(
    conn: &Connection,
    task: &ScheduledTask,
    bound: &Thread,
) -> Result<()> {
    if task.project_id != bound.project_id
        || task.thread_id.as_ref().is_some_and(|id| id != &bound.id)
    {
        return Err(changed());
    }
    check_project_trusted(conn, &task.project_id)?;
    check_pin(saved_checkout(conn, task)?.ok_or_else(changed)?, bound)
}

fn audit_task_row(tx: &Transaction<'_>, actor: &str, action: &str, id: &str) -> Result<()> {
    let record = AuditRecord {
        actor: actor.to_owned(),
        action: action.to_owned(),
        target: id.to_owned(),
        decision: None,
        source: "user".into(),
        thread_id: None,
        run_id: None,
        detail: serde_json::Value::Null,
    };
    insert_audit(tx, &record).map(|_| ())
}

impl Store {
    pub fn check_task_checkout(&self, task: &ScheduledTask, bound: &Thread) -> Result<()> {
        check_task_checkout(&self.reader(), task, bound)
    }

    /// Fixtures can seed pre-pinning tasks and move the clock without editing a target.
    #[cfg(any(test, feature = "test-support"))]
    pub fn save_task(
        &self,
        task: &ScheduledTask,
        next_run: Option<i64>,
        secret: Option<&str>,
    ) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "INSERT INTO scheduled_tasks (id, task, next_run_at, secret) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (id) DO UPDATE SET task = excluded.task, next_run_at = excluded.next_run_at,
                    secret = COALESCE(excluded.secret, secret)",
                params![task.id, serde_json::to_string(task)?, next_run, secret],
            )?;
            Ok(())
        })
    }

    pub fn save_task_with_target(
        &self,
        task: &ScheduledTask,
        next_run: Option<i64>,
        secret: Option<&str>,
        bound: Option<&Thread>,
    ) -> Result<()> {
        self.save_task_checked(task, next_run, secret, bound, None, None)
    }

    /// A create expects no row. An edit expects exactly the task read before
    /// validating the request, including its original thread, even on a rebind.
    pub fn save_task_checked(
        &self,
        task: &ScheduledTask,
        next_run: Option<i64>,
        secret: Option<&str>,
        bound: Option<&Thread>,
        original: Option<&ScheduledTask>,
        audit_actor: Option<&str>,
    ) -> Result<()> {
        if task.thread_id.as_deref() != bound.map(|thread| thread.id.as_str()) {
            return Err(CoreError::NotFound("thread".into()));
        }
        let text = serde_json::to_string(task)?;
        self.commit(|tx, _| {
            let saved: Option<(String, Option<String>)> = tx
                .query_row(
                    "SELECT task, target_checkout FROM scheduled_tasks WHERE id = ?1",
                    [&task.id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let pin = match (saved, original) {
                (None, None) => None,
                (Some((json, pin)), Some(old))
                    if old.project_id == task.project_id
                        && serde_json::from_str::<ScheduledTask>(&json)? == *old =>
                {
                    if old.thread_id == task.thread_id {
                        pin
                    } else {
                        None
                    }
                }
                _ => return Err(changed()),
            };
            if let Some(thread) = bound {
                if task.project_id != thread.project_id {
                    return Err(CoreError::NotFound("thread".into()));
                }
                check_project_trusted(tx, &task.project_id)?;
                check_task_target(tx, thread)?;
                check_pin(pin, thread)?;
            }
            let checkout = bound.map(|thread| checkout(thread).to_string());
            tx.execute(
                "INSERT INTO scheduled_tasks (id, task, next_run_at, secret, target_checkout)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (id) DO UPDATE SET task = excluded.task,
                    next_run_at = excluded.next_run_at,
                    secret = COALESCE(excluded.secret, secret),
                    target_checkout = excluded.target_checkout",
                params![task.id, text, next_run, secret, checkout],
            )?;
            audit_actor.map_or(Ok(()), |a| audit_task_row(tx, a, "task.save", &task.id))
        })
    }

    /// Pausing or resuming edits only the clock. Never recreate a deleted task
    /// without its pin, or replace a concurrent edit with an earlier snapshot.
    pub fn set_task_enabled(
        &self,
        task: &ScheduledTask,
        next: Option<i64>,
    ) -> Result<ScheduledTask> {
        self.commit(|tx, _| {
            let text: String = tx
                .query_row(
                    "SELECT task FROM scheduled_tasks WHERE id = ?1",
                    [&task.id],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or_else(|| CoreError::NotFound("scheduled task".into()))?;
            let mut current: ScheduledTask = serde_json::from_str(&text)?;
            if current.schedule != task.schedule || current.thread_id != task.thread_id {
                return Err(changed());
            }
            current.enabled = task.enabled;
            current.next_run_at.clone_from(&task.next_run_at);
            tx.execute(
                "UPDATE scheduled_tasks SET task = ?2, next_run_at = ?3 WHERE id = ?1",
                params![task.id, serde_json::to_string(&current)?, next],
            )?;
            Ok(current)
        })
    }

    pub fn task(&self, id: &str) -> Result<ScheduledTask> {
        let text: String = self
            .reader()
            .query_row(
                "SELECT task FROM scheduled_tasks WHERE id = ?1",
                [id],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| CoreError::NotFound("scheduled task".into()))?;
        Ok(serde_json::from_str(&text)?)
    }

    pub fn tasks(&self) -> Result<Vec<ScheduledTask>> {
        let conn = self.reader();
        let mut statement = conn.prepare("SELECT task FROM scheduled_tasks ORDER BY id")?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        rows.map(|text| Ok(serde_json::from_str(&text?)?)).collect()
    }

    pub fn due_tasks(&self, now: i64) -> Result<Vec<ScheduledTask>> {
        let conn = self.reader();
        let mut statement =
            conn.prepare("SELECT task, next_run_at FROM scheduled_tasks WHERE next_run_at <= ?1")?;
        let rows = statement.query_map([now], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<i64>>(1)?))
        })?;
        rows.map(|row| {
            let (text, next) = row?;
            let mut task: ScheduledTask = serde_json::from_str(&text)?;
            // The indexed column is the due slot's authority; a writer (or a test seed) may
            // have moved it without editing the task copy. Keep the claim and anchor on it.
            task.next_run_at = next.map(crate::util::format_unix);
            Ok(task)
        })
        .collect()
    }

    /// Claims a due clock slot by moving `next_run_at` from `expected` to `next` in one write.
    /// A second pass, a replayed tick or a restart after an enqueue sees the moved value and
    /// returns `false`, so one due slot can enqueue at most once. `None` marks an event task whose
    /// stale clock value is being cleared.
    pub fn claim_task_slot(&self, id: &str, expected: i64, next: Option<i64>) -> Result<bool> {
        self.commit(|tx, _| {
            let text: Option<String> = tx
                .query_row(
                    "SELECT task FROM scheduled_tasks WHERE id = ?1 AND next_run_at = ?2",
                    params![id, expected],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(text) = text else {
                return Ok(false);
            };
            // Keep the JSON copy and the indexed column in step: a crash after the claim but
            // before the firing's save must leave the next slot readable and never the old one.
            let mut task: ScheduledTask = serde_json::from_str(&text)?;
            task.next_run_at = next.map(crate::util::format_unix);
            let claimed = tx.execute(
                "UPDATE scheduled_tasks SET task = ?3, next_run_at = ?4
                 WHERE id = ?1 AND next_run_at = ?2",
                params![id, expected, serde_json::to_string(&task)?, next],
            )?;
            Ok(claimed == 1)
        })
    }

    /// Settle a firing without replacing a concurrent edit, pause or clock claim.
    /// An absent row means the person deleted the task while the firing was in progress.
    pub fn record_task_status(&self, id: &str, status: &str, ran_at: Option<&str>) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "UPDATE scheduled_tasks SET task = json_set(task,
                     '$.last_status', ?2,
                     '$.last_run_at', COALESCE(?3, json_extract(task, '$.last_run_at')))
                 WHERE id = ?1",
                params![id, status, ran_at],
            )?;
            Ok(())
        })
    }

    /// Claim the observed follow-up before waiting for engine limits or queuing any work.
    pub fn claim_follow_up(&self, task: &ScheduledTask, run_id: &str) -> Result<bool> {
        self.commit(|tx, _| {
            let changed = tx.execute(
                "UPDATE scheduled_tasks SET task = json_set(task, '$.after_run', ?2)
                 WHERE id = ?1 AND json_extract(task, '$.enabled') = 1
                   AND json_extract(task, '$.schedule.kind') = 'after_thread'
                   AND json_extract(task, '$.schedule.after_thread') = ?3
                   AND json_extract(task, '$.after_run') IS ?4
                   AND json_extract(task, '$.project_id') = ?5
                   AND EXISTS (SELECT 1 FROM threads WHERE id = ?3 AND project_id = ?5)",
                params![
                    task.id,
                    run_id,
                    task.schedule.after_thread,
                    task.after_run,
                    task.project_id
                ],
            )?;
            Ok(changed == 1)
        })
    }

    /// A thread's newest run, active or ended.
    pub fn latest_run(&self, thread_id: &str) -> Result<Option<Run>> {
        Ok(self
            .reader()
            .query_row(
                "SELECT id, thread_id, state, error, started_at, ended_at FROM runs
                 WHERE thread_id = ?1 ORDER BY started_at DESC, id DESC LIMIT 1",
                [thread_id],
                run_row,
            )
            .optional()?)
    }

    pub fn delete_task(&self, id: &str) -> Result<()> {
        self.delete_task_impl(id, None)
    }

    pub fn delete_task_audited(&self, id: &str, actor: &str) -> Result<()> {
        self.delete_task_impl(id, Some(actor))
    }

    fn delete_task_impl(&self, id: &str, actor: Option<&str>) -> Result<()> {
        self.commit(|tx, _| {
            if tx.execute("DELETE FROM scheduled_tasks WHERE id = ?1", [id])? == 0 {
                return Err(CoreError::NotFound("scheduled task".into()));
            }
            actor.map_or(Ok(()), |a| audit_task_row(tx, a, "task.delete", id))
        })
    }

    pub fn set_task_token_audited(&self, id: &str, digest: &str, actor: &str) -> Result<()> {
        self.commit(|tx, _| {
            let sql = "UPDATE scheduled_tasks SET token_sha256 = ?2 WHERE id = ?1";
            if tx.execute(sql, params![id, digest])? == 0 {
                return Err(CoreError::NotFound("scheduled task".into()));
            }
            audit_task_row(tx, actor, "task.rotate_token", id)
        })
    }

    /// The token digest and shared secret a request is checked against.
    pub fn task_keys(&self, id: &str) -> Result<(Option<String>, Option<String>)> {
        self.reader()
            .query_row(
                "SELECT token_sha256, secret FROM scheduled_tasks WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| CoreError::NotFound("scheduled task".into()))
    }

    pub fn record_delivery(
        &self,
        delivery: &WebhookDelivery,
        dedupe_key: Option<&str>,
        received: i64,
    ) -> Result<()> {
        let text = serde_json::to_string(delivery)?;
        self.commit(|tx, _| {
            tx.execute(
                "INSERT INTO webhook_deliveries (id, task_id, delivery, dedupe_key, received_unix)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![delivery.id, delivery.task_id, text, dedupe_key, received],
            )?;
            tx.execute(
                "DELETE FROM webhook_deliveries WHERE task_id = ?1 AND id NOT IN
                    (SELECT id FROM webhook_deliveries WHERE task_id = ?1
                     ORDER BY received_unix DESC, id DESC LIMIT ?2)",
                params![delivery.task_id, MAX_DELIVERIES],
            )?;
            Ok(())
        })
    }

    /// True when an accepted delivery with this key landed since `since`.
    pub fn seen_delivery(&self, task_id: &str, key: &str, since: i64) -> Result<bool> {
        Ok(self.reader().query_row(
            "SELECT EXISTS (SELECT 1 FROM webhook_deliveries
             WHERE task_id = ?1 AND dedupe_key = ?2 AND received_unix >= ?3)",
            params![task_id, key, since],
            |row| row.get(0),
        )?)
    }

    pub fn deliveries(&self, task_id: &str) -> Result<Vec<WebhookDelivery>> {
        let conn = self.reader();
        let mut statement = conn.prepare(
            "SELECT delivery FROM webhook_deliveries WHERE task_id = ?1
             ORDER BY received_unix DESC, id DESC",
        )?;
        let rows = statement.query_map([task_id], |row| row.get::<_, String>(0))?;
        rows.map(|text| Ok(serde_json::from_str(&text?)?)).collect()
    }

    /// Notes a firing before it starts, so its time is not later than any run it
    /// creates. Returns the row to `finish_task_run` once the outcome is known.
    pub fn begin_task_run(&self, task_id: &str, source: &str) -> Result<String> {
        let id = crate::util::new_id();
        self.record_task_row(&id, task_id, source, None, "starting", None)?;
        Ok(id)
    }

    /// Settles a firing begun with `begin_task_run`: `started` with its thread, or
    /// `refused` with the reason.
    pub fn finish_task_run(
        &self,
        id: &str,
        thread_id: Option<&str>,
        queued_id: Option<&str>,
        status: &str,
        error: Option<&str>,
    ) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "UPDATE task_runs SET thread_id = ?2, queued_id = ?3, status = ?4, error = ?5
                 WHERE id = ?1",
                params![id, thread_id, queued_id, status, error],
            )?;
            Ok(())
        })
    }

    /// Notes one finished firing. `status` is `started`, `refused` or `skipped`.
    pub fn record_task_run(
        &self,
        task_id: &str,
        source: &str,
        thread_id: Option<&str>,
        status: &str,
        error: Option<&str>,
    ) -> Result<()> {
        self.record_task_row(
            &crate::util::new_id(),
            task_id,
            source,
            thread_id,
            status,
            error,
        )
    }

    fn record_task_row(
        &self,
        id: &str,
        task_id: &str,
        source: &str,
        thread_id: Option<&str>,
        status: &str,
        error: Option<&str>,
    ) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "INSERT INTO task_runs (id, task_id, source, started_at, started_unix,
                    thread_id, status, error)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    id,
                    task_id,
                    source,
                    crate::util::now(),
                    crate::util::unix_now(),
                    thread_id,
                    status,
                    error
                ],
            )?;
            tx.execute(
                "DELETE FROM task_runs WHERE task_id = ?1 AND id NOT IN
                    (SELECT id FROM task_runs WHERE task_id = ?1
                     ORDER BY started_unix DESC, rowid DESC LIMIT ?2)",
                params![task_id, MAX_TASK_RUNS],
            )?;
            Ok(())
        })
    }

    /// The latest run linked to each queued prompt carries its outcome and
    /// original admission destination, including across preparation retries.
    pub fn task_runs(&self, task_id: &str) -> Result<Vec<TaskRun>> {
        let conn = self.reader();
        let mut statement = conn.prepare(
            "SELECT id, source, started_at, thread_id, status, error, queued_id FROM task_runs
             WHERE task_id = ?1 ORDER BY started_unix DESC, rowid DESC",
        )?;
        let rows = statement
            .query_map([task_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, Option<String>>(6)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(
                |(id, source, started_at, thread_id, status, error, queued_id)| {
                    let (outcome, ended_at, destination) =
                        match (status.as_str(), queued_id.as_deref()) {
                            ("started", Some(queued)) => {
                                let run: Option<(String, Option<String>, Option<String>)> = conn
                                    .query_row(
                                        "SELECT state, ended_at, queued_destination FROM runs
                                         WHERE queued_message_id = ?1 ORDER BY rowid DESC LIMIT 1",
                                        [queued],
                                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                                    )
                                    .optional()?;
                                match run {
                                    Some((state, ended, saved)) => (
                                        run_outcome(&state),
                                        ended,
                                        saved.as_deref().map(serde_json::from_str).transpose()?,
                                    ),
                                    None => {
                                        // Still waiting, or taken out of the queue by hand.
                                        let waiting: bool = conn.query_row(
                                            "SELECT EXISTS (SELECT 1 FROM queued_messages WHERE id = ?1)",
                                            [queued],
                                            |row| row.get(0),
                                        )?;
                                        let word = if waiting { "queued" } else { "cancelled" };
                                        (word.to_owned(), None, None)
                                    }
                                }
                            }
                            (other, _) => (other.to_owned(), None, None),
                        };
                    Ok(TaskRun {
                        id,
                        task_id: task_id.to_owned(),
                        source,
                        started_at,
                        ended_at,
                        destination,
                        outcome,
                        thread_id,
                        error,
                    })
                },
            )
            .collect()
    }

    /// Delegated threads of `parent`.
    pub fn child_threads(&self, parent: &str) -> Result<Vec<String>> {
        let conn = self.reader();
        let mut statement = conn.prepare(
            "SELECT id FROM threads WHERE parent_thread_id = ?1 AND relation = 'subagent'",
        )?;
        let rows = statement.query_map([parent], |row| row.get(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }
}

/// A run's stored state as a history outcome: every live state reads as `running`.
fn run_outcome(state: &str) -> String {
    match state {
        "completed" | "failed" | "cancelled" | "interrupted" => state.to_owned(),
        _ => "running".to_owned(),
    }
}
