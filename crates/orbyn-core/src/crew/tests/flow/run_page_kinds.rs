//! The Run page names a page check's kind and, for a skipped one, the limit it recorded: read from the row's own label, once
//! the task is final, and never for a command that merely starts with a kind word.

use orbyn_contracts::{CrewObject, GateStage, object_id};
use serde_json::{Value, json};

use crate::crew::tests::flow::run_page::{
    add_gate, add_result, built_noting, evidence_for, result_that_ran,
};
use crate::crew::tests::review::support::arc;
use crate::crew::tests::support::harness::{brief, key, world};

pub(super) struct EvidenceSeed<'a> {
    pub(super) check: &'a str,
    pub(super) command: &'a str,
    pub(super) commit: &'a str,
    pub(super) proves: &'a str,
    pub(super) outcome: &'a str,
    pub(super) exit_code: Value,
}

pub(super) fn add_evidence_with(
    store: &crate::store::Store,
    task: &str,
    base: &Value,
    seed: EvidenceSeed<'_>,
) -> String {
    let mut value = base.clone();
    value["id"] = json!("");
    value["check"] = json!(seed.check);
    value["command"] = json!(seed.command);
    value["commit"] = json!(seed.commit);
    value["proves"] = json!(seed.proves);
    value["does_not_prove"] = json!("Anything else.");
    value["outcome"] = json!(seed.outcome);
    if seed.exit_code.is_null() {
        value.as_object_mut().unwrap().remove("exit_code");
    } else {
        value["exit_code"] = seed.exit_code;
    }
    value["duration_ms"] = json!(1);
    value["id"] = json!(object_id(&value).unwrap());
    store
        .add_crew_object(task, &CrewObject::parse(&value).unwrap())
        .unwrap();
    value["id"].as_str().unwrap().to_owned()
}

/// One fake evidence row of a later round with the outcome and exit code the test needs.
fn row(
    store: &crate::store::Store,
    task: &str,
    base: &Value,
    check: &str,
    command: &str,
    outcome: &str,
    exit_code: Value,
) -> String {
    add_evidence_with(
        store,
        task,
        base,
        EvidenceSeed {
            check,
            command,
            commit: &"d".repeat(40),
            proves: "It proves something.",
            outcome,
            exit_code,
        },
    )
}

#[tokio::test]
async fn a_skipped_page_check_carries_its_kind_and_limit_and_a_command_does_not() {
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

    let evidence = CrewObject::Evidence(evidence_for(&w, &id, "chk-run")).to_value();
    let gate = CrewObject::Gate(
        w.core
            .store
            .crew_gates(&id)
            .unwrap()
            .into_iter()
            .find(|gate| gate.stage == GateStage::Checks)
            .unwrap(),
    )
    .to_value();
    let result = CrewObject::Result(result_that_ran(&w, &id, "chk-run")).to_value();

    let skipped = row(
        &w.core.store,
        &id,
        &evidence,
        "chk-a11y",
        "accessibility_audit: not run by this version. Needs the desktop browser.",
        "skipped",
        Value::Null,
    );
    let page = row(
        &w.core.store,
        &id,
        &evidence,
        "chk-prev",
        "preview: chk-prev",
        "pass",
        Value::Null,
    );
    let command = row(
        &w.core.store,
        &id,
        &evidence,
        "chk-cmd",
        "preview: not a page check",
        "fail",
        json!(1),
    );
    let ids = vec![skipped.clone(), page.clone(), command.clone()];
    add_gate(&w.core.store, &id, &gate, ids, "A later round.");
    add_result(
        &w.core.store,
        &id,
        &result,
        json!([
            { "check": "chk-a11y", "evidence": skipped, "outcome": "skipped" },
            { "check": "chk-prev", "evidence": page, "outcome": "pass" },
            { "check": "chk-cmd", "evidence": command, "outcome": "fail" },
        ]),
        &"d".repeat(40),
        "Later.",
    );

    let checks = w.core.crew_flow_run(&id).unwrap().checks;
    let by = |check: &str| {
        checks
            .iter()
            .find(|row| row.label.contains(check))
            .unwrap_or_else(|| panic!("no row for {check}: {checks:?}"))
    };
    let a11y = by("accessibility_audit");
    assert_eq!(a11y.kind.as_deref(), Some("accessibility_audit"));
    assert_eq!(a11y.limit.as_deref(), Some("Needs the desktop browser."));
    let preview = by("preview: chk-prev");
    assert_eq!(preview.kind.as_deref(), Some("preview"));
    assert_eq!(preview.limit, None, "only a skipped row has a limit");
    let command = by("not a page check");
    assert_eq!(
        (command.kind.as_deref(), command.limit.as_deref()),
        (None, None)
    );
}
