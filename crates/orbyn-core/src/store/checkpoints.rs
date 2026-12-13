//! Checkpoints and the conversation handoff that carries a thread across engine
//! sessions: rewinds, forks and engine switches all use it.

use orbyn_contracts::{AgUiEvent, Checkpoint, ModelSelection, Thread};
use rusqlite::{OptionalExtension, Row, params};

use super::{
    AuditRecord, NewThread, Store, insert_audit, insert_event, thread_row, with_run_state,
};
use crate::error::{CoreError, Result};
use crate::util::{new_id, now};

/// The most conversation a handoff carries. Older text is dropped first.
pub const HANDOFF_BUDGET_CHARS: usize = 16_000;

fn checkpoint_row(row: &Row<'_>) -> rusqlite::Result<Checkpoint> {
    Ok(Checkpoint {
        run_id: row.get("run_id")?,
        start: row.get("start_sha")?,
        end: row.get("end_sha")?,
        created_at: row.get("created_at")?,
    })
}

/// The ends a run was snapshotted to in one repository of a multi-repository thread. That repository's Git objects
/// hold both commits, so a read has to run there (docs/multi-repo.md).
pub(crate) struct RepositoryCheckpoint {
    pub start: String,
    pub end: Option<String>,
    pub created_at: String,
}

fn repository_checkpoint_row(row: &Row<'_>) -> rusqlite::Result<RepositoryCheckpoint> {
    Ok(RepositoryCheckpoint {
        start: row.get("start_sha")?,
        end: row.get("end_sha")?,
        created_at: row.get("created_at")?,
    })
}

/// What a native rollback updated when the engine moved the thread to a new session
/// id/file (for example, Pi's fork-based rollback).
pub struct NativeSessionMove<'a> {
    pub before_run_id: &'a str,
    pub old_session: &'a str,
    pub new_session: &'a str,
}

impl Store {
    pub fn add_checkpoint(&self, thread_id: &str, run_id: &str, sha: &str) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "INSERT INTO checkpoints (run_id, thread_id, start_sha, created_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![run_id, thread_id, sha, now()],
            )?;
            Ok(())
        })
    }

    /// Records one repository's start checkpoint of a run in a multi-repository thread. A repository that fails
    /// to snapshot costs that repository (and the run-level row, when it is the first one) its checkpoint, never
    /// the run.
    pub fn add_repository_checkpoint(
        &self,
        thread_id: &str,
        run_id: &str,
        repo_id: &str,
        sha: &str,
    ) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "INSERT INTO checkpoint_repositories (thread_id, run_id, repo_id, start_sha, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![thread_id, run_id, repo_id, sha, now()],
            )?;
            Ok(())
        })
    }

    pub fn finish_checkpoint(&self, run_id: &str, sha: &str) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "UPDATE checkpoints SET end_sha = ?2 WHERE run_id = ?1",
                params![run_id, sha],
            )?;
            Ok(())
        })
    }

    pub fn finish_repository_checkpoint(
        &self,
        run_id: &str,
        repo_id: &str,
        sha: &str,
    ) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "UPDATE checkpoint_repositories SET end_sha = ?3 WHERE run_id = ?1 AND repo_id = ?2",
                params![run_id, repo_id, sha],
            )?;
            Ok(())
        })
    }

    pub fn checkpoint(&self, run_id: &str) -> Result<Option<Checkpoint>> {
        Ok(self
            .reader()
            .query_row(
                "SELECT * FROM checkpoints WHERE run_id = ?1",
                [run_id],
                checkpoint_row,
            )
            .optional()?)
    }

    pub fn checkpoints(&self, thread_id: &str) -> Result<Vec<Checkpoint>> {
        let conn = self.reader();
        let mut statement =
            conn.prepare("SELECT * FROM checkpoints WHERE thread_id = ?1 ORDER BY rowid")?;
        let rows = statement.query_map([thread_id], checkpoint_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// One repository's ends for a run of a multi-repository thread. A run of another thread is no checkpoint
    /// of this one, even when both work in the same repository.
    pub(crate) fn repository_checkpoint(
        &self,
        thread_id: &str,
        run_id: &str,
        repo_id: &str,
    ) -> Result<Option<RepositoryCheckpoint>> {
        Ok(self
            .reader()
            .query_row(
                "SELECT * FROM checkpoint_repositories WHERE thread_id = ?1 AND run_id = ?2 AND repo_id = ?3",
                [thread_id, run_id, repo_id],
                repository_checkpoint_row,
            )
            .optional()?)
    }

    /// The earliest checkpoint a thread took in one repository: where the thread's whole diff starts.
    pub(crate) fn first_repository_checkpoint(
        &self,
        thread_id: &str,
        repo_id: &str,
    ) -> Result<Option<RepositoryCheckpoint>> {
        Ok(self
            .reader()
            .query_row(
                "SELECT * FROM checkpoint_repositories WHERE thread_id = ?1 AND repo_id = ?2
                 ORDER BY rowid LIMIT 1",
                [thread_id, repo_id],
                repository_checkpoint_row,
            )
            .optional()?)
    }

    /// The repository that owns a run's own start/end pair: the first one the run was snapshotted in, whose start
    /// the run-level `checkpoints` row keeps. Identity is the repository's and never the start commit, because two
    /// repositories can share a commit and only one of them may fill the run-level end.
    pub(crate) fn run_checkpoint_owner(
        &self,
        thread_id: &str,
        run_id: &str,
    ) -> Result<Option<String>> {
        Ok(self
            .reader()
            .query_row(
                "SELECT repo_id FROM checkpoint_repositories WHERE thread_id = ?1 AND run_id = ?2
                 ORDER BY rowid LIMIT 1",
                [thread_id, run_id],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Whether a run kept any checkpoint at all, in the engine's folder or in a repository's worktree.
    pub(crate) fn run_has_checkpoint(&self, run_id: &str) -> Result<bool> {
        let row: Option<i64> = self
            .reader()
            .query_row(
                "SELECT 1 FROM checkpoints WHERE run_id = ?1
                 UNION ALL SELECT 1 FROM checkpoint_repositories WHERE run_id = ?1 LIMIT 1",
                [run_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(row.is_some())
    }

    /// Other live threads working in the folder at `path`. A restore asks this of the folder it would move, which
    /// in a multi-repository thread is each repository's worktree and may be another thread's own folder.
    pub fn threads_sharing_path(
        &self,
        path: &std::path::Path,
        thread_id: &str,
    ) -> Result<Vec<String>> {
        let conn = self.reader();
        let mut statement = conn.prepare(
            "SELECT id FROM threads WHERE cwd = ?1 AND id <> ?2 AND archived_at IS NULL",
        )?;
        let path = path.to_string_lossy();
        let rows = statement.query_map([path.as_ref(), thread_id], |row| row.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The last log position before a run began.
    pub fn seq_before_run(&self, thread_id: &str, run_id: &str) -> Result<i64> {
        let seq: Option<i64> = self.reader().query_row(
            "SELECT MIN(seq) FROM thread_events WHERE thread_id = ?1 AND run_id = ?2",
            [thread_id, run_id],
            |row| row.get(0),
        )?;
        seq.map(|seq| seq - 1)
            .ok_or_else(|| CoreError::NotFound("run".into()))
    }

    pub fn last_seq_of_run(&self, thread_id: &str, run_id: &str) -> Result<i64> {
        let seq: Option<i64> = self.reader().query_row(
            "SELECT MAX(seq) FROM thread_events WHERE thread_id = ?1 AND run_id = ?2",
            [thread_id, run_id],
            |row| row.get(0),
        )?;
        seq.ok_or_else(|| CoreError::NotFound("run".into()))
    }

    /// The conversation up to `through`, within budget, keeping the newest text.
    pub fn handoff_text(&self, thread_id: &str, through: i64) -> Result<String> {
        self.handoff_excluding_runs(thread_id, through, &[])
    }

    pub(crate) fn handoff_excluding_runs(
        &self,
        thread_id: &str,
        through: i64,
        excluded: &[String],
    ) -> Result<String> {
        let mut roles = std::collections::HashMap::new();
        let mut lines: Vec<(String, String)> = Vec::new();
        let mut cursor = 0;
        'log: loop {
            let batch = self.events_after(thread_id, cursor, 500)?;
            let Some(last) = batch.last() else { break };
            cursor = last.seq;
            for event in batch {
                if event.seq > through {
                    break 'log;
                }
                if event
                    .run_id
                    .as_ref()
                    .is_some_and(|id| excluded.contains(id))
                {
                    continue;
                }
                match event.event {
                    AgUiEvent::TextMessageStart { message_id, role } => {
                        roles.insert(message_id, role);
                    }
                    AgUiEvent::TextMessageContent { message_id, delta } => {
                        let role = roles.get(&message_id).cloned().unwrap_or_default();
                        match lines.last_mut() {
                            Some((id, text)) if *id == message_id => text.push_str(&delta),
                            _ => lines.push((message_id, format!("{role}: {delta}"))),
                        }
                    }
                    _ => {}
                }
            }
        }
        let text = lines
            .into_iter()
            .map(|(_, line)| line)
            .collect::<Vec<_>>()
            .join("\n");
        let count = text.chars().count();
        Ok(if count > HANDOFF_BUDGET_CHARS {
            text.chars().skip(count - HANDOFF_BUDGET_CHARS).collect()
        } else {
            text
        })
    }

    /// Everything logged so far, up to the handoff budget.
    pub fn recovery_handoff(&self, thread_id: &str) -> Result<String> {
        self.handoff_text(thread_id, self.latest_seq(thread_id)?)
    }

    /// Extracts only the `assistant` reply produced during `run_id` on `thread_id`.
    /// Never includes `user:` prompts or output from earlier runs on a reused child thread.
    /// When a run contains multiple assistant messages separated by tool calls, returns the
    /// assistant text emitted after the final tool call (falling back to the latest non-empty
    /// assistant message for `run_id`).
    pub fn run_assistant_reply(&self, thread_id: &str, run_id: &str) -> Result<Option<String>> {
        if run_id.is_empty() {
            return Ok(None);
        }
        let conn = self.reader();
        let mut statement = conn.prepare_cached(
            "SELECT seq, text FROM thread_messages
             WHERE thread_id = ?1 AND run_key = ?2 AND role = 'assistant'
             ORDER BY seq ASC",
        )?;
        let indexed: Vec<(i64, String)> = statement
            .query_map(params![thread_id, run_id], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?
            .into_iter()
            .filter_map(|(seq, text)| {
                let trimmed = text.trim();
                (!trimmed.is_empty()).then(|| (seq, trimmed.to_owned()))
            })
            .collect();

        if !indexed.is_empty() {
            if indexed.len() == 1 {
                return Ok(indexed.into_iter().next().map(|(_, text)| text));
            }
            let first_seq = indexed.first().map_or(0, |(seq, _)| *seq);
            let last_seq = indexed.last().map_or(0, |(seq, _)| *seq);
            let last_tool_seq: Option<i64> = conn.query_row(
                "SELECT MAX(seq) FROM thread_events
                 WHERE thread_id = ?1
                   AND seq > ?2
                   AND seq < ?3
                   AND run_id = ?4
                   AND json_extract(event, '$.type') IN ('TOOL_CALL_START', 'TOOL_CALL_END')",
                params![thread_id, first_seq, last_seq, run_id],
                |row| row.get(0),
            )?;
            let selected: Vec<&str> = match last_tool_seq {
                Some(tool_seq) => {
                    let after: Vec<&str> = indexed
                        .iter()
                        .filter(|(seq, _)| *seq > tool_seq)
                        .map(|(_, text)| text.as_str())
                        .collect();
                    if after.is_empty() {
                        indexed
                            .last()
                            .map(|(_, text)| vec![text.as_str()])
                            .unwrap_or_default()
                    } else {
                        after
                    }
                }
                None => indexed.iter().map(|(_, text)| text.as_str()).collect(),
            };
            let joined = selected.join("\n\n");
            return Ok((!joined.is_empty()).then_some(joined));
        }

        // Fallback to raw run events when `thread_messages` has no indexed assistant rows.
        let mut event_stmt = conn.prepare_cached(
            "SELECT seq, event FROM thread_events
             WHERE thread_id = ?1 AND run_id = ?2
             ORDER BY seq ASC",
        )?;
        let rows = event_stmt
            .query_map(params![thread_id, run_id], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let mut roles: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        let mut messages: Vec<(i64, String, String)> = Vec::new();
        let mut message_pos: std::collections::HashMap<String, usize> =
            std::collections::HashMap::new();
        let mut tool_seqs: Vec<i64> = Vec::new();

        for (seq, raw) in rows {
            let Ok(event) = serde_json::from_str::<AgUiEvent>(&raw) else {
                continue;
            };
            match event {
                AgUiEvent::TextMessageStart { message_id, role } => {
                    roles.insert(message_id, role);
                }
                AgUiEvent::TextMessageContent { message_id, delta } => {
                    let is_assistant = roles
                        .get(&message_id)
                        .map(String::as_str)
                        .unwrap_or("assistant")
                        == "assistant";
                    if !is_assistant {
                        continue;
                    }
                    if let Some(&idx) = message_pos.get(&message_id) {
                        messages[idx].2.push_str(&delta);
                    } else {
                        let idx = messages.len();
                        message_pos.insert(message_id.clone(), idx);
                        messages.push((seq, message_id, delta));
                    }
                }
                AgUiEvent::ToolCallStart { .. } | AgUiEvent::ToolCallEnd { .. } => {
                    tool_seqs.push(seq);
                }
                _ => {}
            }
        }

        let non_empty: Vec<(i64, String)> = messages
            .into_iter()
            .filter_map(|(seq, _, text)| {
                let trimmed = text.trim();
                (!trimmed.is_empty()).then(|| (seq, trimmed.to_owned()))
            })
            .collect();
        if non_empty.is_empty() {
            return Ok(None);
        }
        if non_empty.len() == 1 {
            return Ok(non_empty.into_iter().next().map(|(_, text)| text));
        }
        let first_seq = non_empty.first().map_or(0, |(seq, _)| *seq);
        let last_seq = non_empty.last().map_or(0, |(seq, _)| *seq);
        let last_tool_seq = tool_seqs
            .into_iter()
            .filter(|seq| *seq > first_seq && *seq < last_seq)
            .max();
        let selected: Vec<&str> = match last_tool_seq {
            Some(tool_seq) => {
                let after: Vec<&str> = non_empty
                    .iter()
                    .filter(|(seq, _)| *seq > tool_seq)
                    .map(|(_, text)| text.as_str())
                    .collect();
                if after.is_empty() {
                    non_empty
                        .last()
                        .map(|(_, text)| vec![text.as_str()])
                        .unwrap_or_default()
                } else {
                    after
                }
            }
            None => non_empty.iter().map(|(_, text)| text.as_str()).collect(),
        };
        let joined = selected.join("\n\n");
        Ok((!joined.is_empty()).then_some(joined))
    }

    /// Ends the engine session and leaves `handoff` for the next run.
    /// Takes messages past a rewind out of search, as clients hide them. The log
    /// keeps them.
    pub fn forget_messages_after(&self, thread_id: &str, through: i64) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "DELETE FROM thread_messages WHERE thread_id = ?1 AND seq > ?2",
                params![thread_id, through],
            )?;
            Ok(())
        })
    }

    pub fn set_handoff(&self, thread_id: &str, handoff: &str) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "UPDATE threads SET handoff = ?2, engine_session = NULL WHERE id = ?1",
                params![thread_id, handoff],
            )?;
            Ok(())
        })
    }

    /// Records a rewind in one transaction: its audit row, its handoff when the engine
    /// could not roll back, taking the hidden messages out of search, and the event clients
    /// read. A failure leaves none of it, so the thread is either rewound or untouched.
    pub fn record_rewind(
        &self,
        thread_id: &str,
        through: i64,
        handoff: Option<&str>,
        session_move: Option<NativeSessionMove<'_>>,
        audit: &AuditRecord,
        native: bool,
    ) -> Result<()> {
        self.commit(|tx, appended| {
            insert_audit(tx, audit)?;
            if let Some(handoff) = handoff {
                tx.execute(
                    "UPDATE threads SET handoff = ?2, engine_session = NULL WHERE id = ?1",
                    params![thread_id, handoff],
                )?;
            } else if let Some(moved) = session_move {
                tx.execute(
                    "UPDATE threads SET engine_session = ?2 WHERE id = ?1",
                    params![thread_id, moved.new_session],
                )?;
                tx.execute(
                    "UPDATE runs SET engine_session = ?3
                     WHERE thread_id = ?1 AND engine_session = ?2
                       AND rowid < (SELECT rowid FROM runs WHERE id = ?4)",
                    params![
                        thread_id,
                        moved.old_session,
                        moved.new_session,
                        moved.before_run_id,
                    ],
                )?;
            }
            tx.execute(
                "DELETE FROM thread_messages WHERE thread_id = ?1 AND seq > ?2",
                params![thread_id, through],
            )?;
            let mut value = serde_json::json!({ "through": through });
            if native {
                value["native"] = serde_json::json!(true);
            }
            insert_event(
                tx,
                appended,
                thread_id,
                None,
                &AgUiEvent::Custom {
                    name: "thread.rewound".into(),
                    value,
                },
            )?;
            Ok(())
        })
    }

    /// Joins the text to what the next run already carries, keeping the engine session.
    pub fn add_to_handoff(&self, thread_id: &str, text: &str) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "UPDATE threads SET handoff = CASE WHEN handoff IS NULL OR handoff = '' THEN ?2
                    ELSE handoff || char(10) || ?2 END WHERE id = ?1",
                params![thread_id, text],
            )?;
            Ok(())
        })
    }

    /// What was said in a side chat itself, not the conversation it started from.
    pub fn side_transcript(&self, thread_id: &str) -> Result<String> {
        let reader = self.reader();
        let mut statement = reader.prepare(
            "SELECT role, text FROM thread_messages
             WHERE thread_id = ?1
                AND run_key IN (SELECT id FROM runs WHERE thread_id = ?1)
             ORDER BY seq",
        )?;
        let lines = statement
            .query_map([thread_id], |row| {
                Ok(format!(
                    "{}: {}",
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let text = lines.join("\n");
        let count = text.chars().count();
        Ok(if count > HANDOFF_BUDGET_CHARS {
            text.chars().skip(count - HANDOFF_BUDGET_CHARS).collect()
        } else {
            text
        })
    }

    /// Hands the text to one run only.
    /// The handoff waiting for a run. It stays until a run has finished with it.
    pub fn pending_handoff(&self, thread_id: &str) -> Result<Option<String>> {
        Ok(self.reader().query_row(
            "SELECT handoff FROM threads WHERE id = ?1",
            [thread_id],
            |row| row.get(0),
        )?)
    }

    /// Ends a handoff once a run that carried it has finished and been kept, so a
    /// failed start, a stop or a restart leaves it for the next run.
    pub fn clear_handoff(&self, thread_id: &str) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "UPDATE threads SET handoff = NULL WHERE id = ?1",
                [thread_id],
            )?;
            Ok(())
        })
    }

    /// A selection means nothing to another engine, so `selection` replaces it all.
    pub fn switch_thread_engine(
        &self,
        id: &str,
        engine: &str,
        selection: &ModelSelection,
        handoff: &str,
    ) -> Result<()> {
        let options = serde_json::to_string(&selection.options)?;
        self.commit(|tx, _| {
            tx.execute(
                "UPDATE threads SET engine = ?2, model = ?3, effort = ?4, options = ?5,
                    engine_session = NULL, handoff = ?6
                 WHERE id = ?1",
                params![
                    id,
                    engine,
                    selection.model,
                    selection.effort,
                    options,
                    handoff
                ],
            )?;
            Ok(())
        })
    }

    /// Creates a child thread holding the parent's log up to `through`, either resuming
    /// a native forked `engine_session` (with no handoff) or carrying a budgeted handoff.
    pub fn fork_thread(
        &self,
        parent: &Thread,
        through: i64,
        title: &str,
        relation: &str,
        engine_session: Option<&str>,
    ) -> Result<Thread> {
        let id = new_id();
        let stamp = now();
        let handoff = if engine_session.is_some() {
            None
        } else {
            Some(self.handoff_text(&parent.id, through)?)
        };
        let options = serde_json::to_string(&parent.options)?;
        let new = NewThread {
            project_id: parent.project_id.clone(),
            title: title.to_owned(),
            engine: parent.engine.clone(),
            model: parent.model.clone(),
            cwd: parent.cwd.clone(),
            worktree: parent.worktree.clone(),
            skill_profile: parent.skill_profile.clone(),
            parent_thread_id: Some(parent.id.clone()),
            relation: Some(relation.to_owned()),
            scratch: parent.scratch,
        };
        self.commit(|tx, _| {
            let worktree = new.worktree.as_ref();
            tx.execute(
                "INSERT INTO threads (id, project_id, title, engine, model, cwd, worktree_path,
                    worktree_branch, worktree_base, skill_profile, created_at, updated_at, position,
                    parent_thread_id, relation, next_seq, engine_session, handoff, scratch, effort, options)
                 SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11,
                    (SELECT COALESCE(MIN(position), 0) - 1 FROM threads), ?12, ?13, ?14 + 1, ?15,
                    ?16, ?17, ?18, ?19",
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
                    through,
                    engine_session,
                    handoff,
                    new.scratch,
                    parent.effort,
                    options,
                ],
            )?;
            // A fork shows the conversation it came from, without the parent's runs.
            tx.execute(
                "INSERT INTO thread_events (thread_id, seq, run_id, ts, event)
                 SELECT ?1, seq, NULL, ts, event FROM thread_events
                 WHERE thread_id = ?2 AND seq <= ?3",
                params![id, new.parent_thread_id, through],
            )?;
            tx.execute(
                "INSERT INTO thread_messages
                    (thread_id, run_key, message_id, seq, role, ts, text)
                 SELECT ?1, run_key, message_id, seq, role, ts, text FROM thread_messages
                 WHERE thread_id = ?2 AND seq <= ?3",
                params![id, new.parent_thread_id, through],
            )?;
            Ok(())
        })?;
        let conn = self.reader();
        let thread = conn.query_row("SELECT * FROM threads WHERE id = ?1", [&id], thread_row)?;
        with_run_state(&conn, thread)
    }
}

#[cfg(test)]
mod tests {
    use orbyn_contracts::{AgUiEvent, RunState};

    use crate::store::tests::{admit, fixture};

    #[test]
    fn run_assistant_reply_is_scoped_to_run_and_never_includes_user_prompts_or_prior_runs() {
        let f = fixture();

        // Turn 1: user prompt + assistant reply.
        let r1 = f
            .store
            .admit_run(crate::store::Admission {
                thread_id: &f.thread,
                prompt: "You are Crew bot **Reviewer** executing Task 1.",
                actor: "crew",
            })
            .unwrap();
        f.store.mark_starting(&r1.id).unwrap();
        f.store.mark_running(&r1.id).unwrap();
        f.store
            .append_run_event(
                &r1.id,
                &AgUiEvent::TextMessageStart {
                    message_id: "m-t1".into(),
                    role: "assistant".into(),
                },
            )
            .unwrap();
        f.store
            .append_run_event(
                &r1.id,
                &AgUiEvent::TextMessageContent {
                    message_id: "m-t1".into(),
                    delta: "Task 1 review: found issue A.".into(),
                },
            )
            .unwrap();
        f.store
            .finish_run(&r1.id, RunState::Completed, None)
            .unwrap();

        assert_eq!(
            f.store
                .run_assistant_reply(&f.thread, &r1.id)
                .unwrap()
                .as_deref(),
            Some("Task 1 review: found issue A.")
        );

        // Turn 2 on the same persistent thread: narration -> tool call -> final reply.
        let r2 = f
            .store
            .admit_run(crate::store::Admission {
                thread_id: &f.thread,
                prompt: "You are Crew bot **Reviewer** executing Task 2.",
                actor: "crew",
            })
            .unwrap();
        f.store.mark_starting(&r2.id).unwrap();
        f.store.mark_running(&r2.id).unwrap();
        for ev in [
            AgUiEvent::TextMessageStart {
                message_id: "m-t2-pre".into(),
                role: "assistant".into(),
            },
            AgUiEvent::TextMessageContent {
                message_id: "m-t2-pre".into(),
                delta: "Let me inspect the changed files first.".into(),
            },
            AgUiEvent::ToolCallStart {
                tool_call_id: "tc-1".into(),
                tool_call_name: "Read".into(),
            },
            AgUiEvent::ToolCallEnd {
                tool_call_id: "tc-1".into(),
            },
            AgUiEvent::TextMessageStart {
                message_id: "m-t2-final".into(),
                role: "assistant".into(),
            },
            AgUiEvent::TextMessageContent {
                message_id: "m-t2-final".into(),
                delta: "Task 2 review: ".into(),
            },
            AgUiEvent::TextMessageContent {
                message_id: "m-t2-final".into(),
                delta: "all green, zero defects.".into(),
            },
        ] {
            f.store.append_run_event(&r2.id, &ev).unwrap();
        }
        f.store
            .finish_run(&r2.id, RunState::Completed, None)
            .unwrap();

        let reply2 = f
            .store
            .run_assistant_reply(&f.thread, &r2.id)
            .unwrap()
            .expect("turn 2 assistant reply");
        assert_eq!(reply2, "Task 2 review: all green, zero defects.");
        assert!(!reply2.contains("You are Crew bot"));
        assert!(!reply2.contains("Task 1 review"));
        assert!(!reply2.contains("Let me inspect"));

        // Run with no assistant message returns None (never returns the user prompt).
        let r3 = admit(&f.store, &f.thread).unwrap();
        f.store.mark_starting(&r3.id).unwrap();
        f.store.mark_running(&r3.id).unwrap();
        f.store
            .finish_run(&r3.id, RunState::Completed, None)
            .unwrap();
        assert_eq!(
            f.store.run_assistant_reply(&f.thread, &r3.id).unwrap(),
            None
        );
        assert_eq!(f.store.run_assistant_reply(&f.thread, "").unwrap(), None);
    }

    #[test]
    fn run_assistant_reply_falls_back_to_latest_assistant_message_when_trailing_tool_runs() {
        let f = fixture();
        let run = admit(&f.store, &f.thread).unwrap();
        f.store.mark_starting(&run.id).unwrap();
        f.store.mark_running(&run.id).unwrap();
        for ev in [
            AgUiEvent::TextMessageStart {
                message_id: "m-1".into(),
                role: "assistant".into(),
            },
            AgUiEvent::TextMessageContent {
                message_id: "m-1".into(),
                delta: "Applied fix and verified.".into(),
            },
            AgUiEvent::ToolCallStart {
                tool_call_id: "tc-last".into(),
                tool_call_name: "Bash".into(),
            },
            AgUiEvent::ToolCallEnd {
                tool_call_id: "tc-last".into(),
            },
        ] {
            f.store.append_run_event(&run.id, &ev).unwrap();
        }
        f.store
            .finish_run(&run.id, RunState::Completed, None)
            .unwrap();

        assert_eq!(
            f.store
                .run_assistant_reply(&f.thread, &run.id)
                .unwrap()
                .as_deref(),
            Some("Applied fix and verified.")
        );
    }
}
