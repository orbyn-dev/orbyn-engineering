//! K10-a combined scenario: two pinned attempts across a library update, provider compaction
//! restore facts, selected-history handoff, and a duplicate restore event that queues/applies once.
//!
//! Deterministic: fake engine `alpha` is silent; provider compaction and history are recorded
//! events; no sleeps or polling. The handoff uses the same `history_boundary::capture` /
//! `with_history` path `crew_delegate` uses; duplicate dedupe is F5's request/queue/apply path.

use std::path::Path;

use orbyn_contracts::{AgUiEvent, PermissionMode, Run, RunState, SkillDelivery};
use serde_json::{Value, json};

use super::restore::{append_compaction, append_plan, default_plan, fixture, restore_events};
use crate::conversation::runs::context_sources::{self, Injection};
use crate::crew::history_boundary;
use crate::crew::tests::support::harness::World;
use crate::governance::approvals::RunScope;
use crate::store::{Admission, NewThread};
use crate::testing::TempDir;
use crate::tools::mcp::McpBinding;
use crate::tools::skills_refresh::SkillLibraryRefresh;
use crate::util::sha256_hex;

fn copy_tree(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            copy_tree(&from, &to);
        } else {
            std::fs::copy(&from, &to).unwrap();
        }
    }
}

fn allowed_for(w: &World) -> Vec<String> {
    let route = w
        .core
        .skills
        .route(&[SkillDelivery::McpSkillServer], None)
        .unwrap();
    w.core.skills.tool_selection(&route).unwrap()
}

fn skills_token(w: &World, thread: &str, run: &str, allowed: Vec<String>) -> String {
    let project_id = w.core.store.thread(thread).unwrap().project_id;
    w.core
        .mcp
        .register(McpBinding {
            scope: RunScope {
                run_id: run.into(),
                thread_id: thread.into(),
                project_id,
                engine: "alpha".into(),
                family: "alpha".into(),
                write_scope: None,
                mode: PermissionMode::Supervised,
            },
            permission_prompt: false,
            skills: allowed,
        })
        .unwrap()
}

fn plain_worker(w: &World, label: &str) -> (String, Run) {
    let parent = w.core.store.thread(&w.lead).unwrap();
    let thread = w
        .core
        .store
        .create_thread(NewThread {
            project_id: parent.project_id,
            title: format!("worker-{label}"),
            engine: "alpha".into(),
            model: None,
            cwd: parent.cwd,
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(w.lead.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();
    let run = w
        .core
        .store
        .admit_run(Admission {
            thread_id: &thread.id,
            prompt: "work",
            actor: "user",
        })
        .unwrap();
    (thread.id, run)
}

async fn load(w: &World, token: &str, name: &str) -> (String, bool) {
    w.raw(token, "skill_load", json!({ "name": name })).await
}

fn custom_events(w: &World, thread: &str, name: &str) -> Vec<Value> {
    w.core
        .store
        .events_after(thread, 0, 2_000)
        .unwrap()
        .into_iter()
        .filter_map(|row| match row.event {
            AgUiEvent::Custom {
                name: event_name,
                value,
            } if event_name == name => Some(value),
            _ => None,
        })
        .collect()
}

fn source<'a>(event: &'a Value, kind: &str) -> &'a Value {
    event["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|source| source["kind"] == kind)
        .unwrap_or_else(|| panic!("no {kind} source in {event}"))
}

async fn finished_parent_turn(w: &World) -> (String, String) {
    let lead = w.core.store.thread(&w.lead).unwrap();
    let run = w
        .core
        .store
        .admit_run(Admission {
            thread_id: &lead.id,
            prompt: "a parent question",
            actor: "person",
        })
        .unwrap();
    let say = |role: &str, text: &str| {
        let message_id = format!("m-{}-{role}", run.id);
        w.core
            .store
            .append_run_event(
                &run.id,
                &AgUiEvent::TextMessageStart {
                    message_id: message_id.clone(),
                    role: role.into(),
                },
            )
            .unwrap();
        w.core
            .store
            .append_run_event(
                &run.id,
                &AgUiEvent::TextMessageContent {
                    message_id: message_id.clone(),
                    delta: text.into(),
                },
            )
            .unwrap();
        w.core
            .store
            .append_run_event(&run.id, &AgUiEvent::TextMessageEnd { message_id })
            .unwrap();
    };
    say("user", "Selected parent question?");
    say("assistant", "Selected parent answer.");
    // Tool output and reasoning are recorded in the same turn but never enter a handoff.
    w.core
        .store
        .append_run_event(
            &run.id,
            &AgUiEvent::ToolCallStart {
                tool_call_id: "tc-handoff".into(),
                tool_call_name: "Read".into(),
            },
        )
        .unwrap();
    w.core
        .store
        .append_run_event(
            &run.id,
            &AgUiEvent::ToolCallArgs {
                tool_call_id: "tc-handoff".into(),
                delta: "{\"text\":\"UNSELECTED_TOOL_OUTPUT\"}".into(),
            },
        )
        .unwrap();
    w.core
        .store
        .append_run_event(
            &run.id,
            &AgUiEvent::ReasoningMessageStart {
                message_id: "reason-handoff".into(),
                role: "assistant".into(),
            },
        )
        .unwrap();
    w.core
        .store
        .append_run_event(
            &run.id,
            &AgUiEvent::ReasoningMessageContent {
                message_id: "reason-handoff".into(),
                delta: "HIDDEN_REASONING".into(),
            },
        )
        .unwrap();
    w.core
        .store
        .append_run_event(
            &run.id,
            &AgUiEvent::ReasoningMessageEnd {
                message_id: "reason-handoff".into(),
            },
        )
        .unwrap();
    w.core
        .store
        .finish_run(&run.id, RunState::Completed, None)
        .unwrap();
    (run.id, lead.id)
}

#[tokio::test]
async fn update_compaction_handoff_keeps_mixed_pins_restores_facts_and_dedupes_a_repeated_event() {
    let f = fixture().await;
    let w = &f.w;
    let worker_a = f.worker.clone();
    let crew_token = f.token.clone();
    let run_a = w
        .core
        .store
        .thread(&worker_a)
        .unwrap()
        .active_run
        .expect("the fixture run is active")
        .id;

    // A pins and serves revision 0 before any update.
    let token_a = skills_token(w, &worker_a, &run_a, allowed_for(w));
    let (old_text, failed) = load(w, &token_a, "how").await;
    assert!(!failed, "{old_text}");
    assert!(!old_text.contains("REV-2"), "{old_text}");

    // Publish revision 2 through the real validated overlay; A's active pin stays at 0.
    let root = w.core.workspace.root().unwrap();
    let temp = TempDir::new();
    let rev2 = temp.path().join("library-rev2");
    copy_tree(&root, &rev2);
    let how = rev2.join("skills/how/SKILL.md");
    let mut text = std::fs::read_to_string(&how).unwrap();
    text.push_str("\nREV-2\n");
    std::fs::write(&how, text).unwrap();
    w.core
        .skills
        .refresh_library(SkillLibraryRefresh::directory(&rev2, "rev-2"))
        .await
        .unwrap();
    assert_eq!(w.core.skills.status().await.unwrap().digest, "rev-2");

    let (old_again, failed) = load(w, &token_a, "how").await;
    assert!(!failed, "{old_again}");
    assert_eq!(old_again, old_text, "A keeps its own pinned revision");
    assert!(!old_again.contains("REV-2"), "{old_again}");

    // B starts after the update and pins revision 2; both pin receipts stay mixed.
    let (worker_b, run_b) = plain_worker(w, "b");
    let token_b = skills_token(w, &worker_b, &run_b.id, allowed_for(w));
    let (new_text, failed) = load(w, &token_b, "how").await;
    assert!(!failed, "{new_text}");
    assert!(new_text.contains("REV-2"), "{new_text}");
    assert!(!new_text.contains("REV-3"), "{new_text}");
    let loaded_a = custom_events(w, &worker_a, "skill.loaded");
    let loaded_b = custom_events(w, &worker_b, "skill.loaded");
    assert_eq!(loaded_a.len(), 2);
    assert_eq!(loaded_b.len(), 1);
    assert_eq!(loaded_b[0]["library_revision"], "rev-2");
    assert_ne!(loaded_a[1]["library_revision"], "rev-2");
    assert_eq!(loaded_a[1]["selection_basis"], "default_allowed");
    assert_eq!(loaded_b[0]["selection_basis"], "default_allowed");

    // Provider compaction on A: a plan + checkpoint, then a duplicate restore request.
    append_plan(w, &worker_a, default_plan());
    append_compaction(w, &worker_a);
    let queue_before = w.core.store.list_queue(&worker_a).unwrap().len();
    let (requested, refused) = w.call(&crew_token, "crew_restore_plan", json!({})).await;
    assert!(!refused, "{requested}");
    assert_eq!(requested["state"], "awaiting");
    assert_eq!(requested["deduplicated"], false);
    let (again, refused) = w.call(&crew_token, "crew_restore_plan", json!({})).await;
    assert!(!refused, "{again}");
    assert_eq!(again["state"], "awaiting");
    assert_eq!(again["deduplicated"], true);
    assert_eq!(
        w.core.store.list_queue(&worker_a).unwrap().len(),
        queue_before + 1,
        "a repeated request queues no second note"
    );
    assert_eq!(
        restore_events(w, &worker_a).len(),
        1,
        "a repeated request records one requested event"
    );

    // The queued restore applies once; a second context assembly does not replay it.
    let thread_a = w.core.store.thread(&worker_a).unwrap();
    let first = w
        .core
        .crew_turn_context(&thread_a, "<crew-plan-restore-note/>\nContinue.", &[])
        .expect("restored context");
    assert_eq!(first.matches("<crew_restored_plan").count(), 1);
    assert!(first.contains("<crew_restored_plan trust=\"data\" items=\"3\" at=\""));
    let second = w
        .core
        .crew_turn_context(&thread_a, "<crew-plan-restore-note/>\nContinue again.", &[])
        .unwrap_or_default();
    assert!(
        !second.contains("<crew_restored_plan"),
        "applied once: {second}"
    );
    let restored = restore_events(w, &worker_a);
    assert_eq!(
        restored.len(),
        2,
        "one requested + one applied: {restored:?}"
    );
    assert_eq!(restored[1]["state"], "applied");
    assert_eq!(restored[1]["item_count"], 3);

    // A's post-compaction context records restore facts and its old pinned skill version.
    let pin_a = w.core.skills.pinned(&run_a).expect("A pin");
    let event_a = context_sources::record_for_run(
        &w.core.store,
        &run_a,
        &Injection {
            worker: &worker_a,
            attempt: &run_a,
            task: None,
            engine: "alpha",
            sender: "crew",
            checkout: &w.repo,
            scope_hints: &[],
            brief: "A worker brief",
            context: &first,
            context_sent: true,
            skills: Some(pin_a.as_ref()),
            explicit_skills: None,
            injected: None,
        },
    )
    .unwrap();
    let skills_a = source(&event_a, "skills");
    let restore = &event_a["restore"];
    assert_eq!(restore["plan_restored"], true, "{restore}");
    assert_eq!(restore["plan_items"], 3, "{restore}");
    assert_eq!(restore["tool_calls_replayed"], 0, "{restore}");
    assert_eq!(restore["skill_bodies_redelivered"], 0, "{restore}");
    let required = restore["required_restored"].as_array().unwrap();
    for name in ["instructions", "brief", "orbyn_context", "worker_plan"] {
        assert!(
            required.iter().any(|entry| entry.as_str() == Some(name)),
            "required_restored lacks {name}: {restore}"
        );
    }
    assert_ne!(
        skills_a["version"], "rev-2",
        "A records its old revision: {skills_a}"
    );
    assert_eq!(
        skills_a["selected"][0]["selection_basis"],
        "default_allowed"
    );
    let event_text = event_a.to_string();
    assert!(
        !event_text.contains("WORKER_OUTPUT_CANARY_7f3a"),
        "{event_text}"
    );
    assert!(!event_text.contains("REV-2"), "{event_text}");
    assert!(!event_text.contains("A worker brief"), "{event_text}");
    assert!(!event_text.contains("Continue."), "{event_text}");

    // B's context records the new revision; the mixed versions are visible side by side.
    let pin_b = w.core.skills.pinned(&run_b.id).expect("B pin");
    let event_b = context_sources::record_for_run(
        &w.core.store,
        &run_b.id,
        &Injection {
            worker: &worker_b,
            attempt: &run_b.id,
            task: None,
            engine: "alpha",
            sender: "crew",
            checkout: &w.repo,
            scope_hints: &[],
            brief: "B worker brief",
            context: "<orbyn_context>B</orbyn_context>",
            context_sent: true,
            skills: Some(pin_b.as_ref()),
            explicit_skills: None,
            injected: None,
        },
    )
    .unwrap();
    let skills_b = source(&event_b, "skills");
    assert_eq!(skills_b["version"], json!(pin_b.inventory_digest()));
    assert!(
        event_b["restore"].is_null(),
        "B had no compaction: {event_b}"
    );
    assert_eq!(skills_a["version"], json!(pin_a.inventory_digest()));
    assert_ne!(skills_a["version"], skills_b["version"]);

    // Handoff: only the selected finished parent turn reaches the next worker's brief.
    let (parent_run, lead) = finished_parent_turn(w).await;
    let selection = history_boundary::parse_selection(Some(&json!([parent_run]))).unwrap();
    let parent = w.core.store.thread(&lead).unwrap();
    let captured = history_boundary::capture(&w.core.store, &parent, &selection).unwrap();
    let handoff = history_boundary::with_history("Handoff for the next attempt.", &captured);
    assert!(handoff.contains("Selected parent question?"), "{handoff}");
    assert!(handoff.contains("Selected parent answer."), "{handoff}");
    assert!(!handoff.contains("UNSELECTED_TOOL_OUTPUT"), "{handoff}");
    assert!(!handoff.contains("HIDDEN_REASONING"), "{handoff}");

    let (worker_c, run_c) = plain_worker(w, "c");
    let token_c = skills_token(w, &worker_c, &run_c.id, allowed_for(w));
    let (c_text, failed) = load(w, &token_c, "how").await;
    assert!(!failed, "{c_text}");
    assert!(
        c_text.contains("REV-2"),
        "C resolves current policy: {c_text}"
    );
    let pin_c = w.core.skills.pinned(&run_c.id).expect("C pin");
    let event_c = context_sources::record_for_run(
        &w.core.store,
        &run_c.id,
        &Injection {
            worker: &worker_c,
            attempt: &run_c.id,
            task: None,
            engine: "alpha",
            sender: "crew",
            checkout: &w.repo,
            scope_hints: &[],
            brief: &handoff,
            context: "<orbyn_context>C</orbyn_context>",
            context_sent: true,
            skills: Some(pin_c.as_ref()),
            explicit_skills: None,
            injected: None,
        },
    )
    .unwrap();
    assert_eq!(
        source(&event_c, "brief")["version"],
        json!(sha256_hex(handoff.as_bytes()))
    );
    assert_eq!(
        source(&event_c, "skills")["version"],
        json!(pin_c.inventory_digest())
    );
    let loaded_c = custom_events(w, &worker_c, "skill.loaded");
    assert_eq!(loaded_c[0]["library_revision"], "rev-2");
    let event_c_text = event_c.to_string();
    assert!(
        !event_c_text.contains("Selected parent question"),
        "{event_c_text}"
    );
    assert!(
        !event_c_text.contains("Selected parent answer"),
        "{event_c_text}"
    );
    assert!(
        !event_c_text.contains("UNSELECTED_TOOL_OUTPUT"),
        "{event_c_text}"
    );
    assert!(!event_c_text.contains("HIDDEN_REASONING"), "{event_c_text}");
    assert!(
        !event_c_text.contains("REV-2"),
        "the context event carries metadata, not bodies: {event_c_text}"
    );

    // A still serves its old pinned bytes after B/C resolved revision 2.
    let (a_after, failed) = load(w, &token_a, "how").await;
    assert!(!failed, "{a_after}");
    assert_eq!(a_after, old_text);
    assert!(!a_after.contains("REV-2"), "{a_after}");
}
