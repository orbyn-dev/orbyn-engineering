//! Thread creation, lookup, family traversal, deletion, and event reads.

use orbyn_contracts::{
    AgUiEvent, Project, Run, Thread, ThreadEvent, ThreadFamily, ThreadLifecycle, Worktree,
};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};

#[path = "hydrate.rs"]
mod hydrate;
pub(crate) use hydrate::hydrated_select;
use hydrate::hydrated_thread_row;

use super::lifecycle::thread_family_ids;
use crate::error::{CoreError, Result};
use crate::projects::core::prune_scratch;
use crate::{
    ACTIVE_STATES, AuditRecord, LATEST_EVENT_SCAN, Store, device_grants, event_row, insert_audit,
    parse_json, parse_wire, profiles, run_row, session_plan,
};

impl Store {
    /// Every thread of a project, archived ones included.
    pub fn list_all_threads(&self, project_id: &str) -> Result<Vec<Thread>> {
        let mut threads = self.list_threads(Some(project_id), false)?;
        threads.extend(self.list_threads(Some(project_id), true)?);
        Ok(threads)
    }

    /// Points a thread with no runs or queued messages at another folder. A scratch project nobody
    /// uses any more goes; its folder stays.
    pub fn move_thread(&self, id: &str, target: &Project) -> Result<Thread> {
        self.commit(|tx, _| {
            let removed: Option<String> = tx
                .query_row(
                    "SELECT removed_project_name FROM threads WHERE id = ?1",
                    [id],
                    |row| row.get(0),
                )
                .optional()?
                .flatten();
            if let Some(name) = removed {
                return Err(CoreError::ProjectRemoved(name));
            }
            let runs: i64 = tx.query_row(
                "SELECT COUNT(*) FROM runs WHERE thread_id = ?1",
                [id],
                |row| row.get(0),
            )?;
            if runs > 0 {
                return Err(CoreError::Invalid(
                    "A thread can change project only before its first message.".into(),
                ));
            }
            let queued: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM queued_messages WHERE thread_id = ?1)",
                [id],
                |row| row.get(0),
            )?;
            if queued {
                return Err(CoreError::Invalid(
                    "Remove queued messages before moving this thread.".into(),
                ));
            }
            // Even moving to the same project clears the checkout below.
            let bound: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM threads WHERE id = ?1 AND worktree_path IS NOT NULL
                 AND EXISTS (SELECT 1 FROM scheduled_tasks WHERE json_extract(task, '$.thread_id') = ?1))",
                [id],
                |row| row.get(0),
            )?;
            if bound {
                return Err(CoreError::Invalid(
                    "Change or remove the scheduled task targeting this worktree before moving the thread.".into(),
                ));
            }
            session_plan::detach_for_move(tx, id, &target.id)?;
            tx.execute(
                "DELETE FROM step_watches WHERE thread_id = ?1 AND project_id <> ?2",
                params![id, target.id],
            )?;
            let moved = tx.execute(
                "UPDATE threads SET project_id = ?2, cwd = ?3, scratch = ?4,
                    worktree_path = NULL, worktree_branch = NULL, worktree_base = NULL
                 WHERE id = ?1",
                params![id, target.id, target.path, target.scratch],
            )?;
            if moved == 0 {
                return Err(CoreError::NotFound("thread".into()));
            }
            tx.execute("DELETE FROM thread_setup WHERE thread_id = ?1", [id])?;
            prune_scratch(tx)
        })?;
        self.thread(id)
    }

    /// Whether `project_id` has at least one thread, live or archived.
    pub fn project_has_threads(&self, project_id: &str) -> Result<bool> {
        Ok(self.reader().query_row(
            "SELECT EXISTS (SELECT 1 FROM threads WHERE project_id = ?1)",
            [project_id],
            |row| row.get(0),
        )?)
    }

    /// Fresh permission check after a potentially slow engine probe. Reload only the
    /// authoritative mode without materializing the thread and its run and watch state.
    pub fn thread_permission_mode(&self, id: &str) -> Result<orbyn_contracts::PermissionMode> {
        self.reader()
            .query_row(
                "SELECT permission_mode FROM threads WHERE id = ?1",
                [id],
                |row| parse_wire(0, row.get(0)?),
            )
            .optional()?
            .ok_or_else(|| CoreError::NotFound("thread".into()))
    }

    pub fn thread(&self, id: &str) -> Result<Thread> {
        let conn = self.reader();
        let sql = format!("{} WHERE t.id = ?1", hydrated_select("FROM threads t"));
        conn.prepare_cached(&sql)?
            .query_row([id], hydrated_thread_row)
            .optional()?
            .ok_or_else(|| CoreError::NotFound("thread".into()))
    }

    /// The thread's whole family: the topmost thread and everything below it. The
    /// stored edge is `parent_thread_id` (a fork, a side chat and a subagent each set
    /// it, and `relation` names which), so any member asks for the same tree.
    /// Archived, settled and snoozed members stay, because the family is the tree the
    /// store holds and not a view of it.
    pub fn thread_family(&self, id: &str) -> Result<ThreadFamily> {
        let conn = self.reader();
        let (root, found, missing_parent): (Option<String>, bool, bool) = conn
            .prepare_cached(
                "WITH RECURSIVE up(id, parent_id) AS (
                     SELECT id, parent_thread_id FROM threads WHERE id = ?1
                     UNION
                     SELECT t.id, t.parent_thread_id FROM threads t JOIN up ON t.id = up.parent_id
                 )
                 SELECT (SELECT id FROM up WHERE parent_id IS NULL LIMIT 1),
                        EXISTS(SELECT 1 FROM up),
                        EXISTS(SELECT 1 FROM up WHERE parent_id IS NOT NULL
                               AND NOT EXISTS (SELECT 1 FROM threads p WHERE p.id = up.parent_id))",
            )?
            .query_row([id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        let root = match root {
            Some(root) => root,
            None if !found || missing_parent => return Err(CoreError::NotFound("thread".into())),
            None => {
                return Err(CoreError::Invalid(
                    "A thread cannot be its own ancestor.".into(),
                ));
            }
        };
        let sql = format!(
            "WITH RECURSIVE family(id, depth) AS (
                 SELECT id, 0 FROM threads WHERE id = ?1
                 UNION
                 SELECT threads.id, family.depth + 1 FROM threads
                 JOIN family ON threads.parent_thread_id = family.id
             ) {} ORDER BY family.depth, family.id",
            hydrated_select("FROM family JOIN threads t ON t.id = family.id")
        );
        let mut statement = conn.prepare_cached(&sql)?;
        let threads = statement
            .query_map([&root], hydrated_thread_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        if threads.is_empty() {
            return Err(CoreError::NotFound("thread".into()));
        }
        Ok(ThreadFamily {
            thread_id: id.to_owned(),
            root_thread_id: root,
            threads,
        })
    }

    /// Live threads, or archived ones, pinned first and then by saved position.
    pub fn list_threads(&self, project_id: Option<&str>, archived: bool) -> Result<Vec<Thread>> {
        let conn = self.reader();
        let archived_pred = if archived {
            "t.archived_at IS NOT NULL"
        } else {
            "t.archived_at IS NULL"
        };
        let filter = if project_id.is_some() {
            format!("t.project_id = ?1 AND {archived_pred}")
        } else {
            archived_pred.to_owned()
        };
        let sql = format!(
            "{} WHERE {filter} ORDER BY (t.pinned_at IS NULL), t.position, t.created_at DESC",
            hydrated_select("FROM threads t")
        );
        let mut statement = conn.prepare_cached(&sql)?;
        let rows = match project_id {
            Some(pid) => statement.query_map([pid], hydrated_thread_row)?,
            None => statement.query_map([], hydrated_thread_row)?,
        };
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Live threads across all projects holding an active run (`runs_one_active`).
    pub fn list_active_run_threads(&self) -> Result<Vec<Thread>> {
        let conn = self.reader();
        let sql = format!(
            "{} WHERE ar.state IN {ACTIVE_STATES} AND t.archived_at IS NULL",
            hydrated_select("FROM runs ar JOIN threads t ON t.id = ar.thread_id")
        );
        let mut statement = conn.prepare_cached(&sql)?;
        let rows = statement.query_map([], hydrated_thread_row)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Ids of all live threads, used only when live engine consoles may exist.
    pub fn list_live_thread_ids(&self) -> Result<Vec<String>> {
        let conn = self.reader();
        let mut statement =
            conn.prepare_cached("SELECT id FROM threads WHERE archived_at IS NULL")?;
        let rows = statement.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Threads of one project that linked a pull request number, most recently changed
    /// first. A link names its repository, and the project's own repository is the
    /// project, so another repository's number never matches.
    pub fn threads_linked_to_pull(&self, project_id: &str, number: u64) -> Result<Vec<Thread>> {
        self.threads_linked_to_repo_pull(project_id, project_id, number)
    }

    /// The same for one repository of the project: `repo_id` is the project's own id for its primary repository.
    pub fn threads_linked_to_repo_pull(
        &self,
        project_id: &str,
        repo_id: &str,
        number: u64,
    ) -> Result<Vec<Thread>> {
        let conn = self.reader();
        let sql = format!(
            "{} WHERE t.project_id = ?1 AND pr.repo_id = ?2 AND pr.number = ?3
             ORDER BY t.updated_at DESC, t.created_at DESC",
            hydrated_select("FROM threads t JOIN thread_pull_requests pr ON pr.thread_id = t.id")
        );
        let mut statement = conn.prepare_cached(&sql)?;
        let threads = statement
            .query_map(
                params![project_id, repo_id, number as i64],
                hydrated_thread_row,
            )?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(threads)
    }

    /// The live thread in a trusted project that changed last, where a web link from
    /// another app opens.
    pub fn latest_trusted_thread(&self) -> Result<Option<Thread>> {
        let conn = self.reader();
        let sql = format!(
            "{} WHERE t.archived_at IS NULL AND p.trusted
             ORDER BY t.updated_at DESC, t.created_at DESC LIMIT 1",
            hydrated_select("FROM threads t JOIN projects p ON p.id = t.project_id")
        );
        Ok(conn
            .prepare_cached(&sql)?
            .query_row([], hydrated_thread_row)
            .optional()?)
    }

    /// Deletes a thread with its descendants and their logs. Refused while any
    /// of them has a run, because that owner still has effects in flight. Audit
    /// rows outlive the threads. Returns every deleted id.
    pub fn delete_thread(&self, id: &str, actor: &str) -> Result<Vec<String>> {
        let deleted = self.commit(|tx, _| delete_thread_in(tx, id, actor))?;
        for member in &deleted {
            self.hub.remove(member);
        }
        Ok(deleted)
    }

    /// Events after `after` in `seq` order.
    pub fn events_after(
        &self,
        thread_id: &str,
        after: i64,
        limit: u32,
    ) -> Result<Vec<ThreadEvent>> {
        let conn = self.reader();
        let mut statement = conn.prepare_cached(
            "SELECT thread_id, seq, run_id, ts, event FROM thread_events
             WHERE thread_id = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3",
        )?;
        let rows = statement.query_map(params![thread_id, after, limit], event_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The newest custom event called `name` on one thread, with no fixed scan bound: the
    /// descending primary key stops at the first match. Used for the latest occupancy, episode
    /// and recovery record, which a bounded first-5,000-events scan would miss on long threads.
    pub fn latest_custom_event_row(
        &self,
        thread_id: &str,
        name: &str,
    ) -> Result<Option<ThreadEvent>> {
        let conn = self.reader();
        let mut statement = conn.prepare_cached(
            "SELECT thread_id, seq, run_id, ts, event FROM thread_events
             WHERE thread_id = ?1 AND json_extract(event, '$.name') = ?2
             ORDER BY seq DESC LIMIT 1",
        )?;
        let rows = statement.query_map(params![thread_id, name], event_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?.into_iter().next())
    }

    /// The newest `limit` events of a thread in `seq` order, oldest first.
    pub fn thread_event_tail(&self, thread_id: &str, limit: u32) -> Result<Vec<ThreadEvent>> {
        let conn = self.reader();
        let mut statement = conn.prepare_cached(
            "SELECT thread_id, seq, run_id, ts, event FROM (
                 SELECT thread_id, seq, run_id, ts, event FROM thread_events
                 WHERE thread_id = ?1 ORDER BY seq DESC LIMIT ?2)
             ORDER BY seq",
        )?;
        let rows = statement.query_map(params![thread_id, limit], event_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Tool-call events of one thread, bounded and oldest first. Rows whose stored event JSON is
    /// malformed are skipped so one damaged row cannot hide the rest of the thread's tool calls.
    pub fn thread_tool_events(&self, thread_id: &str, limit: u32) -> Result<Vec<ThreadEvent>> {
        let limit = limit.clamp(1, 2_000);
        let conn = self.reader();
        let mut statement = conn.prepare_cached(
            "SELECT thread_id, seq, run_id, ts, event FROM (
                 SELECT thread_id, seq, run_id, ts, event FROM thread_events
                 WHERE thread_id = ?1 AND json_valid(event)
                   AND json_extract(event, '$.type') IN
                       ('TOOL_CALL_START', 'TOOL_CALL_ARGS', 'TOOL_CALL_RESULT')
                 ORDER BY seq DESC LIMIT ?2)
             ORDER BY seq",
        )?;
        let rows = statement.query_map(params![thread_id, limit], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?;
        let mut events = Vec::new();
        for row in rows {
            let (thread_id, seq, run_id, ts, raw) = row?;
            if let Ok(event) = serde_json::from_str::<AgUiEvent>(&raw) {
                events.push(ThreadEvent {
                    thread_id,
                    seq,
                    run_id,
                    ts,
                    event,
                });
            }
        }
        Ok(events)
    }

    /// The newest custom event called `name`, with its time, for one thread or, with
    /// `thread_id` unset, across the most recently active ones. `engine` narrows it to
    /// events whose value names that engine. Each thread is read from its newest event
    /// backwards, so the first match ends the walk, and a lookup across threads is bounded
    /// to the last 50 that moved rather than scanning every event ever stored.
    pub fn latest_custom_event(
        &self,
        thread_id: Option<&str>,
        name: &str,
        engine: Option<&str>,
    ) -> Result<Option<(String, serde_json::Value)>> {
        let conn = self.reader();
        let threads: Vec<String> = match thread_id {
            Some(id) => vec![id.to_owned()],
            None => {
                let mut recent = conn
                    .prepare_cached("SELECT id FROM threads ORDER BY updated_at DESC LIMIT 50")?;
                let ids = recent.query_map([], |row| row.get(0))?;
                ids.collect::<Result<_, _>>()?
            }
        };
        let mut newest: Option<(String, serde_json::Value)> = None;
        for id in threads {
            let row: Option<(String, String)> = conn
                .query_row(
                    "SELECT ts, event FROM (
                         SELECT ts, event, seq FROM thread_events
                         WHERE thread_id = ?1 ORDER BY seq DESC LIMIT ?4)
                     WHERE json_extract(event, '$.name') = ?2
                       AND (?3 IS NULL OR json_extract(event, '$.value.engine') = ?3)
                     ORDER BY seq DESC LIMIT 1",
                    params![id, name, engine, LATEST_EVENT_SCAN],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let Some((ts, text)) = row else {
                continue;
            };
            let Some(value) = serde_json::from_str::<serde_json::Value>(&text)
                .ok()
                .and_then(|event| event.get("value").cloned())
            else {
                continue;
            };
            if newest.as_ref().is_none_or(|(at, _)| ts > *at) {
                newest = Some((ts, value));
            }
        }
        Ok(newest)
    }

    pub fn latest_seq(&self, thread_id: &str) -> Result<i64> {
        Ok(self.reader().query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM thread_events WHERE thread_id = ?1",
            [thread_id],
            |row| row.get(0),
        )?)
    }

    /// The sequence number of the newest custom event called `name` on one thread,
    /// within the same bounded newest-events scan `latest_custom_event` uses. Used to
    /// order a context-injection record against a later compaction without comparing
    /// timestamps.
    pub fn latest_custom_event_seq(&self, thread_id: &str, name: &str) -> Result<Option<i64>> {
        let conn = self.reader();
        let seq: Option<i64> = conn
            .query_row(
                "SELECT seq FROM (
                     SELECT seq, event FROM thread_events
                     WHERE thread_id = ?1 ORDER BY seq DESC LIMIT ?3)
                 WHERE json_extract(event, '$.name') = ?2
                 ORDER BY seq DESC LIMIT 1",
                params![thread_id, name, LATEST_EVENT_SCAN],
                |row| row.get(0),
            )
            .optional()?;
        Ok(seq)
    }
}

/// `Store::delete_thread` inside the caller's transaction, so a larger change can delete a thread in the same commit. Keeps the
/// active-run check and the audit row. The caller removes each returned id from the hub after the commit.
pub fn delete_thread_in(tx: &Transaction<'_>, id: &str, actor: &str) -> Result<Vec<String>> {
    let family = thread_family_ids(tx, id)?;
    for member in &family {
        let active: i64 = tx.query_row(
            &format!(
                "SELECT COUNT(*) FROM runs WHERE thread_id = ?1
                 AND state IN {ACTIVE_STATES}"
            ),
            [member],
            |row| row.get(0),
        )?;
        if active > 0 {
            return Err(CoreError::ThreadBusy);
        }
    }
    insert_audit(
        tx,
        &AuditRecord {
            actor: actor.to_owned(),
            action: "thread.delete".into(),
            target: id.to_owned(),
            decision: None,
            source: "user".into(),
            thread_id: Some(id.to_owned()),
            run_id: None,
            detail: serde_json::json!({ "family": family }),
        },
    )?;
    for member in &family {
        device_grants::delete_thread_grants(tx, member)?;
        tx.execute(
            "DELETE FROM settings WHERE key = ?1",
            [format!("crew_thread_mode:{member}")],
        )?;
        tx.execute(
            "DELETE FROM settings WHERE key = ?1",
            [format!("crew_chief_comms_mode:{member}")],
        )?;
    }
    let deleted = tx.execute("DELETE FROM threads WHERE id = ?1", [id])?;
    if deleted == 0 {
        return Err(CoreError::NotFound("thread".into()));
    }
    profiles::forget_applications(tx, &family)?;
    prune_scratch(tx)?;
    Ok(family)
}

pub(crate) fn with_run_state(conn: &Connection, mut thread: Thread) -> Result<Thread> {
    let latest: Option<Run> = conn
        .query_row(
            &format!(
                "SELECT {} FROM runs
                 WHERE thread_id = ?1 ORDER BY started_at DESC, id DESC LIMIT 1",
                crate::runs::RUN_COLUMNS
            ),
            [&thread.id],
            run_row,
        )
        .optional()?;
    if let Some(run) = latest {
        thread.last_run_state = Some(run.state);
        thread.last_run_silent_handoff = run.chief_silent_handoff.then_some(true);
        if !run.state.is_terminal() {
            thread.active_run = Some(run);
        }
    }
    if let Some(lifecycle) = thread.lifecycle.as_mut() {
        lifecycle.watching = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM pull_watches WHERE thread_id = ?1)
                OR EXISTS (SELECT 1 FROM issue_watches WHERE thread_id = ?1)",
            [&thread.id],
            |row| row.get(0),
        )?;
    }
    thread.profile_application = profiles::read_application(conn, "thread", &thread.id)?;
    Ok(thread)
}

pub(crate) fn thread_row(row: &Row<'_>) -> rusqlite::Result<Thread> {
    let path: Option<String> = row.get("worktree_path")?;
    let branch: Option<String> = row.get("worktree_branch")?;
    let base: Option<String> = row.get("worktree_base")?;
    let worktree = match (path, branch, base) {
        (Some(path), Some(branch), Some(base)) => Some(Worktree { path, branch, base }),
        _ => None,
    };
    Ok(Thread {
        id: row.get("id")?,
        project_id: row.get("project_id")?,
        title: row.get("title")?,
        engine: row.get("engine")?,
        model: row.get("model")?,
        effort: row.get("effort")?,
        options: parse_json(0, &row.get::<_, String>("options")?)?,
        goal: row
            .get::<_, Option<String>>("goal")?
            .and_then(|text| serde_json::from_str(&text).ok()),
        scratch: row.get("scratch")?,
        project_removed: row
            .get::<_, Option<String>>("removed_project_name")?
            .is_some(),
        removed_project_name: row.get("removed_project_name")?,
        source: row.get("source")?,
        imported_at: row.get("imported_at")?,
        profile_application: None,
        last_run_silent_handoff: None,
        cwd: row.get("cwd")?,
        worktree,
        skill_profile: row.get("skill_profile")?,
        active_run: None,
        last_run_state: None,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        lifecycle: Some(ThreadLifecycle {
            pinned_at: row.get("pinned_at")?,
            archived_at: row.get("archived_at")?,
            settled_at: row.get("settled_at")?,
            snoozed_until: row.get("snoozed_until")?,
            unread: row.get("unread")?,
            auto_settle: row.get("auto_settle")?,
            position: row.get("position")?,
            parent_thread_id: row.get("parent_thread_id")?,
            relation: row.get("relation")?,
            permission_mode: parse_wire(0, row.get("permission_mode")?)?,
            woke_at: row.get("woke_at")?,
            limit: limit_row(row)?,
            visited_at: row.get("visited_at")?,
            watching: false,
        }),
    })
}

fn limit_row(row: &Row<'_>) -> rusqlite::Result<Option<orbyn_contracts::ThreadLimit>> {
    let Some(message) = row.get::<_, Option<String>>("limit_message")? else {
        return Ok(None);
    };
    Ok(Some(orbyn_contracts::ThreadLimit {
        message,
        stopped_at: row
            .get::<_, Option<String>>("limit_stopped_at")?
            .unwrap_or_default(),
        resets_at: row.get("limit_resets_at")?,
        resume_at: row.get("limit_resume_at")?,
    }))
}
