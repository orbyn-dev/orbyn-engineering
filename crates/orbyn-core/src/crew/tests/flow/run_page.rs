//! The Run page read (Crew Preview) on fake engines: a finished task shows its prompt, the checks of its latest
//! verification round, what it published and what was not verified; a running task shows the rows but no check text until
//! it is final; a finished task never names a running sibling's key; a repro is never a check; a long brief is cut and says
//! a value was hidden; the answer key's id never reaches it.

use std::path::Path;

use orbyn_contracts::{
    CrewId, CrewMember, CrewObject, CrewResult, CrewTimestamp, CrewToken, Evidence, GateStage,
    object_id,
};
use serde_json::{Value, json};

use crate::crew::Stamper;
use crate::crew::tests::review::support::{arc, commit_all, crew, finding, repro_for, reviewed};
use crate::crew::tests::support::harness::{KEY_MARKER, Turn, World, brief, key, world};
use crate::error::CoreError;

/// The builder writes a file under `src/` and reports, naming what no check covered.
pub(in crate::crew::tests) fn built_noting(root: &Path) -> Turn {
    std::fs::write(root.join("src/lib.txt"), "fn parse_duration() {}\n").unwrap();
    Turn::Report(json!({ "summary": "Added it.", "not_verified": ["Windows paths."] }))
}

/// One fake row as the page reads it: a later verification round's Evidence, built from a real one.
fn add_evidence(
    store: &crate::store::Store,
    task: &str,
    base: &Value,
    check: &str,
    command: &str,
    commit: &str,
    proves: &str,
) -> String {
    let mut value = base.clone();
    value["id"] = json!("");
    value["check"] = json!(check);
    value["command"] = json!(command);
    value["commit"] = json!(commit);
    value["proves"] = json!(proves);
    value["does_not_prove"] = json!("Anything else.");
    value["outcome"] = json!("pass");
    value["exit_code"] = json!(0);
    value["duration_ms"] = json!(1);
    value["id"] = json!(object_id(&value).unwrap());
    store
        .add_crew_object(task, &CrewObject::parse(&value).unwrap())
        .unwrap();
    value["id"].as_str().unwrap().to_owned()
}

/// A later checks gate citing exactly `evidence`, built from a real one.
pub(in crate::crew::tests) fn add_gate(
    store: &crate::store::Store,
    task: &str,
    base: &Value,
    evidence: Vec<String>,
    reason: &str,
) {
    let mut value = base.clone();
    value["id"] = json!("");
    value["evidence"] = json!(evidence);
    value["created_at"] = json!("2027-01-01T00:00:00Z");
    value["reason"] = json!(reason);
    value["id"] = json!(object_id(&value).unwrap());
    store
        .add_crew_object(task, &CrewObject::parse(&value).unwrap())
        .unwrap();
}

/// The result that round wrote, built from a real one.
pub(in crate::crew::tests) fn add_result(
    store: &crate::store::Store,
    task: &str,
    base: &Value,
    checks: Value,
    commit: &str,
    note: &str,
) {
    let mut value = base.clone();
    value["id"] = json!("");
    value["checks"] = checks;
    value["commit"] = json!(commit);
    value["not_verified"] = json!([note]);
    value["created_at"] = json!("2027-01-01T00:00:01Z");
    value["summary"] = json!("The newer round passed.");
    value["id"] = json!(object_id(&value).unwrap());
    store
        .add_crew_object(task, &CrewObject::parse(&value).unwrap())
        .unwrap();
}

/// The one row a read returned, unpacked by pattern so a test never reads a place in the list. A read that returns none
/// or several fails here with the rows attached.
fn one<'a, T: std::fmt::Debug>(rows: &'a [T], what: &str) -> &'a T {
    match rows {
        [row] => row,
        [] => panic!("no {what}: {rows:?}"),
        _ => panic!("{} {what}s where one is expected: {rows:?}", rows.len()),
    }
}

/// The review task of the one lane a test asks for. A review answer lists its lanes in start order, not in a fixture's
/// order, and a lane a repo rule adds must not become the lane the test waits on.
fn one_lane(mut lanes: Vec<String>) -> String {
    assert_eq!(
        lanes.len(),
        1,
        "the test asks for one lane, and no rule adds another: {lanes:?}"
    );
    lanes.pop().expect("the lane's review task")
}

/// The one fix brief a subject has: one confirmed finding starts one fix, so a second brief is a bug in the product.
fn only_fix(w: &World, subject: &str) -> crate::store::CrewFix {
    let mut fixes = w.core.store.crew_fixes_of(subject).unwrap();
    assert_eq!(
        fixes.len(),
        1,
        "one confirmed finding starts one fix: {fixes:?}"
    );
    fixes.pop().expect("the fix brief")
}

/// The evidence one check of the build round wrote, found by the check it records rather than by its place in the
/// task's evidence list.
pub(in crate::crew::tests) fn evidence_for(w: &World, task: &str, check: &str) -> Evidence {
    w.core
        .store
        .crew_evidence(task)
        .unwrap()
        .into_iter()
        .find(|evidence| evidence.check.as_str() == check)
        .unwrap_or_else(|| panic!("the evidence for the {check} check"))
}

/// The build round's result that ran this check, found by the check its own list names rather than by its place in the
/// task's results.
pub(in crate::crew::tests) fn result_that_ran(w: &World, task: &str, check: &str) -> CrewResult {
    w.core
        .store
        .crew_results(task)
        .unwrap()
        .into_iter()
        .find(|result| result.checks.iter().any(|row| row.check.as_str() == check))
        .unwrap_or_else(|| panic!("the result that ran the {check} check"))
}

pub(in crate::crew::tests) fn failing_key() -> Value {
    json!({
        "checks": [{ "id": "chk-fail", "kind": "command",
            "params": { "run": "git grep --no-index -q NEVERHERE -- src/lib.txt" },
            "proves": "The marker is absent." }],
        "protected_paths": ["tests/**"]
    })
}

#[tokio::test]
async fn a_finished_task_shows_its_prompt_its_checks_and_what_was_not_verified() {
    let w = world(true, arc(|_, root| built_noting(root))).await;
    let (answer, error) = w
        .start(
            brief(json!({ "engine": { "id": "alpha", "assigned_by": "person" } })),
            key(),
        )
        .await;
    assert!(!error, "{answer}");
    let id = answer["task"].as_str().unwrap().to_owned();
    w.until_state(&id, "passed").await;

    let page = w.core.crew_flow_run(&id).unwrap();
    assert_eq!(
        (page.task.as_str(), page.state.as_str()),
        (id.as_str(), "passed")
    );
    assert!(page.finished);
    // The answer key's preview check cannot run on this device and says why at some length, so the page cuts that one text
    // and says it did (`truncated`). Nothing else on this page is cut: only the preview texts are long.
    assert!(
        page.truncated,
        "the long preview reason should be flagged as cut"
    );
    let long: Vec<&str> = page
        .checks
        .iter()
        .map(|c| c.label.as_str())
        .chain(page.not_verified.iter().map(String::as_str))
        .filter(|text| text.chars().count() >= 100)
        .collect();
    assert!(
        !long.is_empty() && long.iter().all(|text| text.starts_with("preview:")),
        "{long:?}"
    );

    // The prompt is the person's own brief.
    let prompt = page.prompt.as_ref().expect("the task has a brief");
    assert_eq!(prompt.text, "Add a parse_duration function.");
    assert!(!prompt.hidden && !prompt.truncated);

    // The command check ran, with its own record: the command as written, its exit code, how long it took and what it proves.
    let command = page
        .checks
        .iter()
        .find(|c| c.label.contains(KEY_MARKER))
        .expect("the command check is on the page");
    assert_eq!(command.label, format!("echo {KEY_MARKER}"));
    assert_eq!(command.outcome, "pass");
    assert_eq!(command.exit_code, Some(0));
    assert_eq!(command.proves, "The command exits 0.");
    assert_eq!(command.commit.chars().count(), 40);

    // What no check covered is the run's own answer, and the proof covers one commit.
    assert!(
        page.not_verified
            .iter()
            .any(|t| t.contains("Windows paths")),
        "{:?}",
        page.not_verified
    );
    assert_eq!(page.commit.as_deref(), Some(command.commit.as_str()));
    // No pull request was made for this task here.
    assert!(page.pull.is_none());

    // The answer key's id never reaches the page, and neither does a path on this machine.
    let body = serde_json::to_string(&page).unwrap();
    let key_id = w.core.store.crew_answer_key(&id).unwrap().unwrap().id;
    assert!(
        !body.contains(key_id.as_str()),
        "the page holds the key's id"
    );
    assert!(
        !body.contains(&w.repo.to_string_lossy().to_string()),
        "the page holds a path on this machine"
    );
}

fn stamper() -> Stamper {
    Stamper {
        crew_id: CrewId::new("crew-1").unwrap(),
        engine: CrewToken::new("claude").unwrap(),
        member: CrewMember::new("lead-01").unwrap(),
        now: CrewTimestamp::new("2026-11-12T10:00:00Z").unwrap(),
    }
}

#[tokio::test]
async fn a_long_prompt_is_cut_and_the_page_says_a_value_was_hidden() {
    let w = world(true, arc(|_, root| built_noting(root))).await;
    // A task that never ran: the read answers from its stored brief alone, and shows no check.
    let secret = "AKIAIOSFODNN7EXAMPLE";
    let outcome = format!("Use {secret} once. {}", "word ".repeat(420));
    let length = outcome.chars().count();
    let stamper = stamper();
    let brief = stamper
        .brief(&json!({
            "kind": "implement",
            "outcome": outcome,
            "inputs": [],
            "files": [{ "path": "src/**", "mode": "write" }],
            "allowed_effects": ["read_repo", "write_leased", "run_checks"],
            "stop_when": ["Done."],
            "budget": { "turns": 20, "minutes": 30 }
        }))
        .unwrap();
    let key = stamper.answer_key(&key(), &brief.id).unwrap();
    let task = w
        .core
        .store
        .create_crew_task(&brief, &key, "run-long")
        .unwrap();

    let page = w.core.crew_flow_run(&task.id).unwrap();
    assert!(!page.finished, "the task never ran");
    let prompt = page.prompt.expect("the task has a brief");
    assert!(
        prompt.truncated,
        "a {length}-character brief is cut at 2,000"
    );
    assert!(
        prompt.hidden,
        "the key-shaped value is hidden, and the page says so"
    );
    assert!(
        prompt.text.chars().count() <= 2000,
        "{}",
        prompt.text.chars().count()
    );
    assert!(!prompt.text.contains(secret), "the secret is not quoted");
    assert!(page.checks.is_empty());
    assert!(page.commit.is_none());
    assert!(page.pull.is_none());
}

#[tokio::test]
async fn a_running_task_shows_its_check_rows_without_text_until_it_is_final() {
    let w = world(
        true,
        arc(|n, root| match n {
            0 => {
                std::fs::write(root.join("src/lib.txt"), "fn parse_duration() {}\n").unwrap();
                Turn::Report(json!({ "summary": "Added it." }))
            }
            _ => Turn::Hang,
        }),
    )
    .await;
    let (answer, error) = w
        .start(
            brief(json!({ "engine": { "id": "alpha", "assigned_by": "person" } })),
            failing_key(),
        )
        .await;
    assert!(!error, "{answer}");
    let id = answer["task"].as_str().unwrap().to_owned();
    w.until("the failed round and its retry", |w| {
        w.task(&id).state == "running"
            && !w.core.store.crew_evidence(&id).unwrap().is_empty()
            && !w.core.store.crew_results(&id).unwrap().is_empty()
    })
    .await;

    let page = w.core.crew_flow_run(&id).unwrap();
    assert!(!page.finished);
    assert!(!page.checks.is_empty(), "the check rows are shown");
    assert!(
        page.checks
            .iter()
            .all(|check| check.label.is_empty() && check.proves.is_empty()),
        "{:?}",
        page.checks
    );
    assert!(page.not_verified.is_empty());
    let body = serde_json::to_string(&page).unwrap();
    assert!(
        !body.contains("NEVERHERE"),
        "a running task's page held its check text"
    );
    assert!(
        page.checks.iter().all(|check| check.outcome == "fail"),
        "{:?}",
        page.checks
    );

    w.core.crew_cancel_task(&id, None, "test").await.unwrap();
    assert_eq!(w.task(&id).state, "cancelled");
    let page = w.core.crew_flow_run(&id).unwrap();
    assert!(page.finished);
    assert!(
        !page.checks.is_empty(),
        "the last verification's rows stay after the task is final"
    );
    assert!(
        page.checks
            .iter()
            .any(|check| check.label.contains("NEVERHERE")),
        "{:?}",
        page.checks
    );
    assert!(
        page.checks
            .iter()
            .any(|check| check.proves == "The marker is absent."),
        "{:?}",
        page.checks
    );
}

#[tokio::test]
async fn a_finished_task_does_not_name_a_running_siblings_check() {
    let w = crew(arc(|n, root| match n {
        0 => {
            std::fs::write(root.join("src/lib.txt"), "fn parse_duration() {}\n").unwrap();
            Turn::Report(json!({ "summary": "Added it." }))
        }
        _ => Turn::Hang,
    }))
    .await;
    let done = w.built_work().await;
    let (answer, error) = w
        .start(
            brief(
                json!({ "outcome": "Still running.", "engine": { "id": "alpha", "assigned_by": "person" } }),
            ),
            key(),
        )
        .await;
    assert!(!error, "{answer}");
    let running = answer["task"].as_str().unwrap().to_owned();
    w.until_state(&running, "running").await;

    let page = w.core.crew_flow_run(&done).unwrap();
    assert!(page.finished);
    assert!(!page.checks.is_empty());
    let body = serde_json::to_string(&page).unwrap();
    assert!(
        !body.contains(KEY_MARKER),
        "a finished task named a running sibling's key"
    );
}

/// A fix that changes the finding's file, commits it and reports its own note, so the fix round differs from the build's.
fn fixed_with_note(root: &Path) -> Turn {
    let mut text = std::fs::read_to_string(root.join("src/lib.txt")).unwrap_or_default();
    text.push_str("FIXED\n");
    std::fs::write(root.join("src/lib.txt"), text).unwrap();
    commit_all(root, "fix");
    Turn::Report(json!({ "summary": "fixed", "not_verified": ["The fix's own note."] }))
}

#[tokio::test]
async fn a_fix_round_supplies_its_own_checks_commit_and_not_verified_lines() {
    let w = crew(arc(|n, root| match n {
        0 => {
            std::fs::write(root.join("src/lib.txt"), "fn parse_duration() {}\n").unwrap();
            Turn::Report(json!({
                "summary": "Added it.",
                "not_verified": ["The original round's note."]
            }))
        }
        1 => reviewed(vec![finding("src/lib.txt", 1, "It is wrong.")]),
        2 => fixed_with_note(root),
        _ => Turn::Hang,
    }))
    .await;
    let subject = w.built_work().await;
    let lane = one_lane(w.review(&subject, &["correctness"]).await);
    w.until_state(&lane, "passed").await;
    let found = w.first_finding(&subject);
    let (answer, error) = w
        .lead(
            "crew_check_finding",
            json!({ "finding": found, "repro": repro_for("repro-page", "src/lib.txt") }),
        )
        .await;
    assert!(!error, "{answer}");
    assert_eq!(answer["fix"]["started"], true, "{answer}");
    let fix = only_fix(&w, &subject).fix_task_id;
    w.until("the fix round and its result", |w| {
        w.task(&fix).state == "passed" && !w.core.store.crew_results(&fix).unwrap().is_empty()
    })
    .await;

    // A task's results are stored oldest first, so the last is the round that ended the task: the one the page shows.
    let subject_result = w.core.store.crew_results(&subject).unwrap().pop().unwrap();
    let fix_result = w.core.store.crew_results(&fix).unwrap().pop().unwrap();
    let page = w.core.crew_flow_run(&subject).unwrap();
    assert!(page.finished);
    assert!(
        page.checks
            .iter()
            .any(|check| check.label == format!("echo {KEY_MARKER}")),
        "{:?}",
        page.checks
    );
    assert!(
        page.checks
            .iter()
            .all(|check| !check.label.contains("git grep")),
        "a repro became a check: {:?}",
        page.checks
    );
    assert!(
        page.checks
            .iter()
            .any(|check| check.label.contains("chk-fix-touched")),
        "the page did not take the fix round's checks: {:?}",
        page.checks
    );
    assert_eq!(
        page.commit.as_deref(),
        fix_result.commit.as_ref().map(|commit| commit.as_str()),
        "the page's commit is the fix round's"
    );
    assert_ne!(
        page.commit.as_deref(),
        subject_result.commit.as_ref().map(|commit| commit.as_str()),
        "the page did not take the original round's commit"
    );
    assert!(
        page.not_verified
            .iter()
            .any(|line| line.contains("The fix's own note.")),
        "{:?}",
        page.not_verified
    );
    assert!(
        !page
            .not_verified
            .iter()
            .any(|line| line.contains("The original round's note.")),
        "the page took the original round's not-verified lines: {:?}",
        page.not_verified
    );
    let body = serde_json::to_string(&page).unwrap();
    assert!(
        !body.contains("git grep --no-index -q FIXED"),
        "a repro command reached the page"
    );
    // A fix is a round of another task, not a work task with a Run page of its own.
    assert!(matches!(
        w.core.crew_flow_run(&fix),
        Err(CoreError::NotFound(_))
    ));
}

#[tokio::test]
async fn a_page_shows_only_the_newest_verification_round() {
    let w = world(true, arc(|_, root| built_noting(root))).await;
    let (answer, error) = w
        .start(
            brief(json!({ "engine": { "id": "alpha", "assigned_by": "person" } })),
            key(),
        )
        .await;
    assert!(!error, "{answer}");
    let id = answer["task"].as_str().unwrap().to_owned();
    w.until_state(&id, "passed").await;

    let base_evidence = CrewObject::Evidence(evidence_for(&w, &id, "chk-run")).to_value();
    let base_gate = CrewObject::Gate(
        w.core
            .store
            .crew_gates(&id)
            .unwrap()
            .into_iter()
            .find(|gate| gate.stage == GateStage::Checks)
            .unwrap(),
    )
    .to_value();
    let base_result = CrewObject::Result(result_that_ran(&w, &id, "chk-run")).to_value();

    let commit = "e".repeat(40);
    let evidence = add_evidence(
        &w.core.store,
        &id,
        &base_evidence,
        "chk-new",
        "echo newer-round",
        &commit,
        "The newer round proves it.",
    );
    add_gate(
        &w.core.store,
        &id,
        &base_gate,
        vec![evidence.clone()],
        "The newer round passed.",
    );
    add_result(
        &w.core.store,
        &id,
        &base_result,
        json!([{ "check": "chk-new", "evidence": evidence, "outcome": "pass" }]),
        &commit,
        "The newer round's note.",
    );

    let page = w.core.crew_flow_run(&id).unwrap();
    let check = one(&page.checks, "check");
    assert_eq!(check.label, "echo newer-round");
    assert_eq!(check.proves, "The newer round proves it.");
    assert_eq!(page.commit.as_deref(), Some(commit.as_str()));
    assert_eq!(
        page.not_verified,
        vec!["The newer round's note.".to_owned()]
    );
    assert!(!page.truncated);
}

#[tokio::test]
async fn a_cap_keeps_the_newest_checks() {
    let w = world(true, arc(|_, root| built_noting(root))).await;
    let (answer, error) = w
        .start(
            brief(json!({ "engine": { "id": "alpha", "assigned_by": "person" } })),
            key(),
        )
        .await;
    assert!(!error, "{answer}");
    let id = answer["task"].as_str().unwrap().to_owned();
    w.until_state(&id, "passed").await;

    let base_evidence = CrewObject::Evidence(evidence_for(&w, &id, "chk-run")).to_value();
    let base_gate = CrewObject::Gate(
        w.core
            .store
            .crew_gates(&id)
            .unwrap()
            .into_iter()
            .find(|gate| gate.stage == GateStage::Checks)
            .unwrap(),
    )
    .to_value();
    let base_result = CrewObject::Result(result_that_ran(&w, &id, "chk-run")).to_value();

    let mut evidence = Vec::new();
    let mut checks = Vec::new();
    for n in 0..51 {
        let evidence_id = add_evidence(
            &w.core.store,
            &id,
            &base_evidence,
            &format!("chk-{n}"),
            &format!("check {n}"),
            &format!("{n:040x}"),
            "It proves.",
        );
        checks.push(
            json!({ "check": format!("chk-{n}"), "evidence": evidence_id.clone(), "outcome": "pass" }),
        );
        evidence.push(evidence_id);
    }
    add_gate(
        &w.core.store,
        &id,
        &base_gate,
        evidence,
        "The capped round passed.",
    );
    add_result(
        &w.core.store,
        &id,
        &base_result,
        json!(checks),
        &"e".repeat(40),
        "The capped round's note.",
    );

    let page = w.core.crew_flow_run(&id).unwrap();
    assert!(page.truncated);
    // The cap drops the oldest check and keeps the newest fifty in their round order.
    let labels: Vec<String> = page
        .checks
        .iter()
        .map(|check| check.label.clone())
        .collect();
    assert_eq!(
        labels,
        (1..=50).map(|n| format!("check {n}")).collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn a_long_check_command_cut_at_its_cap_says_the_page_was_truncated() {
    let w = world(true, arc(|_, root| built_noting(root))).await;
    let command = format!("echo {}", "a".repeat(995));
    let key = json!({
        "checks": [{ "id": "chk-long", "kind": "command", "params": { "run": command },
            "proves": "It prints." }],
        "protected_paths": []
    });
    let (answer, error) = w
        .start(
            brief(json!({ "engine": { "id": "alpha", "assigned_by": "person" } })),
            key,
        )
        .await;
    assert!(!error, "{answer}");
    let id = answer["task"].as_str().unwrap().to_owned();
    w.until_state(&id, "passed").await;

    let page = w.core.crew_flow_run(&id).unwrap();
    assert!(
        page.truncated,
        "a 1,000-character command was cut and the page did not say so"
    );
    let check = one(&page.checks, "check");
    assert!(
        check.label.chars().count() <= 200,
        "{}",
        check.label.chars().count()
    );
}

/// The builder reports `plans` through its engine's plan tool, in order, then reports.
fn built_planning(root: &Path, plans: Vec<Value>) -> Turn {
    std::fs::write(root.join("src/lib.txt"), "fn parse_duration() {}\n").unwrap();
    Turn::Plan(json!({ "summary": "Added it." }), plans)
}

#[tokio::test]
async fn the_plan_is_the_workers_last_one_with_its_engine_scrubbed_and_capped() {
    let secret = "AKIAIOSFODNN7EXAMPLE";
    let first = json!({ "steps": [{ "title": "An early plan", "status": "pending" }] });
    let mut steps: Vec<Value> = (1..=34)
        .map(|n| json!({ "title": format!("Step {n}"), "status": "completed" }))
        .collect();
    steps[0] = json!({ "title": format!("Use the token {secret} once"), "status": "in_progress" });
    steps[1] = json!({ "title": "word ".repeat(52), "status": "pending" });
    steps[2] = json!({ "title": "  ", "status": "pending" });
    let last = json!({ "steps": steps, "explanation": "ignored" });
    let w = world(
        true,
        arc(move |_, root| built_planning(root, vec![first.clone(), last.clone()])),
    )
    .await;
    let (answer, error) = w
        .start(
            brief(json!({ "engine": { "id": "alpha", "assigned_by": "person" } })),
            key(),
        )
        .await;
    assert!(!error, "{answer}");
    let id = answer["task"].as_str().unwrap().to_owned();
    w.until_state(&id, "passed").await;

    let page = w.core.crew_flow_run(&id).unwrap();
    let plan = page.plan.expect("the worker reported a plan");
    // Only the last plan, the first 30 of its steps with an empty one dropped, every one with the engine that reported it.
    assert_eq!(plan.len(), 30);
    assert!(plan.iter().all(|step| step.engine == "alpha"));
    assert!(plan.iter().all(|step| step.step != "An early plan"));
    assert_eq!(plan[0].status, "running");
    assert_eq!(plan[1].status, "pending");
    assert_eq!(plan[2].step, "Step 4");
    assert_eq!(plan[2].status, "completed");
    assert!(plan[1].step.chars().count() <= 200 && plan[1].step.chars().count() > 150);
    assert!(
        !plan[0].step.contains(secret),
        "a key in a step is hidden: {}",
        plan[0].step
    );
    assert!(page.truncated);
}

#[tokio::test]
async fn an_engine_that_reported_no_plan_leaves_the_plan_absent() {
    let w = world(true, arc(|_, root| built_noting(root))).await;
    let (answer, error) = w
        .start(
            brief(json!({ "engine": { "id": "alpha", "assigned_by": "person" } })),
            key(),
        )
        .await;
    assert!(!error, "{answer}");
    let id = answer["task"].as_str().unwrap().to_owned();
    w.until_state(&id, "passed").await;
    assert!(w.core.crew_flow_run(&id).unwrap().plan.is_none());

    // A plan with no steps is no plan either.
    let empty = json!({ "steps": [] });
    let w = world(
        true,
        arc(move |_, root| built_planning(root, vec![empty.clone()])),
    )
    .await;
    let (answer, error) = w
        .start(
            brief(json!({ "engine": { "id": "alpha", "assigned_by": "person" } })),
            key(),
        )
        .await;
    assert!(!error, "{answer}");
    let id = answer["task"].as_str().unwrap().to_owned();
    w.until_state(&id, "passed").await;
    assert!(w.core.crew_flow_run(&id).unwrap().plan.is_none());
}

/// The task's forge intent, published as pull request 7 with `url` (as the publish records them).
fn publish_intent(w: &World, task: &str, url: Option<&str>) -> crate::store::ForgeMerge {
    use crate::store::{ForgeMerge, ForgePhase};
    let mut intent = ForgeMerge {
        task_id: task.to_owned(),
        repo: "/checkout".into(),
        remote: "origin".into(),
        branch: "main".into(),
        source: "crew/task-1".into(),
        candidate: "a".repeat(40),
        base: "b".repeat(40),
        combined: Some("c".repeat(40)),
        pull: None,
        phase: ForgePhase::Prepared,
        merge_commit: None,
        evidence: vec![format!("sha256:{}", "d".repeat(64))],
        note: None,
        merge_sent: false,
        pull_url: None,
        revision: 0,
    };
    w.core.store.add_crew_forge_merge(&intent).unwrap();
    intent.phase = ForgePhase::Publishing;
    w.core.store.save_crew_forge_merge(&mut intent).unwrap();
    intent.phase = ForgePhase::AwaitingCi;
    intent.pull = Some(7);
    intent.pull_url = url.map(str::to_owned);
    w.core.store.save_crew_forge_merge(&mut intent).unwrap();
    intent
}

#[tokio::test]
async fn a_published_pull_request_names_its_address_and_the_head_the_run_published() {
    let w = world(true, arc(|_, root| built_noting(root))).await;
    let (answer, error) = w
        .start(
            brief(json!({ "engine": { "id": "alpha", "assigned_by": "person" } })),
            key(),
        )
        .await;
    assert!(!error, "{answer}");
    let id = answer["task"].as_str().unwrap().to_owned();
    w.until_state(&id, "passed").await;
    publish_intent(&w, &id, Some("https://example.invalid/repo/pull/7"));

    let page = w.core.crew_flow_run(&id).unwrap();
    let pull = page.pull.expect("the intent published a pull request");
    assert_eq!(pull.number, Some(7));
    assert_eq!(
        pull.url.as_deref(),
        Some("https://example.invalid/repo/pull/7")
    );
    assert_eq!(pull.head.as_deref(), Some("a".repeat(40).as_str()));
}

#[tokio::test]
async fn a_pull_request_recorded_without_an_address_names_the_head_and_no_url() {
    let w = world(true, arc(|_, root| built_noting(root))).await;
    let (answer, error) = w
        .start(
            brief(json!({ "engine": { "id": "alpha", "assigned_by": "person" } })),
            key(),
        )
        .await;
    assert!(!error, "{answer}");
    let id = answer["task"].as_str().unwrap().to_owned();
    w.until_state(&id, "passed").await;
    publish_intent(&w, &id, None);

    let pull = w.core.crew_flow_run(&id).unwrap().pull.unwrap();
    assert_eq!(pull.number, Some(7));
    assert_eq!(pull.url, None);
    assert!(pull.head.is_some());
}

#[tokio::test]
async fn verifying_a_finished_run_checks_its_local_signature_and_object_hashes() {
    let w = world(true, arc(|_, root| built_noting(root))).await;
    let (answer, error) = w
        .start(
            brief(json!({ "engine": { "id": "alpha", "assigned_by": "person" } })),
            key(),
        )
        .await;
    assert!(!error, "{answer}");
    let id = answer["task"].as_str().unwrap().to_owned();
    w.until_state(&id, "passed").await;

    // A finished task is signed with this device's key and verifies cleanly (by task id and run id).
    let verified = w.core.crew_flow_run_verify(&id).unwrap();
    assert_eq!(
        verified.status,
        orbyn_contracts::FlowRunVerifyStatus::Verified
    );
    assert!(
        verified
            .signed_at
            .as_deref()
            .is_some_and(|at| !at.is_empty())
    );
    let run_id = w.core.store.crew_task(&id).unwrap().unwrap().run_id;
    assert_eq!(w.core.crew_flow_run_verify(&run_id).unwrap(), verified);

    // Unknown or non-work tasks return not_found.
    assert!(matches!(
        w.core.crew_flow_run_verify("sha256:does-not-exist"),
        Err(CoreError::NotFound(_))
    ));

    // A tampered signature or digest fails with Mismatch.
    let mut sig = w.core.store.crew_run_signature(&id).unwrap().unwrap();
    sig.signature = "0".repeat(128);
    w.core.store.record_crew_run_signature(&sig).unwrap();
    let bad_sig = w.core.crew_flow_run_verify(&id).unwrap();
    assert_eq!(
        bad_sig.status,
        orbyn_contracts::FlowRunVerifyStatus::Mismatch
    );
    assert_eq!(bad_sig.signed_at, None);

    // A signature from another device (different public key) reads as Unsigned.
    sig.public_key = "ff".repeat(32);
    w.core.store.record_crew_run_signature(&sig).unwrap();
    let other_device = w.core.crew_flow_run_verify(&id).unwrap();
    assert_eq!(
        other_device.status,
        orbyn_contracts::FlowRunVerifyStatus::Unsigned
    );
    assert_eq!(other_device.signed_at, None);

    // Removing the signing key file also reads as Unsigned without blocking reads.
    std::fs::remove_file(w.core.config.data_dir.join("crew-signing.key")).unwrap();
    let no_key = w.core.crew_flow_run_verify(&id).unwrap();
    assert_eq!(
        no_key.status,
        orbyn_contracts::FlowRunVerifyStatus::Unsigned
    );
    assert!(w.core.crew_flow_run(&id).is_ok());
}

#[tokio::test]
async fn an_unsigned_or_unfinished_task_verifies_as_unsigned_without_error() {
    let w = world(true, arc(|_, root| built_noting(root))).await;
    let (answer, error) = w
        .start(
            brief(json!({ "engine": { "id": "alpha", "assigned_by": "person" } })),
            key(),
        )
        .await;
    assert!(!error, "{answer}");
    let id = answer["task"].as_str().unwrap().to_owned();
    w.until_state(&id, "passed").await;

    // Delete the signature row to simulate a run recorded before signing existed.
    let conn = rusqlite::Connection::open(w.core.config.data_dir.join("orbyn.sqlite3")).unwrap();
    conn.execute("DELETE FROM crew_run_signatures WHERE task_id = ?1", [&id])
        .unwrap();

    let unsigned = w.core.crew_flow_run_verify(&id).unwrap();
    assert_eq!(
        unsigned.status,
        orbyn_contracts::FlowRunVerifyStatus::Unsigned
    );
    assert_eq!(unsigned.signed_at, None);
}
