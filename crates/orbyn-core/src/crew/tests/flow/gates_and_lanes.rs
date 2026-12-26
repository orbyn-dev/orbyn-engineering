//! The Flow reads (Crew Preview): gate reason withholding, security lanes, You cell, and provenance endpoints.

use orbyn_contracts::{CrewObject, FlowCellState as State, FlowStage as Stage, object_id};
use serde_json::json;

use super::support::{built_another, everything, everything_parts, nonce, page, state, you_cell};
use crate::crew::tests::review::support::{arc, built, commit_all, crew, finding, reviewed};
use crate::crew::tests::support::harness::{KEY_MARKER, Turn};
use crate::store::FindingRepro;

#[tokio::test]
async fn a_gate_reason_that_quotes_a_repro_or_another_tasks_check_is_withheld() {
    let w = crew(arc(|n, root| match n {
        1 => reviewed(vec![finding(
            "src/lib.txt",
            1,
            "It wraps on a large value.",
        )]),
        _ => built(root),
    }))
    .await;
    let subject = w.built_work().await;
    let crew_id = w.task(&subject).crew_id;
    let lanes = w.review(&subject, &["correctness"]).await;
    for lane in &lanes {
        w.until_state(lane, "passed").await;
    }

    // Another task of the crew has a key whose check is a command of its own.
    let other_check = format!("echo {}", nonce("other-check"));
    let other_key = json!({
        "checks": [{ "id": "chk-other", "kind": "command", "params": { "run": other_check },
            "proves": "It runs." }],
        "protected_paths": ["tests/**"]
    });
    let other = built_another(&w, "Add another function.", other_key).await;
    assert_ne!(other, subject);

    // The lead's repro for the finding is stored apart from any key.
    let repro_command = format!("echo {}", nonce("repro"));
    let repro = json!({ "id": "repro-x", "kind": "command", "params": { "run": repro_command },
        "proves": "It fails." });
    w.core
        .store
        .add_finding_repro(&FindingRepro {
            finding_id: w.first_finding(&subject),
            subject_id: subject.clone(),
            repro: repro.to_string(),
        })
        .unwrap();

    // The lead's free-text reason on a Gate is checked for secrets when written, not for key text.
    // Any gate of the task is a template: its reason is replaced below and its id recomputed.
    let mut gate =
        CrewObject::Gate(w.core.store.crew_gates(&subject).unwrap().remove(0)).to_value();
    gate["reason"] = json!(format!("ran {repro_command} and {other_check}"));
    gate["id"] = json!(object_id(&gate).unwrap());
    w.core
        .store
        .add_crew_object(&subject, &CrewObject::parse(&gate).unwrap())
        .unwrap();
    assert_eq!(
        w.task(&subject).state,
        "passed",
        "the task is final, so reasons are read"
    );

    let text = everything(&w, &crew_id, &subject).await;
    assert!(
        text.contains("ran "),
        "the reason is read once the task is final"
    );
    for (label, secret) in [
        ("the repro command", &repro_command),
        ("the other task's check", &other_check),
    ] {
        assert!(!text.contains(secret.as_str()), "a read holds {label}");
    }
}

#[tokio::test]
async fn only_the_security_lane_is_the_security_review() {
    let w = crew(arc(|n, root| match n {
        0 => built(root),
        _ => reviewed(vec![]),
    }))
    .await;
    let subject = w.built_work().await;
    let crew_id = w.task(&subject).crew_id;
    let lanes = w.review(&subject, &["secrets", "keys"]).await;
    for lane in &lanes {
        w.until_state(lane, "passed").await;
    }
    let list = w
        .core
        .crew_flow_tasks(&crew_id, None, None, None, page())
        .unwrap();
    assert_eq!(
        state(&list, &subject, Stage::Security),
        State::Pending,
        "a lane named secrets is not the Security review"
    );
    assert_eq!(state(&list, &subject, Stage::Code), State::Done);
    let detail = w.core.crew_flow_task(&subject).unwrap();
    assert!(detail.lanes.iter().all(|l| l.group == "code"));
}

/// KC3: the You cell reads the one needs-you field, never its own answer. A merge whose break waits on a person is the
/// field's MergeWaiting item, so the cell says Needs you; the same waiting merge with no note that the field names is the
/// ordinary review wait; and a reverted merge is Failed.
#[tokio::test]
async fn the_you_cell_reads_the_one_needs_you_field() {
    let w = crew(arc(|_, root| built(root))).await;
    let id = w.built_work().await;
    let crew_id = w.task(&id).crew_id;
    let mut record = crate::crew::fixtures::merge_record(&id, "/repo", "main", "a break");
    record.crew_id = crew_id.clone();
    record.review_state = "waiting".to_owned();
    record.needs_person = Some("The break needs a person.".to_owned());
    w.core.store.add_crew_merge(&record).unwrap();

    // The field names a merge wait, so the cell says Needs you from that one field.
    let field = w.core.crew_needs_you().unwrap().items;
    let item = field
        .iter()
        .find(|item| item.id == id)
        .expect("the field names the merge wait");
    assert_eq!(item.kind, orbyn_contracts::NeedsYouKind::MergeWaiting);
    assert_eq!(you_cell(&w, &crew_id, &id), State::NeedsYou);

    // Without a note for a person the field no longer names it: the cell is the ordinary review wait, not Needs you.
    w.core.store.set_merge_needs_person(&id, None).unwrap();
    assert!(
        w.core
            .crew_needs_you()
            .unwrap()
            .items
            .iter()
            .all(|item| item.id != id),
        "the field no longer names the merge"
    );
    assert_eq!(you_cell(&w, &crew_id, &id), State::ReviewWaiting);

    // A reverted merge is Failed, and the field names nothing.
    w.core
        .store
        .set_merge_review(&id, "reverted", None)
        .unwrap();
    assert!(
        w.core
            .crew_needs_you()
            .unwrap()
            .items
            .iter()
            .all(|item| item.id != id)
    );
    assert_eq!(you_cell(&w, &crew_id, &id), State::Failed);
}

#[tokio::test]
async fn a_lane_read_reports_read_only_checkout_rules_and_keeps_h1_withheld() {
    let command = format!("echo {KEY_MARKER}");
    let mut draft = finding("src/lib.txt", 1, "It wraps on a large value.");
    draft["evidence"] = json!(format!("The command {command} triggered a failure."));
    let w = crew(arc(move |n, root| match n {
        0 => {
            let turn = built(root);
            commit_all(root, "the work");
            turn
        }
        _ => reviewed(vec![draft.clone()]),
    }))
    .await;
    crate::crew::tests::review::core::commit_rules(
        &w,
        &json!({ "required": ["checks"], "lanes": [
            { "lane": "correctness", "locked": false },
            { "lane": "security", "when": { "paths": ["src/**", &format!("{command}/**")] }, "locked": true },
        ] })
        .to_string(),
    );
    let subject = w.built_work().await;
    let lanes = w.review(&subject, &["correctness", "security"]).await;
    for lane in &lanes {
        w.until_state(lane, "passed").await;
    }

    let correctness = w
        .core
        .crew_flow_lane(&subject, "correctness")
        .await
        .unwrap();
    assert!(correctness.given.read_only_checkout);
    assert!(!correctness.given.author_transcript_shared);
    let c_rule = correctness.rule.as_ref().expect("correctness rule");
    assert_eq!(c_rule.rules.len(), 1);
    assert_eq!(c_rule.rules[0].title, "correctness");
    assert_eq!(c_rule.rules[0].source_path, ".orbyn/crew.json");
    assert!(!c_rule.rules[0].locked);
    assert_eq!(c_rule.rules[0].when_paths, None);

    let security = w.core.crew_flow_lane(&subject, "security").await.unwrap();
    assert!(security.given.read_only_checkout);
    assert!(!security.given.author_transcript_shared);
    let s_rule = security.rule.as_ref().expect("security rule");
    assert_eq!(s_rule.rules.len(), 1);
    assert_eq!(s_rule.rules[0].title, "security");
    assert_eq!(s_rule.rules[0].source_path, ".orbyn/crew.json");
    assert!(s_rule.rules[0].locked);
    assert!(
        s_rule.rules[0]
            .when_paths
            .as_ref()
            .is_some_and(|paths| paths.iter().any(|p| p == "src/**"))
    );

    let key = w.core.store.crew_answer_key(&subject).unwrap().unwrap();
    let run = w.core.store.crew_run(&subject).unwrap().unwrap();
    let json = format!(
        "{} {}",
        serde_json::to_string(&correctness).unwrap(),
        serde_json::to_string(&security).unwrap()
    );
    assert!(!json.contains(&command), "H1: key command leaked");
    assert!(!json.contains(KEY_MARKER), "H1: key marker leaked");
    assert!(!json.contains(key.id.as_str()), "H1: key id leaked");
    let wt = run
        .worktree
        .as_deref()
        .expect("worker run records a worktree");
    assert!(!json.contains(wt), "H1: worktree leaked");
    let thread = run
        .worker_thread_id
        .as_deref()
        .expect("worker run records a worker thread id");
    assert_eq!(correctness.worker_thread_id.as_deref(), Some(thread));
    assert_eq!(security.worker_thread_id.as_deref(), Some(thread));
    let task_detail = serde_json::to_string(&w.core.crew_flow_task(&subject).unwrap()).unwrap();
    assert!(
        !task_detail.contains(thread),
        "H1: thread id leaked into task detail"
    );
}

#[tokio::test]
async fn task_gates_endpoint_returns_provenance_and_withholds_reason_until_final() {
    let w = crew(arc(|n, root| match n {
        0 => built(root),
        _ => reviewed(vec![]),
    }))
    .await;
    let subject = w.built_work().await;
    let run = w.core.store.crew_run(&subject).unwrap().unwrap();
    let task = w.task(&subject);

    // Run a review lane so a review gate exists too.
    let lanes = w.review(&subject, &["correctness"]).await;
    for lane in &lanes {
        w.until_state(lane, "passed").await;
    }

    // Add a ConfirmedFinding gate and a Person gate to cover all three deciders ("code", "finding", "person").
    let ev = w.core.store.crew_evidence(&subject).unwrap().remove(0);
    let mut finding_gate = orbyn_contracts::Gate {
        v: 0,
        id: ev.id.clone(),
        crew_id: orbyn_contracts::CrewId::new(&task.crew_id).unwrap(),
        author: orbyn_contracts::CrewAuthor {
            engine: orbyn_contracts::CrewToken::new("core").unwrap(),
            member: None,
            role: orbyn_contracts::CrewRole::Core,
        },
        created_at: orbyn_contracts::CrewTimestamp::new("2026-11-12T10:05:00Z").unwrap(),
        run_id: orbyn_contracts::CrewId::new(&task.run_id).unwrap(),
        stage: orbyn_contracts::GateStage::FindingCheck,
        subject: ev.id.clone(),
        decision: orbyn_contracts::GateDecision::Confirmed,
        decided_by: orbyn_contracts::GateDecider::ConfirmedFinding,
        evidence: vec![ev.id.clone()],
        reason: orbyn_contracts::CrewShortText::new("Repro confirmed the finding.").unwrap(),
        lane: None,
    };
    finding_gate.id = CrewObject::Gate(finding_gate.clone())
        .computed_id()
        .unwrap();
    w.core
        .store
        .add_crew_object(&subject, &CrewObject::Gate(finding_gate))
        .unwrap();

    let mut person_gate = orbyn_contracts::Gate {
        v: 0,
        id: ev.id.clone(),
        crew_id: orbyn_contracts::CrewId::new(&task.crew_id).unwrap(),
        author: orbyn_contracts::CrewAuthor {
            engine: orbyn_contracts::CrewToken::new("person").unwrap(),
            member: None,
            role: orbyn_contracts::CrewRole::Person,
        },
        created_at: orbyn_contracts::CrewTimestamp::new("2026-11-12T10:10:00Z").unwrap(),
        run_id: orbyn_contracts::CrewId::new(&task.run_id).unwrap(),
        stage: orbyn_contracts::GateStage::Checks,
        subject: ev.id.clone(),
        decision: orbyn_contracts::GateDecision::Pass,
        decided_by: orbyn_contracts::GateDecider::Person,
        evidence: Vec::new(),
        reason: orbyn_contracts::CrewShortText::new("Verified manually by person.").unwrap(),
        lane: None,
    };
    person_gate.id = CrewObject::Gate(person_gate.clone()).computed_id().unwrap();
    w.core
        .store
        .add_crew_object(&subject, &CrewObject::Gate(person_gate))
        .unwrap();

    // Finished task: reasons are visible, commits are >=7 chars, deciders map strictly.
    let finished = w.core.crew_flow_task_gates(&subject).await.unwrap();
    assert!(finished.finished);
    assert!(!finished.truncated);
    assert!(finished.gates.iter().any(|g| g.decider == "code"
        && g.rule == "Checks"
        && g.commit.as_deref().is_some_and(|c| c.len() >= 7)
        && g.reason.is_some()));
    assert!(finished.gates.iter().any(|g| g.decider == "finding"
        && g.stage == "finding_check"
        && g.rule == "Finding check"
        && g.outcome == "confirmed"
        && g.commit.as_deref() == Some(ev.commit.as_str())
        && g.reason.as_deref() == Some("Repro confirmed the finding.")));
    assert!(finished.gates.iter().any(|g| g.decider == "person"
        && g.stage == "checks"
        && g.reason.as_deref() == Some("Verified manually by person.")));
    assert!(finished.gates.iter().any(|g| g.stage == "review"
        && g.lane.as_deref() == Some("correctness")
        && g.rule.starts_with("Review · correctness")
        && g.commit.as_deref().is_some_and(|c| c.len() >= 7)));

    // Open task: H1 withholds every gate `reason`, while keeping provenance fields.
    {
        let conn = w.core.store.writer_for_test();
        conn.execute(
            "UPDATE crew_tasks SET state = 'verifying' WHERE id = ?1",
            rusqlite::params![subject],
        )
        .unwrap();
    }
    let open = w.core.crew_flow_task_gates(&subject).await.unwrap();
    assert!(!open.finished);
    assert!(!open.gates.is_empty());
    assert!(open.gates.iter().all(|g| g.reason.is_none()));
    let open_json = serde_json::to_string(&open).unwrap();
    assert!(!open_json.contains("Repro confirmed the finding."));
    assert!(!open_json.contains("Verified manually by person."));
    let wt = run
        .worktree
        .as_deref()
        .expect("worker run records a worktree");
    assert!(!open_json.contains(wt));
    let worker_thread = run
        .worker_thread_id
        .as_deref()
        .expect("worker run records a worker thread id");
    assert!(!open_json.contains(worker_thread));
    assert!(!open_json.contains("thread_id"));
}

#[tokio::test]
async fn flow_task_and_lane_expose_route_rejections_titles_branch_and_dismissed_findings() {
    use orbyn_contracts::{PatternKind, PatternScope, RedactionPatternInput, RejectionWhy};

    let w = crew(arc(|n, root| match n {
        0 => {
            std::fs::write(root.join("src/lib.txt"), "fn parse_duration() {}\n").unwrap();
            Turn::Report(json!({
                "summary": "done",
                "branch": "crew/work-branch",
            }))
        }
        _ => reviewed(vec![finding(
            "src/lib.txt",
            1,
            "It wraps on a large value.",
        )]),
    }))
    .await;
    let subject = w.built_work().await;
    let crew_id = w.task(&subject).crew_id;
    let lanes = w.review(&subject, &["correctness", "security"]).await;
    for lane in &lanes {
        w.until_state(lane, "passed").await;
    }

    // Add a synthetic task RouteDecision carrying a rejected engine whose reason quotes key text,
    // so we verify FlowTaskDetail.route.rejected is mapped and scrubbed.
    let key = w.core.store.crew_answer_key(&subject).unwrap().unwrap();
    let check_cmd = key
        .checks
        .iter()
        .find_map(|c| c.command())
        .unwrap()
        .to_owned();
    let mut task_route = CrewObject::RouteDecision(
        w.core
            .store
            .crew_route_decisions(&subject)
            .unwrap()
            .pop()
            .unwrap(),
    )
    .to_value();
    task_route["rejected"] = json!([{
        "engine": "gamma",
        "why": "disabled",
        "text": format!("Skipped because {check_cmd} is disabled.")
    }]);
    task_route["id"] = json!(object_id(&task_route).unwrap());
    w.core
        .store
        .add_crew_object(&subject, &CrewObject::parse(&task_route).unwrap())
        .unwrap();

    // Dismiss the security finding with a reason masked by a personal pattern.
    let security_finding = w
        .core
        .store
        .crew_findings_of(&subject)
        .unwrap()
        .into_iter()
        .find(|f| f.lane == "security")
        .unwrap();
    w.core
        .crew_dismiss_finding(
            security_finding.finding.id.as_str(),
            &json!({
                "reason": "False positive for secret-token-marker."
            }),
        )
        .await
        .unwrap();
    w.core
        .save_redaction_pattern(
            "local",
            None,
            &RedactionPatternInput {
                name: "Token marker".into(),
                pattern: "secret-token-marker".into(),
                kind: PatternKind::Text,
                applies_to: PatternScope::Anywhere,
                accept_broad: None,
            },
        )
        .unwrap();

    let detail = w.core.crew_flow_task(&subject).unwrap();
    let task_flow_route = detail.route.as_ref().expect("task route");
    assert_eq!(task_flow_route.rejected.len(), 1);
    assert_eq!(task_flow_route.rejected[0].engine, "gamma");
    assert_eq!(task_flow_route.rejected[0].why, RejectionWhy::Disabled);
    assert!(
        !task_flow_route.rejected[0].reason.contains(&check_cmd),
        "task route rejection reason must withhold check text: {}",
        task_flow_route.rejected[0].reason
    );
    assert!(
        task_flow_route.rejected[0].reason.contains("[check]"),
        "task route rejection reason should mark withheld text: {}",
        task_flow_route.rejected[0].reason
    );

    let sec_finding_view = detail
        .findings
        .iter()
        .find(|f| f.id == security_finding.finding.id.as_str())
        .expect("security finding in task detail");
    assert_eq!(
        sec_finding_view.commit.as_deref(),
        Some(security_finding.finding.commit.as_str())
    );
    assert!(!sec_finding_view.blocks);
    assert_eq!(sec_finding_view.check, "unchecked");
    assert_eq!(sec_finding_view.status, "dismissed");
    let dismissed = sec_finding_view
        .dismissed
        .as_ref()
        .expect("dismissed ruling on finding");
    let dismissed_reason = dismissed.reason.as_deref().expect("dismissal reason");
    assert!(!dismissed_reason.contains("secret-token-marker"));
    assert!(dismissed_reason.contains("Token marker"));
    assert!(dismissed.at > 0);

    let security_lane = w.core.crew_flow_lane(&subject, "security").await.unwrap();
    assert_eq!(
        security_lane.worker_branch.as_deref(),
        Some("crew/work-branch")
    );
    let work_run = w.core.store.crew_run(&subject).unwrap().unwrap();
    let worker_tid = work_run.worker_thread_id.as_deref().unwrap();
    let expected_worker_title = w.core.store.thread(worker_tid).unwrap().title;
    let lane_run = w
        .core
        .store
        .crew_run(&security_lane.lane.task)
        .unwrap()
        .unwrap();
    let lane_tid = lane_run.worker_thread_id.as_deref().unwrap();
    let expected_lane_title = w.core.store.thread(lane_tid).unwrap().title;
    assert_eq!(security_lane.worker_thread_id.as_deref(), Some(worker_tid));
    assert_eq!(
        security_lane.worker_thread_title.as_deref(),
        Some(expected_worker_title.as_str())
    );
    assert_eq!(security_lane.lane_thread_id.as_deref(), Some(lane_tid));
    assert_eq!(
        security_lane.lane_thread_title.as_deref(),
        Some(expected_lane_title.as_str())
    );
    let lane_route = security_lane.route.as_ref().expect("lane route");
    assert_eq!(lane_route.engine, "beta");
    assert!(
        lane_route
            .rejected
            .iter()
            .any(|r| r.engine == "alpha" && r.why == RejectionWhy::SameEngineRefused),
        "lane route must expose rejected author engine: {:?}",
        lane_route.rejected
    );
    let lane_finding = security_lane
        .findings
        .iter()
        .find(|f| f.id == security_finding.finding.id.as_str())
        .expect("dismissed finding in lane detail");
    assert_eq!(
        lane_finding.commit.as_deref(),
        Some(security_finding.finding.commit.as_str())
    );
    assert_eq!(lane_finding.status, "dismissed");
    assert!(lane_finding.dismissed.is_some());

    // H1 invariant: list/task/crew reads never carry thread/worktree/protected/repro/answer_key or thread ids;
    // lane detail never carries worktree/protected/repro/answer_key.
    let (non_lane_text, lane_text) = everything_parts(&w, &crew_id, &subject).await;
    for field in ["worktree", "thread", "protected", "repro", "answer_key"] {
        assert!(!non_lane_text.contains(field), "a read names {field}");
    }
    for field in ["worktree", "protected", "repro", "answer_key"] {
        assert!(!lane_text.contains(field), "a lane read names {field}");
    }
    assert!(
        !non_lane_text.contains(worker_tid),
        "worker thread id leaked outside lane detail"
    );
    assert!(
        !non_lane_text.contains(lane_tid),
        "lane thread id leaked outside lane detail"
    );
}
