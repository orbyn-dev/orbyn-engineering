//! Thread creation, lookup, family traversal, deletion, and event reads.

use orbyn_contracts::{
    AgUiEvent, Project, Run, Thread, ThreadEvent, ThreadFamily, ThreadLifecycle, Worktree,
};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};

use super::lifecycle::thread_family_ids;
use crate::error::{CoreError, Result};
use crate::projects::core::prune_scratch;
use crate::util::{new_id, now};
use crate::{
    ACTIVE_STATES, AuditRecord, LATEST_EVENT_SCAN, NewSetup, NewThread, Store, device_grants,
    event_row, insert_audit, parse_json, parse_wire, profiles, run_row, session_plan, setup,
    wire_name,
};

impl Store {
    /// Every thread of a project, archived ones included.
    pub fn list_all_threads(&self, project_id: &str) -> Result<Vec<Thread>> {
        let mut threads = self.list_threads(Some(project_id), false)?;
        threads.extend(self.list_threads(Some(project_id), true)?);
        Ok(threads)
    }

    pub fn create_thread(&self, new: NewThread) -> Result<Thread> {
        let id = new_id();
        self.create_registered_thread(&id, new, None)
    }

    pub fn create_registered_thread(
        &self,
        id: &str,
        new: NewThread,
        setup: Option<&NewSetup>,
    ) -> Result<Thread> {
        self.create_registered_thread_with_mode(
            id,
            new,
            setup,
            orbyn_contracts::PermissionMode::Supervised,
        )
    }

    pub fn create_registered_thread_with_mode(
        &self,
        id: &str,
        new: NewThread,
        setup: Option<&NewSetup>,
        permission_mode: orbyn_contracts::PermissionMode,
    ) -> Result<Thread> {
        let stamp = now();
        let mode_wire = wire_name(permission_mode)?;
        let worktree = new.worktree.as_ref();
        self.commit(|tx, _| {
            // New threads open at the top of the active list.
            tx.execute(
                "INSERT INTO threads (id, project_id, title, engine, model, cwd,
                    worktree_path, worktree_branch, worktree_base, skill_profile,
                    created_at, updated_at, position, parent_thread_id, relation, scratch, permission_mode)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11,
                    (SELECT COALESCE(MIN(position), 0) - 1 FROM threads), ?12, ?13, ?14, ?15)",
                params![
                    id,
                    new.project_id,
                    new.title,
                    new.engine,
                    new.model,
                    new.cwd,
                    worktree.map(|w| &w.path),
                    worktree.map(|w| &w.branch),
                    worktree.map(|w| &w.base),
                    new.skill_profile,
                    stamp,
                    new.parent_thread_id,
                    new.relation,
                    new.scratch,
                    mode_wire,
                ],
            )?;
            if let Some(setup) = setup {
                setup::insert(tx, id, &self.epoch, setup)?;
            }
            Ok(())
        })?;
        self.thread(id)
    }

    pub fn set_thread_parent_run(&self, thread_id: &str, parent_run_id: &str) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "UPDATE threads SET parent_run_id = ?2 WHERE id = ?1",
                params![thread_id, parent_run_id],
            )?;
            Ok(())
        })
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

    pub fn thread(&self, id: &str) -> Result<Thread> {
        let conn = self.reader();
        let thread = conn
            .query_row("SELECT * FROM threads WHERE id = ?1", [id], thread_row)
            .optional()?
            .ok_or_else(|| CoreError::NotFound("thread".into()))?;
        with_run_state(&conn, thread)
    }

    /// The thread's whole family: the topmost thread and everything below it. The
    /// stored edge is `parent_thread_id` (a fork, a side chat and a subagent each set
    /// it, and `relation` names which), so any member asks for the same tree.
    /// Archived, settled and snoozed members stay, because the family is the tree the
    /// store holds and not a view of it.
    pub fn thread_family(&self, id: &str) -> Result<ThreadFamily> {
        let conn = self.reader();
        let mut root = id.to_owned();
        let mut walked = std::collections::BTreeSet::new();
        // Walk to the top. A thread that changed parent in a way that made a loop
        // would otherwise never end here.
        loop {
            if !walked.insert(root.clone()) {
                return Err(CoreError::Invalid(
                    "A thread cannot be its own ancestor.".into(),
                ));
            }
            let parent: Option<Option<String>> = conn
                .query_row(
                    "SELECT parent_thread_id FROM threads WHERE id = ?1",
                    [&root],
                    |row| row.get(0),
                )
                .optional()?;
            match parent {
                None => return Err(CoreError::NotFound("thread".into())),
                Some(Some(parent)) => root = parent,
                Some(None) => break,
            }
        }
        let mut threads = Vec::new();
        for member in thread_family_ids(&conn, &root)? {
            let thread =
                conn.query_row("SELECT * FROM threads WHERE id = ?1", [&member], thread_row)?;
            threads.push(with_run_state(&conn, thread)?);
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
        let mut statement = conn.prepare(
            "SELECT * FROM threads
             WHERE (?1 IS NULL OR project_id = ?1) AND (archived_at IS NOT NULL) = ?2
             ORDER BY pinned_at IS NULL, position, created_at DESC",
        )?;
        let threads = statement
            .query_map(params![project_id, archived], thread_row)?
            .collect::<Result<Vec<_>, _>>()?;
        threads
            .into_iter()
            .map(|thread| with_run_state(&conn, thread))
            .collect()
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
        let mut statement = conn.prepare(
            "SELECT threads.* FROM threads
             JOIN thread_pull_requests ON thread_pull_requests.thread_id = threads.id
             WHERE threads.project_id = ?1 AND thread_pull_requests.repo_id = ?2
               AND thread_pull_requests.number = ?3
             ORDER BY threads.updated_at DESC, threads.created_at DESC",
        )?;
        let threads = statement
            .query_map(params![project_id, repo_id, number as i64], thread_row)?
            .collect::<Result<Vec<_>, _>>()?;
        threads
            .into_iter()
            .map(|thread| with_run_state(&conn, thread))
            .collect()
    }

    /// The live thread in a trusted project that changed last, where a web link from
    /// another app opens.
    pub fn latest_trusted_thread(&self) -> Result<Option<Thread>> {
        let conn = self.reader();
        let thread = conn
            .query_row(
                "SELECT threads.* FROM threads JOIN projects ON projects.id = threads.project_id
                 WHERE threads.archived_at IS NULL AND projects.trusted
                 ORDER BY threads.updated_at DESC, threads.created_at DESC LIMIT 1",
                [],
                thread_row,
            )
            .optional()?;
        thread
            .map(|thread| with_run_state(&conn, thread))
            .transpose()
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
            "SELECT id, thread_id, state, error, started_at, ended_at FROM runs
             WHERE thread_id = ?1 ORDER BY started_at DESC, id DESC LIMIT 1",
            [&thread.id],
            run_row,
        )
        .optional()?;
    if let Some(run) = latest {
        thread.last_run_state = Some(run.state);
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
