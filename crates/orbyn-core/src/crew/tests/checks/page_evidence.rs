//! A page check's capped detail: the writer's normalizer (query stripping, redaction, caps, truncation), and the Run page
//! read, which returns the stored detail for a final task only and none for evidence stored without one.

use orbyn_contracts::{CrewObject, Evidence, GateStage, PageDetail, object_id};
use serde_json::{Value, json};

use crate::crew::page_detail::capped;
use crate::crew::tests::flow::run_page::{
    add_gate, add_result, built_noting, evidence_for, failing_key, result_that_ran,
};
use crate::crew::tests::review::support::arc;
use crate::crew::tests::support::harness::{Turn, brief, key, world};

fn preview(errors: &[&str]) -> PageDetail {
    PageDetail::Preview {
        status: Some(200),
        console_errors: 7,
        first_errors: errors.iter().map(|text| (*text).to_owned()).collect(),
        truncated: false,
    }
}

#[test]
fn lists_and_texts_are_cut_at_the_caps_and_say_so() {
    let long = "x".repeat(500);
    let many: Vec<&str> = vec![long.as_str(); 6];
    let PageDetail::Preview {
        first_errors,
        console_errors,
        truncated,
        ..
    } = capped(preview(&many))
    else {
        panic!("a preview stays a preview");
    };
    assert_eq!(first_errors.len(), 3);
    assert!(first_errors.iter().all(|text| text.chars().count() == 200));
    assert_eq!(console_errors, 7, "a count is never altered");
    assert!(truncated);

    let rules: Vec<String> = (0..15).map(|n| format!("rule-{n}")).collect();
    let PageDetail::Accessibility {
        rules,
        violations,
        truncated,
        ..
    } = capped(PageDetail::Accessibility {
        violations: 15,
        minor: 1,
        moderate: 2,
        serious: 3,
        critical: 4,
        rules,
        truncated: false,
    })
    else {
        panic!("an audit stays an audit");
    };
    assert_eq!(rules.len(), 10);
    assert_eq!(violations, 15);
    assert!(truncated);

    let PageDetail::Performance {
        metric,
        measured,
        limit,
        truncated,
        ..
    } = capped(PageDetail::Performance {
        metric: "m".repeat(100),
        measured: 90,
        limit: 80,
        unit: "ms".into(),
        truncated: false,
    })
    else {
        panic!("a budget stays a budget");
    };
    assert_eq!(metric.chars().count(), 64);
    assert_eq!((measured, limit), (90, 80));
    assert!(truncated);
}

#[test]
fn a_detail_within_the_caps_is_left_whole() {
    let detail = preview(&["TypeError: x is undefined"]);
    assert_eq!(capped(detail.clone()), detail);
}

#[test]
fn a_url_keeps_no_query_or_fragment() {
    let PageDetail::Preview { first_errors, .. } = capped(preview(&[
        "Failed to load http://127.0.0.1:4173/app.js?token=abc123&x=1 (404)",
        "see http://127.0.0.1:4173/page#section\nnext line",
    ])) else {
        panic!("a preview stays a preview");
    };
    assert_eq!(
        first_errors[0],
        "Failed to load http://127.0.0.1:4173/app.js (404)"
    );
    assert_eq!(first_errors[1], "see http://127.0.0.1:4173/page\nnext line");
}

#[test]
fn a_secret_is_redacted() {
    let secret = format!("sk-{}", "z".repeat(24));
    let PageDetail::Preview { first_errors, .. } =
        capped(preview(&[&format!("bad key {secret} sent")]))
    else {
        panic!("a preview stays a preview");
    };
    assert!(!first_errors[0].contains(&secret), "{first_errors:?}");
}

#[test]
fn the_worst_case_text_still_fits_the_byte_cap() {
    // Control characters escape to six bytes each: the widest a capped detail can serialize.
    let wide = "\u{1}".repeat(200);
    let detail = capped(preview(&[&wide, &wide, &wide]));
    detail.validate().unwrap();
    assert!(serde_json::to_string(&detail).unwrap().len() <= 4096);
    let rule = "\u{1}".repeat(64);
    let rules = vec![rule; 10];
    let detail = capped(PageDetail::Accessibility {
        violations: 10,
        minor: 0,
        moderate: 0,
        serious: 0,
        critical: 10,
        rules,
        truncated: false,
    });
    detail.validate().unwrap();
}

#[test]
fn an_uncapped_detail_is_refused_by_the_contract() {
    assert!(preview(&["a", "b", "c", "d"]).validate().is_err());
    assert!(preview(&[&"y".repeat(201)]).validate().is_err());
    assert!(capped(preview(&["a", "b", "c", "d"])).validate().is_ok());
}

/// One fake later-round evidence row, with `page` when the test gives one.
fn row(
    store: &crate::store::Store,
    task: &str,
    base: &Value,
    check: &str,
    page: Option<Value>,
) -> String {
    let mut value = base.clone();
    value["id"] = json!("");
    value["check"] = json!(check);
    value["command"] = json!(format!("preview: {check}"));
    value["commit"] = json!("d".repeat(40));
    value["proves"] = json!("It proves something.");
    value["does_not_prove"] = json!("Anything else.");
    value["outcome"] = json!("fail");
    value.as_object_mut().unwrap().remove("exit_code");
    value["duration_ms"] = json!(1);
    match page {
        Some(page) => value["page"] = page,
        None => {
            value.as_object_mut().unwrap().remove("page");
        }
    }
    value["id"] = json!(object_id(&value).unwrap());
    store
        .add_crew_object(task, &CrewObject::parse(&value).unwrap())
        .unwrap();
    value["id"].as_str().unwrap().to_owned()
}

fn stored_page() -> Value {
    json!({
        "kind": "preview",
        "status": 500,
        "console_errors": 2,
        "first_errors": ["Uncaught TypeError"],
        "truncated": false,
    })
}

#[tokio::test]
async fn a_final_task_reads_the_stored_page_detail_and_old_evidence_has_none() {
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

    let with = row(
        &w.core.store,
        &id,
        &evidence,
        "chk-new",
        Some(stored_page()),
    );
    let without = row(&w.core.store, &id, &evidence, "chk-old", None);
    add_gate(
        &w.core.store,
        &id,
        &gate,
        vec![with.clone(), without.clone()],
        "A later round.",
    );
    add_result(
        &w.core.store,
        &id,
        &result,
        json!([
            { "check": "chk-new", "evidence": with, "outcome": "fail" },
            { "check": "chk-old", "evidence": without, "outcome": "fail" },
        ]),
        &"d".repeat(40),
        "Later.",
    );

    let stored: Evidence = w
        .core
        .store
        .crew_evidence(&id)
        .unwrap()
        .into_iter()
        .find(|row| row.id.as_str() == with)
        .unwrap();
    let want = stored.page.clone();
    assert!(want.is_some());

    let checks = w.core.crew_flow_run(&id).unwrap().checks;
    let by = |check: &str| {
        checks
            .iter()
            .find(|row| row.label.ends_with(check))
            .unwrap_or_else(|| panic!("no row for {check}: {checks:?}"))
    };
    assert_eq!(by("chk-new").page, want);
    assert_eq!(by("chk-old").page, None);
}

#[tokio::test]
async fn a_round_that_is_not_final_shows_no_page_detail() {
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

    let base = CrewObject::Evidence(w.core.store.crew_evidence(&id).unwrap().remove(0)).to_value();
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
    let with = row(&w.core.store, &id, &base, "chk-new", Some(stored_page()));
    add_gate(&w.core.store, &id, &gate, vec![with], "A later round.");

    let page = w.core.crew_flow_run(&id).unwrap();
    assert!(!page.finished);
    assert!(!page.checks.is_empty());
    assert!(
        page.checks.iter().all(|check| check.page.is_none()),
        "{:?}",
        page.checks
    );
    assert!(
        !serde_json::to_string(&page)
            .unwrap()
            .contains("Uncaught TypeError")
    );
}
