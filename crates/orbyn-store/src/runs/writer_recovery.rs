//! Recover a failed Codex writer with the original message and a fenced admission.

use orbyn_contracts::{AgUiEvent, Run};
use rusqlite::{OptionalExtension, params};
use serde_json::Value;

use super::{Admission, admit_in};
use crate::Store;
use crate::error::{CoreError, Result};

pub struct WriterRecoveryInput {
    pub prompt: String,
    pub attachments: Vec<String>,
    session: String,
    engine: String,
    pub latest_seq: i64,
    pub exclude_runs: Vec<String>,
}

impl Store {
    /// Read the failed run's own input, never a nearby message from another run.
    pub fn writer_recovery_input(
        &self,
        thread: &str,
        failed: &str,
        engine: &str,
    ) -> Result<WriterRecoveryInput> {
        let conn = self.reader();
        let (session, error, latest_seq): (String, String, i64) = conn
            .query_row(
                "SELECT t.engine_session, r.error,
               t.next_seq-1
             FROM runs r JOIN threads t ON t.id = r.thread_id
             WHERE r.id = ?2 AND r.thread_id = ?1 AND r.state = 'failed' AND r.engine_turn IS NULL
               AND r.engine = ?3 AND t.engine = r.engine AND t.engine_session IS NOT NULL
               AND r.id = (SELECT id FROM runs WHERE thread_id = ?1 ORDER BY rowid DESC LIMIT 1)",
                params![thread, failed, engine],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?
            .ok_or_else(|| {
                CoreError::Invalid("This run is no longer available for recovery.".into())
            })?;
        let legacy = format!("thread {session} already has an active writer");
        if !error.starts_with("Codex session busy: ") && error != legacy {
            return Err(CoreError::Invalid(
                "This run did not fail because its Codex session was busy.".into(),
            ));
        }
        let mut statement =
            conn.prepare("SELECT event FROM thread_events WHERE run_id = ?1 ORDER BY seq")?;
        let rows = statement.query_map([failed], |row| row.get::<_, String>(0))?;
        let mut prompt = None;
        let mut attachments = Vec::new();
        for row in rows {
            let event: AgUiEvent = serde_json::from_str(&row?)?;
            match event {
                AgUiEvent::TextMessageContent { message_id, delta }
                    if message_id == format!("{failed}:prompt") =>
                {
                    prompt.get_or_insert_with(String::new).push_str(&delta);
                }
                AgUiEvent::Custom { name, value } if name == "user.attachments" => {
                    let sent = value
                        .get("attachments")
                        .and_then(Value::as_array)
                        .ok_or_else(|| {
                            CoreError::Invalid(
                                "The original attachments cannot be recovered.".into(),
                            )
                        })?;
                    for attachment in sent {
                        let id = attachment
                            .get("id")
                            .and_then(Value::as_str)
                            .ok_or_else(|| {
                                CoreError::Invalid(
                                    "The original attachments cannot be recovered.".into(),
                                )
                            })?;
                        attachments.push(id.to_owned());
                    }
                }
                _ => {}
            }
        }
        let prompt = prompt.ok_or_else(|| {
            CoreError::Invalid("The original message cannot be recovered.".into())
        })?;
        let mut exclude_runs = vec![failed.to_owned()];
        let mut previous = conn.prepare("SELECT r.id, r.error,
            (SELECT json_extract(event, '$.delta') FROM thread_events
             WHERE run_id = r.id AND json_extract(event, '$.type') = 'TEXT_MESSAGE_CONTENT'
               AND json_extract(event, '$.messageId') = r.id || ':prompt' LIMIT 1), r.state, r.engine_turn
            FROM runs r WHERE r.thread_id = ?1 AND r.rowid < (SELECT rowid FROM runs WHERE id = ?2)
            ORDER BY r.rowid DESC")?;
        let prior = previous.query_map(params![thread, failed], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        })?;
        for row in prior {
            let (id, prior_error, prior_prompt, state, turn) = row?;
            let busy = prior_error
                .as_deref()
                .is_some_and(|e| e.starts_with("Codex session busy: ") || e == legacy);
            if !busy
                || state != "failed"
                || turn.is_some()
                || prior_prompt.as_deref() != Some(prompt.as_str())
            {
                break;
            }
            exclude_runs.push(id);
        }
        Ok(WriterRecoveryInput {
            prompt,
            attachments,
            session,
            engine: engine.to_owned(),
            latest_seq,
            exclude_runs,
        })
    }

    /// Fence the failed run and its session in the same transaction as admission.
    pub fn admit_writer_recovery(
        &self,
        thread: &str,
        failed: &str,
        input: &WriterRecoveryInput,
        actor: &str,
    ) -> Result<Run> {
        self.run_changed(self.commit(|tx, appended| {
            let unchanged: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM runs r JOIN threads t ON t.id = r.thread_id
                 WHERE r.id = ?2 AND r.thread_id = ?1 AND r.state = 'failed' AND r.engine_turn IS NULL
                   AND r.engine = ?5 AND t.engine = r.engine AND t.engine_session = ?3
                   AND t.next_seq - 1 = ?4
                   AND r.id = (SELECT id FROM runs WHERE thread_id = ?1 ORDER BY rowid DESC LIMIT 1))",
                params![thread, failed, input.session, input.latest_seq, input.engine], |row| row.get(0))?;
            if !unchanged { return Err(CoreError::StaleOwner); }
            let run = admit_in(tx, appended, &self.epoch, &Admission { thread_id: thread, prompt: &input.prompt, actor })?;
            tx.execute("UPDATE runs SET crew_note = (SELECT crew_note FROM runs WHERE id = ?2),
                (queued_message_id, queued_destination) = (SELECT queued_message_id, queued_destination FROM runs WHERE id = ?2) WHERE id = ?1", params![run.id, failed])?;
            Ok(run)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{open, thread};
    use super::*;
    use orbyn_contracts::RunState;
    use serde_json::json;

    #[test]
    fn writer_recovery_is_fenced_and_replays_the_failed_runs_own_input() {
        let (_dir, store, project) = open();
        let thread = thread(&store, &project, "codex", None);
        let first = store
            .admit_run(Admission {
                thread_id: &thread,
                prompt: "first",
                actor: "tester",
            })
            .unwrap();
        store
            .set_engine_session(&first.id, "fixture-session")
            .unwrap();
        store
            .finish_run(&first.id, RunState::Completed, None)
            .unwrap();
        let failed = store
            .admit_run(Admission {
                thread_id: &thread,
                prompt: "crew results",
                actor: "crew",
            })
            .unwrap();
        store
            .writer()
            .execute("UPDATE runs SET crew_note = 1 WHERE id = ?1", [&failed.id])
            .unwrap();
        store
            .writer()
            .execute(
                "UPDATE runs SET queued_message_id = 'fixture-queued' WHERE id = ?1",
                [&failed.id],
            )
            .unwrap();
        store
            .append_run_event(
                &failed.id,
                &AgUiEvent::Custom {
                    name: "user.attachments".into(),
                    value: json!({"attachments": [{"id": "fixture-attachment"}]}),
                },
            )
            .unwrap();
        store
            .finish_run(
                &failed.id,
                RunState::Failed,
                Some("thread fixture-session already has an active writer"),
            )
            .unwrap();
        let input = store
            .writer_recovery_input(&thread, &failed.id, "codex")
            .unwrap();
        assert_eq!(input.prompt, "crew results");
        assert_eq!(input.attachments, ["fixture-attachment"]);
        let prior = store
            .handoff_excluding_runs(&thread, input.latest_seq, &input.exclude_runs)
            .unwrap();
        assert!(prior.contains("first"));
        assert!(!prior.contains("crew results"));
        let retried = store
            .admit_writer_recovery(&thread, &failed.id, &input, "tester")
            .unwrap();
        assert!(store.run_is_crew_note(&retried.id).unwrap());
        let queued: Option<String> = store
            .reader()
            .query_row(
                "SELECT queued_message_id FROM runs WHERE id = ?1",
                [&retried.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(queued.as_deref(), Some("fixture-queued"));
        assert!(matches!(
            store.admit_writer_recovery(&thread, &failed.id, &input, "tester"),
            Err(CoreError::StaleOwner)
        ));
        store
            .finish_run(
                &retried.id,
                RunState::Failed,
                Some("Codex session busy: wait"),
            )
            .unwrap();
        store
            .append_thread_event(
                &thread,
                &AgUiEvent::TextMessageStart {
                    message_id: "crew-result".into(),
                    role: "assistant".into(),
                },
            )
            .unwrap();
        store
            .append_thread_event(
                &thread,
                &AgUiEvent::TextMessageContent {
                    message_id: "crew-result".into(),
                    delta: "builder completed".into(),
                },
            )
            .unwrap();
        let input = store
            .writer_recovery_input(&thread, &retried.id, "codex")
            .unwrap();
        assert_eq!(input.exclude_runs, vec![retried.id, failed.id]);
        let handoff = store
            .handoff_excluding_runs(&thread, input.latest_seq, &input.exclude_runs)
            .unwrap();
        assert!(handoff.contains("first"));
        assert!(handoff.contains("builder completed"));
        assert!(!handoff.contains("crew results"));
    }

    #[test]
    fn writer_recovery_rejects_non_writer_errors_and_started_turns() {
        let (_dir, store, project) = open();
        let thread = thread(&store, &project, "codex", None);
        for (error, started) in [
            ("different failure", false),
            ("thread another-session already has an active writer", false),
            ("Codex session busy: test", true),
        ] {
            let run = store
                .admit_run(Admission {
                    thread_id: &thread,
                    prompt: "test",
                    actor: "tester",
                })
                .unwrap();
            store
                .set_engine_session(&run.id, "fixture-session")
                .unwrap();
            if started {
                store.set_engine_turn(&run.id, "turn-1").unwrap();
            }
            store
                .finish_run(&run.id, RunState::Failed, Some(error))
                .unwrap();
            assert!(
                store
                    .writer_recovery_input(&thread, &run.id, "codex")
                    .is_err()
            );
        }
    }
}
