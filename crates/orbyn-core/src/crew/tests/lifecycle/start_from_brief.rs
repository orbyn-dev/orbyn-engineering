//! A person starts a task from a brief (Crew Preview), on fake engines. The fixed refusals, the secret scan, the server-side
//! evidence read, the one task a start stores, the five second gap, and a key that no goal or evidence path can widen.

use std::collections::BTreeMap;
#[cfg(unix)]
use std::path::Path;
use std::sync::Arc;
#[cfg(unix)]
use std::time::Duration;

use orbyn_contracts as wire;
use orbyn_contracts::{
    AutopilotMode, CrewError, CrewTaskFromBrief, ErrorCode, PermissionMode, ProfileDraft,
    ProfileGrant, ProfileTier,
};
use serde_json::{Value, json};

use crate::crew::background_start::refusal;
#[cfg(unix)]
use crate::crew::background_start::write_entries;
use crate::crew::capacity::Priority;
use crate::crew::fixtures::git;
use crate::crew::person_start::{
    PROFILE_UNKNOWN, SECRET_REFUSED, START_GAP_SECS, cut_bytes, terminal_block_text,
};
use crate::crew::redact;
use crate::crew::tests::support::harness::{Turn, World, world, world_with};
use crate::error::CoreError;
use crate::host::blocks::TerminalBlocks;
use crate::redaction::Redactor;
use crate::store::NewProject;

fn project(w: &World) -> String {
    w.core.store.thread(&w.lead).unwrap().project_id
}

fn body(project: &str, goal: &str, brief: &str) -> CrewTaskFromBrief {
    CrewTaskFromBrief {
        project: project.to_owned(),
        goal: goal.to_owned(),
        brief: brief.to_owned(),
        plan_step: None,
        evidence: None,
        profile: None,
        ack_grants: Vec::new(),
        seen_revision: None,
    }
}

/// A second trusted git project in the world's folder, with one file committed.
fn git_project(w: &World, name: &str) -> String {
    let path = w._dir.path().join(name);
    std::fs::create_dir_all(path.join("src")).unwrap();
    std::fs::write(path.join("src/base.txt"), "base\n").unwrap();
    git(&path, &["init", "-q"]);
    git(&path, &["add", "."]);
    git(&path, &["commit", "-q", "-m", "base"]);
    let path_text = path.to_string_lossy();
    let project = w
        .core
        .store
        .add_project(NewProject {
            path: &path_text,
            name,
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    w.core.store.trust_project(&project.id, "user").unwrap();
    project.id
}

fn brief_inputs(task: &str, w: &World) -> Vec<String> {
    w.core
        .store
        .crew_brief(task)
        .unwrap()
        .unwrap()
        .inputs
        .into_iter()
        .filter_map(|input| match input {
            wire::BriefInput::Text { text } => Some(text.as_str().to_owned()),
            _ => None,
        })
        .collect()
}

fn key_scope(task: &str, w: &World) -> Value {
    let key = w.core.store.crew_answer_key(task).unwrap().unwrap();
    key.checks
        .iter()
        .find(|check| check.id.as_str() == "chk-scope")
        .unwrap()
        .params["only"]
        .clone()
}

/// A terminal block on the world's lead thread: `output` printed between the marks, then the block ends.
#[cfg(unix)]
async fn evidence_block(w: &World, output: &str) -> wire::CrewTaskEvidence {
    use crate::host::terminal::{PtySpec, TerminalLabel};

    let script = format!("printf '\\033]133;C\\007{output}\\n\\033]133;D;0\\007'; sleep 1");
    w.core
        .terminals
        .open_named(
            &w.lead,
            "main",
            TerminalLabel::default(),
            PtySpec {
                program: "/bin/sh".into(),
                args: vec!["-c".into(), script.into()],
                cwd: w.repo.clone(),
                cols: 80,
                rows: 24,
                engine: false,
            },
        )
        .unwrap();
    let blocks = w
        .core
        .terminals
        .named(&w.lead, "main")
        .unwrap()
        .blocks()
        .unwrap();
    let id = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Ok(list) = blocks.list(None, 10)
                && let Some(block) = list.blocks.iter().find(|block| block.ended_at.is_some())
            {
                break block.id.clone();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the terminal block ends");
    wire::CrewTaskEvidence {
        kind: wire::CrewTaskEvidenceKind::TerminalBlock,
        thread: w.lead.clone(),
        terminal: "main".into(),
        block: id,
    }
}

#[tokio::test]
async fn one_start_stores_one_medium_person_started_task_and_answers_its_card() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let project = project(&w);
    let answer = w
        .core
        .crew_start_from_brief(
            &body(&project, "Fix the flaky test.", "Make it reliable."),
            "user",
        )
        .await
        .unwrap();
    let task = w.core.store.crew_task(&answer.task_id).unwrap().unwrap();
    assert_eq!(
        w.core.store.crew_tasks_led_by(&task.crew_id).unwrap().len(),
        1,
        "one task for the new lead thread"
    );
    assert_eq!(
        w.core.store.crew_task_capacity(&task.id).unwrap(),
        (Priority::Medium, false),
        "a person's start is Medium and person-started"
    );
    let lead = w.core.store.thread(&task.crew_id).unwrap();
    assert_eq!(lead.title, "Fix the flaky test.");
    let card = answer.card.as_ref().expect("the card is built");
    assert_eq!(card.id, task.id);
    assert_eq!(card.name, "Fix the flaky test.");
    assert_eq!(key_scope(&task.id, &w), json!(["src/**"]));
    assert_eq!(card.kind, "implement");
    assert_eq!(card.state, task.state);
    assert_eq!(card.state, "running");
    assert!(!card.could_not_start);
    let brief = w.core.store.crew_brief(&task.id).unwrap().unwrap();
    assert_eq!(brief.kind, wire::BriefKind::Implement);
    assert_eq!(brief.outcome, "Fix the flaky test.");
    assert_eq!(brief_inputs(&task.id, &w), ["Make it reliable.".to_owned()]);

    let rows = w.core.store.list_audit(None, 200).unwrap();
    let row = rows
        .iter()
        .find(|row| row.action == "crew.task.start_from_brief")
        .expect("the start's audit row");
    assert_eq!(row.actor, "user");
    assert_eq!(row.target, task.id);
    assert_eq!(row.thread_id.as_deref(), Some(task.crew_id.as_str()));
    assert_eq!(row.detail["task"], task.id);
    assert_eq!(row.detail["project"], project);
    assert_eq!(row.detail["files"], 1);
    assert_eq!(row.detail["evidence_bytes"], 0);
    assert!(!row.detail.to_string().contains("flaky"));
}

#[tokio::test]
async fn the_goal_and_brief_caps_are_inclusive() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let project = project(&w);
    let goal = "g".repeat(200);
    let brief = "b".repeat(8000);
    let answer = w
        .core
        .crew_start_from_brief(&body(&project, &goal, &brief), "user")
        .await
        .unwrap();
    let stored = w.core.store.crew_brief(&answer.task_id).unwrap().unwrap();
    assert_eq!(stored.outcome, goal);
    assert_eq!(brief_inputs(&answer.task_id, &w), vec![brief]);
}

#[tokio::test]
async fn a_second_start_in_the_same_project_within_the_gap_is_too_soon() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let project = project(&w);
    let payload = body(&project, "First task.", "Do the first thing.");
    w.core
        .crew_start_from_brief_within(&payload, "user", START_GAP_SECS)
        .await
        .unwrap();
    let error = w
        .core
        .crew_start_from_brief_within(&payload, "user", START_GAP_SECS)
        .await
        .unwrap_err();
    assert_eq!((error.status(), error.code()), (409, "too_soon"));
    assert_eq!(
        error.public_message(),
        "It is too soon to start another task for this project. Wait a few seconds and try again."
    );
    // The gap is per project: another project starts at once.
    let other = git_project(&w, "other");
    w.core
        .crew_start_from_brief_within(
            &body(&other, "Second task.", "Do the second thing."),
            "user",
            START_GAP_SECS,
        )
        .await
        .unwrap();
    // A test's own gap is what it asks for; zero turns the guard off.
    w.core
        .crew_start_from_brief_within(
            &body(&project, "Third task.", "Do the third thing."),
            "user",
            0,
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn a_secret_in_the_goal_or_brief_is_refused_and_nothing_is_stored() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let project = project(&w);
    let secret = format!("sk-{}", "a1".repeat(12));
    let threads = w
        .core
        .store
        .list_threads(Some(project.as_str()), false)
        .unwrap()
        .len();
    let audits = w.core.store.list_audit(None, 500).unwrap().len();
    for (goal, brief) in [
        (format!("Use {secret} now"), "A clean brief.".to_owned()),
        ("A clean goal.".to_owned(), format!("Use {secret} now")),
    ] {
        let error = w
            .core
            .crew_start_from_brief(&body(&project, &goal, &brief), "user")
            .await
            .unwrap_err();
        assert_eq!((error.status(), error.code()), (400, "invalid_input"));
        assert_eq!(error.public_message(), SECRET_REFUSED);
        assert!(!error.public_message().contains(secret.as_str()));
    }
    assert_eq!(
        w.core
            .store
            .list_threads(Some(project.as_str()), false)
            .unwrap()
            .len(),
        threads
    );
    assert_eq!(w.core.store.list_audit(None, 500).unwrap().len(), audits);
}

#[tokio::test]
async fn the_project_and_evidence_errors_are_their_fixed_answers() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let project = project(&w);
    let error = w
        .core
        .crew_start_from_brief(&body("no-such-project", "A goal.", "A brief."), "user")
        .await
        .unwrap_err();
    assert_eq!((error.status(), error.code()), (404, "not_found"));

    let untrusted_path = w._dir.path().join("untrusted");
    std::fs::create_dir_all(&untrusted_path).unwrap();
    let untrusted_text = untrusted_path.to_string_lossy();
    let untrusted = w
        .core
        .store
        .add_project(NewProject {
            path: &untrusted_text,
            name: "untrusted",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let error = w
        .core
        .crew_start_from_brief(&body(&untrusted.id, "A goal.", "A brief."), "user")
        .await
        .unwrap_err();
    assert_eq!((error.status(), error.code()), (403, "folder_untrusted"));

    let other = git_project(&w, "other");
    let other_thread = w
        .core
        .store
        .create_thread(crate::store::NewThread {
            project_id: other,
            title: "other".into(),
            engine: "alpha".into(),
            model: None,
            cwd: w.repo.to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let mut payload = body(&project, "A goal.", "A brief.");
    payload.evidence = Some(wire::CrewTaskEvidence {
        kind: wire::CrewTaskEvidenceKind::TerminalBlock,
        thread: other_thread.id,
        terminal: "main".into(),
        block: "no-block".into(),
    });
    let error = w
        .core
        .crew_start_from_brief(&payload, "user")
        .await
        .unwrap_err();
    assert_eq!((error.status(), error.code()), (404, "not_found"));
    assert_eq!(error.public_message(), "terminal block not found");
}

#[tokio::test]
async fn an_unknown_profile_is_refused_and_its_lead_thread_is_taken_back() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let project = project(&w);
    let threads = w
        .core
        .store
        .list_threads(Some(project.as_str()), false)
        .unwrap()
        .len();
    let mut payload = body(&project, "A goal.", "A brief.");
    payload.profile = Some("no-such-profile".into());
    let error = w
        .core
        .crew_start_from_brief(&payload, "user")
        .await
        .unwrap_err();
    assert_eq!((error.status(), error.code()), (400, "invalid_input"));
    assert_eq!(error.public_message(), PROFILE_UNKNOWN);
    assert_eq!(
        w.core
            .store
            .list_threads(Some(project.as_str()), false)
            .unwrap()
            .len(),
        threads
    );
    assert!(
        w.core
            .store
            .list_audit(None, 500)
            .unwrap()
            .iter()
            .all(|row| row.action != "crew.task.start_from_brief")
    );
}

#[cfg(unix)]
#[tokio::test]
async fn the_evidence_is_read_server_side_and_becomes_a_text_input() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let project = project(&w);
    let evidence = evidence_block(&w, "the failing test printed line 7").await;
    let mut payload = body(&project, "Fix the test.", "Use the evidence.");
    payload.evidence = Some(evidence);
    let answer = w
        .core
        .crew_start_from_brief(&payload, "user")
        .await
        .unwrap();
    let inputs = brief_inputs(&answer.task_id, &w);
    assert_eq!(inputs[0], "Use the evidence.");
    assert!(
        inputs
            .iter()
            .any(|text| text.contains("the failing test printed line 7")),
        "{inputs:?}"
    );
    assert_eq!(key_scope(&answer.task_id, &w), json!(["src/**"]));
}

#[cfg(unix)]
#[tokio::test]
async fn a_goal_path_and_an_evidence_path_cannot_widen_the_key() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let project = project(&w);
    let evidence = evidence_block(&w, "the build wrote ../outside-project/leak.txt").await;
    let mut payload = body(
        &project,
        "Change /etc/passwd and ../../outside/notes.txt.",
        "Follow the evidence.",
    );
    payload.evidence = Some(evidence);
    let answer = w
        .core
        .crew_start_from_brief(&payload, "user")
        .await
        .unwrap();
    let writable = write_entries(Path::new(&w.repo)).await.unwrap();
    assert_eq!(
        key_scope(&answer.task_id, &w),
        json!(writable),
        "the goal and evidence may not add a path to the key"
    );
    assert_eq!(writable, vec!["src/**".to_owned()]);
    let text = serde_json::to_string(
        &w.core
            .store
            .crew_answer_key(&answer.task_id)
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert!(!text.contains("etc"), "{text}");
    assert!(!text.contains("outside"), "{text}");
}

#[test]
fn a_client_sent_output_is_refused_by_the_wire_type() {
    let clean = json!({
        "project": "p", "goal": "g", "brief": "b",
    });
    let parsed: CrewTaskFromBrief = serde_json::from_value(clean.clone()).unwrap();
    assert!(parsed.evidence.is_none());
    assert!(parsed.ack_grants.is_empty());
    assert!(parsed.seen_revision.is_none());
    let with_profile = json!({
        "project": "p", "goal": "g", "brief": "b",
        "profile": "01j0", "seen_revision": 2, "ack_grants": ["full_access", "autopilot_full"],
    });
    let parsed_profile: CrewTaskFromBrief = serde_json::from_value(with_profile).unwrap();
    assert_eq!(parsed_profile.seen_revision, Some(2));
    assert_eq!(
        parsed_profile.ack_grants,
        vec![ProfileGrant::FullAccess, ProfileGrant::AutopilotFull]
    );
    let mut top = clean.clone();
    top["output"] = json!("client text");
    let error = serde_json::from_value::<CrewTaskFromBrief>(top).unwrap_err();
    assert!(
        error.to_string().contains("unknown field `output`"),
        "{error}"
    );
    let mut nested = clean;
    nested["evidence"] = json!({
        "kind": "terminal_block", "thread": "t", "terminal": "main", "block": "b",
        "output": "client text",
    });
    let error = serde_json::from_value::<CrewTaskFromBrief>(nested).unwrap_err();
    assert!(
        error.to_string().contains("unknown field `output`"),
        "{error}"
    );
}

#[test]
fn a_terminal_block_is_read_whole_and_a_running_one_is_not_found() {
    let blocks = TerminalBlocks::new(
        Some(Arc::new(
            crate::operations::host_facade::TerminalBlockRedactor(Arc::new(Redactor::default())),
        )),
        "thread",
        "main",
    );
    let secret = format!("sk-{}", "a1".repeat(12));
    let mut chunk = Vec::new();
    chunk.extend_from_slice(b"\x1b]133;C\x07");
    chunk.extend_from_slice(format!("line one\n{secret}\nline three\n").as_bytes());
    chunk.extend_from_slice(b"\x1b]133;D;0\x07");
    blocks.push(&chunk);
    let id = blocks.list(None, 10).unwrap().blocks[0].id.clone();
    let raw = terminal_block_text(&blocks, &id).unwrap();
    assert_eq!(raw, format!("line one\n{secret}\nline three\n"));
    let error = crate::crew::refuse_secret(&json!({ "evidence": raw })).unwrap_err();
    assert_eq!(error.code, ErrorCode::SecretDetected);
    assert!(!error.message.contains(secret.as_str()));
    let redacted = redact(&raw);
    assert!(!redacted.contains(secret.as_str()));
    assert!(redacted.contains("[redacted]"));

    blocks.push(b"\x1b]133;C\x07still running\n");
    let running = blocks.list(None, 10).unwrap().blocks[1].id.clone();
    let error = terminal_block_text(&blocks, &running).unwrap_err();
    assert_eq!((error.status(), error.code()), (404, "not_found"));
}

#[test]
fn the_evidence_cut_is_16_kib_and_never_splits_a_character() {
    let text = format!("{}é", "x".repeat(16 * 1024 - 1));
    let cut = cut_bytes(&text, 16 * 1024);
    assert_eq!(cut.len(), 16 * 1024 - 1);
    assert!(cut.is_char_boundary(cut.len()));
    assert_eq!(cut_bytes("short", 16 * 1024), "short");
}

#[test]
fn the_start_refusals_keep_the_plain_errors_the_other_starts_give() {
    let budget = CrewError::new(
        ErrorCode::NotAuthorized,
        "The crew has spent its turn budget. Review it in Settings › Crew & Bots › Advanced.",
    );
    let mapped = refusal(budget);
    assert_eq!((mapped.status(), mapped.code()), (403, "policy_denied"));
    assert_eq!(
        mapped.public_message(),
        "The crew has spent its turn budget. Review it in Settings › Crew & Bots › Advanced."
    );

    let disk = CrewError::disk_low(
        "Not started: 1 MB free, Crew needs 5 GB. Free space and try again.",
        1,
        5,
    );
    let mapped = refusal(disk);
    assert_eq!((mapped.status(), mapped.code()), (403, "policy_denied"));
    assert!(matches!(mapped, CoreError::DiskLow(_)));

    let capacity = CrewError::new(
        ErrorCode::NotAuthorized,
        "review capacity: 3 merges wait; the limit is 2.",
    );
    let mapped = refusal(capacity);
    assert_eq!((mapped.status(), mapped.code()), (403, "policy_denied"));
    assert_eq!(
        mapped.public_message(),
        "review capacity: 3 merges wait; the limit is 2."
    );
}

#[tokio::test]
async fn a_card_that_cannot_be_built_leaves_the_started_task_answered_without_it() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let project = project(&w);
    let answer = w
        .core
        .crew_start_from_brief(&body(&project, "A goal.", "A brief."), "user")
        .await
        .unwrap();
    assert!(
        w.core.card_best_effort(&answer.task_id).is_some(),
        "the normal path builds the card"
    );
    // The card step failing never takes the task id away: an id that has no card is None, not an error.
    assert!(w.core.card_best_effort("no-such-task").is_none());
}

#[tokio::test]
async fn two_overlapping_starts_in_one_project_let_exactly_one_through() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let project = project(&w);
    let first = body(&project, "First task.", "Do the first thing.");
    let second = body(&project, "Second task.", "Do the second thing.");
    let (a, b) = tokio::join!(
        w.core
            .crew_start_from_brief_within(&first, "user", START_GAP_SECS),
        w.core
            .crew_start_from_brief_within(&second, "user", START_GAP_SECS),
    );
    let (done, refused) = match (a, b) {
        (Ok(done), Err(error)) | (Err(error), Ok(done)) => (done, error),
        (Ok(_), Ok(_)) => panic!("both overlapping starts passed the gap"),
        (Err(a), Err(b)) => panic!("neither start passed: {a:?} {b:?}"),
    };
    assert_eq!((refused.status(), refused.code()), (409, "too_soon"));
    assert!(w.core.store.crew_task(&done.task_id).unwrap().is_some());
}

#[tokio::test]
async fn a_refused_start_does_not_use_up_the_gap() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let project = project(&w);
    let secret = format!("sk-{}", "a1".repeat(12));
    let error = w
        .core
        .crew_start_from_brief_within(
            &body(&project, &format!("Use {secret} now"), "A clean brief."),
            "user",
            START_GAP_SECS,
        )
        .await
        .unwrap_err();
    assert_eq!((error.status(), error.code()), (400, "invalid_input"));
    w.core
        .crew_start_from_brief_within(
            &body(&project, "A valid goal.", "A clean brief."),
            "user",
            START_GAP_SECS,
        )
        .await
        .expect("a refused start leaves the gap free");
}

#[tokio::test]
async fn a_grant_raising_profile_requires_confirmation_then_succeeds_with_ack_grants() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let project = project(&w);
    let profile = w
        .core
        .create_profile(&ProfileDraft {
            name: "Hands off".into(),
            description: String::new(),
            engine: None,
            model_tier: ProfileTier::Builder,
            permission_mode: PermissionMode::FullAccess,
            autopilot_mode: AutopilotMode::Full,
        })
        .await
        .unwrap();
    let threads = w
        .core
        .store
        .list_threads(Some(project.as_str()), false)
        .unwrap()
        .len();
    let mut payload = body(&project, "Fix the flaky test.", "Make it reliable.");
    payload.profile = Some(profile.id.clone());
    payload.seen_revision = Some(profile.revision);

    let error = w
        .core
        .crew_start_from_brief_within(&payload, "user", START_GAP_SECS)
        .await
        .unwrap_err();
    match &error {
        CoreError::Refused {
            status,
            code,
            detail,
            ..
        } => {
            assert_eq!((*status, *code), (409, "confirm_required"));
            assert_eq!(detail["grants"], json!(["full_access", "autopilot_full"]));
        }
        other => panic!("expected 409 confirm_required, got {other:?}"),
    }
    assert_eq!(
        w.core
            .store
            .list_threads(Some(project.as_str()), false)
            .unwrap()
            .len(),
        threads
    );
    assert!(
        w.core
            .store
            .list_audit(None, 500)
            .unwrap()
            .iter()
            .all(
                |row| row.action != "profile.applied" && row.action != "crew.task.start_from_brief"
            )
    );

    payload.ack_grants = vec![ProfileGrant::FullAccess, ProfileGrant::AutopilotFull];
    let answer = w
        .core
        .crew_start_from_brief_within(&payload, "user", START_GAP_SECS)
        .await
        .expect("a refused start leaves the gap free and matching ack_grants succeeds");
    let task = w.core.store.crew_task(&answer.task_id).unwrap().unwrap();
    assert_eq!(
        w.core
            .store
            .crew_autopilot_mode_of(&format!("crew:{}", task.crew_id))
            .unwrap()
            .as_deref(),
        Some("full")
    );
    let application = w
        .core
        .store
        .profile_application("crew", &task.crew_id)
        .unwrap()
        .expect("crew profile application is stored");
    assert_eq!(application.profile_id, profile.id);
    let applied_audit = w
        .core
        .store
        .list_audit(None, 500)
        .unwrap()
        .into_iter()
        .find(|row| row.action == "profile.applied")
        .expect("profile.applied audit row");
    assert_eq!(applied_audit.detail["scope"], "crew");
    assert_eq!(
        applied_audit.detail["grants"],
        json!(["full_access", "autopilot_full"])
    );
}

#[tokio::test]
async fn a_stale_seen_revision_refuses_start_without_consuming_gap() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let project = project(&w);
    let profile = w
        .core
        .create_profile(&ProfileDraft {
            name: "Safe preset".into(),
            description: String::new(),
            engine: None,
            model_tier: ProfileTier::Builder,
            permission_mode: PermissionMode::Supervised,
            autopilot_mode: AutopilotMode::Off,
        })
        .await
        .unwrap();
    let threads = w
        .core
        .store
        .list_threads(Some(project.as_str()), false)
        .unwrap()
        .len();
    let mut payload = body(&project, "Fix the flaky test.", "Make it reliable.");
    payload.profile = Some(profile.id.clone());
    payload.seen_revision = Some(profile.revision + 1);

    let error = w
        .core
        .crew_start_from_brief_within(&payload, "user", START_GAP_SECS)
        .await
        .unwrap_err();
    assert_eq!((error.status(), error.code()), (409, "revision_conflict"));
    assert_eq!(
        w.core
            .store
            .list_threads(Some(project.as_str()), false)
            .unwrap()
            .len(),
        threads
    );

    payload.seen_revision = Some(profile.revision);
    w.core
        .crew_start_from_brief_within(&payload, "user", START_GAP_SECS)
        .await
        .expect("matching seen_revision starts after conflict");
}

#[tokio::test]
async fn project_disabled_and_unstartable_profile_engines_refuse_and_whitespace_skips() {
    let w = world_with(
        true,
        Arc::new(|_, _| Turn::Hang),
        &[("alpha", false), ("beta", false)],
    )
    .await;
    let project = project(&w);
    let beta_profile = w
        .core
        .create_profile(&ProfileDraft {
            name: "Beta preset".into(),
            description: String::new(),
            engine: Some("beta".into()),
            model_tier: ProfileTier::Builder,
            permission_mode: PermissionMode::Supervised,
            autopilot_mode: AutopilotMode::Off,
        })
        .await
        .unwrap();
    w.core
        .set_preferences(
            Some(&project),
            &BTreeMap::from([("disabled_engines".to_owned(), json!(["beta"]))]),
        )
        .unwrap();

    let threads = w
        .core
        .store
        .list_threads(Some(project.as_str()), false)
        .unwrap()
        .len();
    let mut disabled_payload = body(&project, "Fix the flaky test.", "Make it reliable.");
    disabled_payload.profile = Some(beta_profile.id.clone());
    let error = w
        .core
        .crew_start_from_brief_within(&disabled_payload, "user", START_GAP_SECS)
        .await
        .unwrap_err();
    assert_eq!((error.status(), error.code()), (409, "engine_unavailable"));
    assert_eq!(
        w.core
            .store
            .list_threads(Some(project.as_str()), false)
            .unwrap()
            .len(),
        threads
    );

    let missing_profile = w
        .core
        .create_profile(&ProfileDraft {
            name: "Missing preset".into(),
            description: String::new(),
            engine: Some("missing-engine".into()),
            model_tier: ProfileTier::Builder,
            permission_mode: PermissionMode::Supervised,
            autopilot_mode: AutopilotMode::Off,
        })
        .await
        .unwrap();
    let mut missing_payload = body(&project, "Fix the flaky test.", "Make it reliable.");
    missing_payload.profile = Some(missing_profile.id.clone());
    let error = w
        .core
        .crew_start_from_brief_within(&missing_payload, "user", START_GAP_SECS)
        .await
        .unwrap_err();
    assert_eq!((error.status(), error.code()), (409, "engine_unavailable"));
    assert_eq!(
        w.core
            .store
            .list_threads(Some(project.as_str()), false)
            .unwrap()
            .len(),
        threads
    );

    let mut whitespace_payload = body(&project, "Fix the flaky test.", "Make it reliable.");
    whitespace_payload.profile = Some("   ".into());
    let answer = w
        .core
        .crew_start_from_brief_within(&whitespace_payload, "user", START_GAP_SECS)
        .await
        .expect("whitespace profile skips cleanly");
    let task = w.core.store.crew_task(&answer.task_id).unwrap().unwrap();
    assert!(
        w.core
            .store
            .profile_application("crew", &task.crew_id)
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn session_plan_person_start_delivers_only_the_selected_step_and_constraints() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let project = project(&w);
    let state = w
        .core
        .store
        .update_session_plan(
            &w.lead,
            &wire::UpdateSessionPlan {
                expected_revision: 0,
                plan: Some(wire::SessionPlan {
                    id: String::new(),
                    title: "Private heading".into(),
                    markdown: "Private document".into(),
                    constraints: "Use fixture data".into(),
                    steps: vec![
                        wire::SessionPlanStep {
                            acceptance: Some("Totals must match".into()),
                            evidence: Some("PRIVATE-CREW-NOTE".into()),
                            depends_on: Some(vec!["b".into()]),
                            id: "a".into(),
                            title: "Check the totals".into(),
                            completed: false,
                            ..Default::default()
                        },
                        wire::SessionPlanStep {
                            acceptance: Some("Other criteria".into()),
                            evidence: Some("PRIVATE-OTHER-NOTE".into()),
                            id: "b".into(),
                            title: "Unrelated notes".into(),
                            completed: true,
                            ..Default::default()
                        },
                        wire::SessionPlanStep {
                            id: "c".into(),
                            title: "Blocked work".into(),
                            completed: false,
                            depends_on: Some(vec!["a".into()]),
                            ..Default::default()
                        },
                    ],
                }),
            },
        )
        .unwrap();
    let mut request = body(&project, "Review exports", "Verify the assigned step.");
    let mut reference = wire::CrewPlanStepRef {
        source_thread_id: w.lead.clone(),
        plan_id: state.plan.as_ref().unwrap().id.clone(),
        revision: 1,
        step_id: "b".into(),
    };
    request.plan_step = Some(reference.clone());
    assert!(matches!(
        w.core.crew_start_from_brief(&request, "user").await,
        Err(CoreError::SessionPlanConflict)
    ));
    reference.step_id = "c".into();
    request.plan_step = Some(reference.clone());
    assert!(matches!(
        w.core.crew_start_from_brief(&request, "user").await,
        Err(CoreError::Invalid(message)) if message.contains("prerequisites")
    ));
    assert!(
        w.core
            .store
            .session_plan_assignments(&w.lead)
            .unwrap()
            .is_empty()
    );
    reference.step_id = "a".into();
    request.plan_step = Some(reference);
    assert!(matches!(
        w.core.crew_start_from_brief(&request, "worker").await,
        Err(CoreError::PolicyDenied(_))
    ));
    let answer = w
        .core
        .crew_start_from_brief(&request, "user")
        .await
        .unwrap();
    let worker = w.worker(&answer.task_id);
    w.until("assigned step reaches the registered worker", |w| {
        !w.sent_to(&worker).is_empty()
    })
    .await;
    let prompt = &w.sent_to(&worker)[0];
    assert!(prompt.contains("Check the totals"));
    assert!(prompt.contains("Use fixture data"));
    assert!(prompt.contains("Totals must match"));
    for private in [
        "PRIVATE-CREW-NOTE",
        "PRIVATE-OTHER-NOTE",
        "Other criteria",
        "Private heading",
        "Private document",
        "Unrelated notes",
        "Blocked work",
    ] {
        assert!(!prompt.contains(private));
    }
    assert_eq!(
        brief_inputs(&answer.task_id, &w),
        ["Verify the assigned step."]
    );
    assert_eq!(w.core.store.session_plan(&w.lead).unwrap(), state);
    let task = &answer.task_id;
    for result in [
        w.core.crew_retry_elsewhere(task, "user").await,
        w.core.crew_reassign(task, "beta", "user").await,
    ] {
        assert!(
            matches!(result, Err(CoreError::CrewTaskBusy(reason)) if reason.contains("explicitly assign"))
        );
    }
    assert!(!w.core.store.crew_cancel_intended(task).unwrap());
    assert_eq!(w.task(task).state, "running");
    assert_eq!(w.worker(task), worker);
    assert!(matches!(
        w.core.crew_start_from_brief(&request, "user").await,
        Err(CoreError::CrewTaskBusy(_))
    ));

    // Simulate the verifier while a worker turn is still live. A retry would
    // otherwise wait in the queue and run without the person's constraints.
    let verifying = w
        .core
        .store
        .move_crew_task(task, "verifying", None)
        .unwrap();
    w.core
        .settle_failure(&verifying, "check failed", "fixture", None);
    assert_eq!(w.task(task).state, "needs_person");
    assert!(w.core.store.list_queue(&worker).unwrap().is_empty());
    let token =
        crate::crew::tests::support::harness::bind(&w.core, &verifying.crew_id, "lead-seam");
    let (reply, denied) = w.call(&token, "crew_resume", json!({"task":task})).await;
    assert!(
        denied && reply.to_string().contains("explicitly assign"),
        "{reply}"
    );
    assert_eq!(w.task(task).state, "needs_person");
    assert!(w.core.store.list_queue(&worker).unwrap().is_empty());
    assert_eq!(w.sent_to(&worker).len(), 1);
}
