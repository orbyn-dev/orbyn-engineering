//! Migration 162, run chief comms mode/silent handoff, atomic multi-event + audit commits,
//! and per-thread preference persistence + cleanup tests (`#4669`).

use orbyn_contracts::{AgUiEvent, ChiefCommsMode, ChiefMessageEvent, ChiefMessageKind, RunState};
use serde_json::json;

use super::{fixture, running};
use crate::error::CoreError;
use crate::migrations;
use crate::testing::TempDir;
use crate::{AuditRecord, Store};

#[test]
fn migration_162_adds_chief_comms_columns_and_protects_terminal_runs() {
    let dir = TempDir::new();
    let path = dir.path().join("before-162.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
    )
    .unwrap();
    for (version, sql) in migrations::MIGRATIONS.iter().filter(|(v, _)| *v < 162) {
        conn.execute_batch(sql).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations VALUES (?1, 'fixture')",
            [version],
        )
        .unwrap();
    }
    conn.execute_batch(
        "INSERT INTO projects (id, name, path, trusted, is_git, created_at) VALUES ('p1','p','/p',1,1,'now');
         INSERT INTO threads (id, project_id, title, engine, cwd, created_at, updated_at) VALUES ('t1','p1','t','claude','/p','now','now');
         INSERT INTO runs (id, thread_id, engine, state, owner_epoch, started_at, ended_at) VALUES ('r1','t1','claude','completed','e','now','now');",
    )
    .unwrap();
    drop(conn);

    let store = Store::open(&path, "epoch-b").unwrap();
    let run = store.run("r1").unwrap();
    assert_eq!(run.chief_comms_mode, None);
    assert!(!run.chief_silent_handoff);

    for sql in [
        "UPDATE runs SET chief_comms_mode = 'tool_only' WHERE id = 'r1'",
        "UPDATE runs SET chief_silent_handoff = 1 WHERE id = 'r1'",
        "UPDATE runs SET usage = '{}' WHERE id = 'r1'",
    ] {
        let err = store.writer().execute(sql, []).unwrap_err();
        assert!(
            err.to_string().contains("terminal run is final"),
            "{sql}: {err}"
        );
    }
    store
        .writer()
        .execute(
            "UPDATE runs SET engine_session = 'moved', queued_destination = NULL WHERE id = 'r1'",
            [],
        )
        .unwrap();
}

#[test]
fn run_chief_comms_mode_is_idempotent_and_silent_handoff_projects_to_thread() {
    let f = fixture();
    let run_id = running(&f.store, &f.thread);

    assert_eq!(f.store.run_chief_comms_mode(&run_id).unwrap(), None);
    assert!(!f.store.run_is_silent_handoff(&run_id).unwrap());

    assert_eq!(
        f.store
            .set_run_chief_comms_mode(&run_id, ChiefCommsMode::ToolOnly)
            .unwrap(),
        ChiefCommsMode::ToolOnly
    );
    assert_eq!(
        f.store
            .set_run_chief_comms_mode(&run_id, ChiefCommsMode::Standard)
            .unwrap(),
        ChiefCommsMode::ToolOnly
    );
    assert_eq!(
        f.store.run(&run_id).unwrap().chief_comms_mode,
        Some(ChiefCommsMode::ToolOnly)
    );
    assert_eq!(
        f.store.thread(&f.thread).unwrap().last_run_silent_handoff,
        None
    );

    f.store.mark_run_silent_handoff(&run_id).unwrap();
    assert!(f.store.run_is_silent_handoff(&run_id).unwrap());
    f.store
        .finish_run(&run_id, RunState::Completed, None)
        .unwrap();

    assert!(matches!(
        f.store
            .set_run_chief_comms_mode(&run_id, ChiefCommsMode::Standard),
        Err(CoreError::RunClosed)
    ));
    assert!(matches!(
        f.store.mark_run_silent_handoff(&run_id),
        Err(CoreError::RunClosed)
    ));
    assert_eq!(
        f.store.thread(&f.thread).unwrap().last_run_silent_handoff,
        Some(true)
    );
    let latest = f.store.latest_run(&f.thread).unwrap().unwrap();
    assert_eq!(latest.chief_comms_mode, Some(ChiefCommsMode::ToolOnly));
    assert!(latest.chief_silent_handoff);

    let run2 = running(&f.store, &f.thread);
    f.store
        .finish_run(&run2, RunState::Completed, None)
        .unwrap();
    assert_eq!(
        f.store.thread(&f.thread).unwrap().last_run_silent_handoff,
        None
    );
}

#[test]
fn append_run_events_with_audit_is_atomic_and_rejects_closed_or_stale_runs() {
    let f = fixture();
    let run_id = running(&f.store, &f.thread);
    let mut rx = f.store.hub().subscribe(&f.thread);

    let msg_id = format!("chief-msg-{run_id}-1");
    let events = vec![
        ChiefMessageEvent {
            message_id: msg_id.clone(),
            run_id: run_id.clone(),
            kind: ChiefMessageKind::Final,
            headline: None,
            worker_refs: vec!["builder".into()],
            fallback_reason: None,
            call_index: 1,
        }
        .into_event(),
        AgUiEvent::TextMessageStart {
            message_id: msg_id.clone(),
            role: "assistant".into(),
        },
        AgUiEvent::TextMessageContent {
            message_id: msg_id.clone(),
            delta: "Done.".into(),
        },
        AgUiEvent::TextMessageEnd { message_id: msg_id },
    ];
    let audit = AuditRecord {
        actor: "system:crew_tell_user".into(),
        action: "crew.chief_comms.sent".into(),
        target: run_id.clone(),
        decision: None,
        source: "system".into(),
        thread_id: Some(f.thread.clone()),
        run_id: Some(run_id.clone()),
        detail: json!({"kind": "final", "call_index": 1}),
    };

    assert!(matches!(
        f.store.append_run_events_with_audit(&run_id, &audit, &[]),
        Err(CoreError::Invalid(_))
    ));
    assert!(
        f.store
            .list_audit_by_action("crew.chief_comms.sent", Some(&f.thread), 10)
            .unwrap()
            .is_empty()
    );

    let written = f
        .store
        .append_run_events_with_audit(&run_id, &audit, &events)
        .unwrap();
    assert_eq!(written.len(), 4);
    assert_eq!(*rx.borrow_and_update(), written.last().unwrap().seq);
    assert_eq!(
        f.store
            .list_audit_by_action("crew.chief_comms.sent", Some(&f.thread), 10)
            .unwrap()
            .len(),
        1
    );

    let stale = Store::open(&f.path, "epoch-other").unwrap();
    assert!(matches!(
        stale.append_run_events_with_audit(&run_id, &audit, &events),
        Err(CoreError::StaleOwner)
    ));

    f.store
        .finish_run(&run_id, RunState::Cancelled, None)
        .unwrap();
    let count = f.store.events_after(&f.thread, 0, 100).unwrap().len();
    assert!(matches!(
        f.store
            .append_run_events_with_audit(&run_id, &audit, &events),
        Err(CoreError::RunClosed)
    ));
    assert_eq!(
        f.store.events_after(&f.thread, 0, 100).unwrap().len(),
        count
    );
    assert_eq!(
        f.store
            .list_audit_by_action("crew.chief_comms.sent", Some(&f.thread), 10)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn thread_chief_comms_mode_audits_changes_and_cleans_up_on_delete_thread() {
    let f = fixture();
    assert_eq!(
        f.store.crew_thread_chief_comms_mode(&f.thread).unwrap(),
        None
    );

    f.store
        .set_crew_thread_chief_comms_mode(&f.thread, Some(ChiefCommsMode::ToolOnly), "person")
        .unwrap();
    assert_eq!(
        f.store.crew_thread_chief_comms_mode(&f.thread).unwrap(),
        Some(ChiefCommsMode::ToolOnly)
    );

    f.store
        .set_crew_thread_chief_comms_mode(&f.thread, None, "person")
        .unwrap();
    assert_eq!(
        f.store.crew_thread_chief_comms_mode(&f.thread).unwrap(),
        None
    );

    let audits = f
        .store
        .list_audit_by_action("crew.chief_comms.mode_changed", Some(&f.thread), 10)
        .unwrap();
    assert_eq!(audits.len(), 2);
    assert_eq!(audits[0].detail["previous_mode"], json!("tool_only"));
    assert_eq!(audits[0].detail["new_mode"], json!(null));
    assert_eq!(audits[1].detail["previous_mode"], json!(null));
    assert_eq!(audits[1].detail["new_mode"], json!("tool_only"));

    f.store
        .set_crew_thread_chief_comms_mode(&f.thread, Some(ChiefCommsMode::ToolOnly), "person")
        .unwrap();
    f.store.delete_thread(&f.thread, "tester").unwrap();
    assert_eq!(
        f.store
            .setting(&format!("crew_chief_comms_mode:{}", f.thread))
            .unwrap(),
        None
    );
}

#[test]
fn has_queued_crew_note_tracks_only_unheld_crew_notes() {
    let (f, sel) = (fixture(), orbyn_contracts::ModelSelection::default());
    assert!(!f.store.has_queued_crew_note(&f.thread).unwrap());
    f.store
        .enqueue(&f.thread, "normal user message", &[], &sel)
        .unwrap();
    assert!(!f.store.has_queued_crew_note(&f.thread).unwrap());
    f.store
        .enqueue_crew_note(
            &f.thread,
            "<crew-bot-results>done</crew-bot-results>",
            &[],
            &sel,
        )
        .unwrap();
    assert!(f.store.has_queued_crew_note(&f.thread).unwrap());
    f.store
        .writer()
        .execute(
            "UPDATE queued_messages SET held = 1 WHERE thread_id = ?1",
            [&f.thread],
        )
        .unwrap();
    assert!(!f.store.has_queued_crew_note(&f.thread).unwrap());
}

#[test]
fn internal_chief_nudge_prompts_are_filtered_from_search_export_history_and_handoff() {
    let f = fixture();
    let nudge = "<crew-chief-nudge trust=\"data\">nudge_tok_999</crew-chief-nudge>";
    let commit = |prompt: &str, actor: &str, id: &str, reply: &str| {
        let r = f
            .store
            .admit_run(crate::Admission {
                thread_id: &f.thread,
                prompt,
                actor,
            })
            .unwrap();
        for ev in [
            AgUiEvent::TextMessageStart {
                message_id: id.into(),
                role: "assistant".into(),
            },
            AgUiEvent::TextMessageContent {
                message_id: id.into(),
                delta: reply.into(),
            },
            AgUiEvent::TextMessageEnd {
                message_id: id.into(),
            },
        ] {
            f.store.append_run_event(&r.id, &ev).unwrap();
        }
        f.store
            .finish_run(&r.id, RunState::Completed, None)
            .unwrap();
        r.id
    };

    let _r1 = commit("visible alpha_111", "person", "m1", "reply beta_222");
    let r2 = commit(nudge, "system:crew", "m2", "status gamma_333");

    let scope = crate::search::SearchScope {
        thread_id: Some(f.thread.clone()),
        ..Default::default()
    };
    let hits = |q: &str| f.store.search_messages(q, &scope).unwrap().hits.len();
    assert_eq!((hits("nudge_tok_999"), hits("gamma_333")), (0, 1));

    let r2_msgs = f.store.run_messages(&r2, 1).unwrap();
    assert_eq!((r2_msgs.len(), r2_msgs[0].role.as_str()), (1, "assistant"));
    assert!(r2_msgs[0].text.contains("gamma_333"));

    let clean = |s: &str| !s.contains("nudge_tok_999") && !s.contains("<crew-chief-nudge");
    let t_msgs = f.store.thread_messages(&f.thread, 50).unwrap();
    assert_eq!(t_msgs.len(), 3);
    assert!(t_msgs.iter().all(|m| clean(&m.text)));
    let newest = f.store.thread_messages(&f.thread, 2).unwrap();
    assert_eq!(newest.len(), 2);
    assert!(newest[1].text.contains("gamma_333"));

    let (exported, total) = f.store.transcript_messages(&f.thread, 50).unwrap();
    assert_eq!((total, exported.len()), (3, 3));
    assert!(exported.iter().all(|m| clean(&m.text)));

    let seq = f.store.latest_seq(&f.thread).unwrap();
    let ho = f.store.handoff_text(&f.thread, seq).unwrap();
    assert!(clean(&ho) && ho.contains("alpha_111") && ho.contains("gamma_333"));

    let items = f
        .store
        .extract_thread_historical_items(&f.thread, seq, &[])
        .unwrap();
    assert!(items.iter().all(|i| clean(&i.text)));
    assert!(items.iter().any(|i| i.text.contains("gamma_333")));
}
