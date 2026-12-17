//! Tests for the approval and verification recorded-fact candidates (K9-a follow-up).

use orbyn_contracts::{
    ActionKind, Approval, ApprovalState, CheckOutcome, CrewAuthor, CrewCommit, CrewHash, CrewId,
    CrewObject, CrewRole, CrewShortText, CrewToken, Evidence, PolicyDecision, PolicyEffect,
};
use serde_json::json;

use super::{candidates, compaction, fixture};
use crate::crew::tests::support::harness::World;
use crate::store::NewApproval;

/// One decided (or pending) approval recorded on `thread`; raw `detail` and target canaries prove
/// candidate collection never reads them.
pub(crate) fn record_approval(w: &World, thread: &str, summary: &str) -> Approval {
    let run = w
        .core
        .store
        .thread(thread)
        .unwrap()
        .active_run
        .expect("the thread's run is open")
        .id;
    w.core
        .store
        .create_approval(NewApproval {
            id: format!("appr-{}", crate::util::new_id()),
            run_id: run,
            engine: "alpha".into(),
            kind: ActionKind::Command,
            target: "TARGET_CANARY never restored".into(),
            summary: summary.into(),
            detail: json!({ "command": "RAW_DETAIL_CANARY never restored" }),
            decision: PolicyDecision {
                effect: PolicyEffect::Ask,
                rule_id: None,
                source: "default".into(),
                reason: "test".into(),
            },
            via: None,
        })
        .unwrap()
}

/// One Evidence row recorded for the worker's own task. Excerpt is stored as given so a test can
/// prove candidate secret omission; normal verification stores it redacted.
pub(crate) fn record_evidence(
    w: &World,
    worker: &str,
    check: &str,
    command: &str,
    outcome: CheckOutcome,
    excerpt: &str,
) -> String {
    let (task, _) = w
        .core
        .store
        .crew_task_for_worker(worker)
        .unwrap()
        .expect("the fixture worker has a task");
    let mut evidence = Evidence {
        v: 0,
        id: CrewHash::new(format!("sha256:{}", "1".repeat(64))).unwrap(),
        crew_id: CrewId::new(task.crew_id.clone()).unwrap(),
        author: CrewAuthor {
            role: CrewRole::Core,
            engine: CrewToken::new("core").unwrap(),
            member: None,
        },
        created_at: crate::crew::leases::timestamp(crate::util::unix_now()).unwrap(),
        run_id: CrewId::new(task.run_id.clone()).unwrap(),
        check: CrewId::new(check).unwrap(),
        claim: None,
        command: CrewShortText::new(command).unwrap(),
        outcome,
        exit_code: Some(0),
        duration_ms: 12,
        commit: CrewCommit::new(format!("e421c7{}", "0".repeat(34))).unwrap(),
        log_hash: CrewHash::new(format!("sha256:{}", "0".repeat(64))).unwrap(),
        excerpt: excerpt.to_owned(),
        artifacts: Vec::new(),
        proves: CrewShortText::new("The recorded check ran.").unwrap(),
        does_not_prove: CrewShortText::new("Anything beyond that check.").unwrap(),
        page: None,
    };
    evidence.id = CrewObject::Evidence(evidence.clone())
        .computed_id()
        .unwrap();
    w.core
        .store
        .add_crew_object(&task.id, &CrewObject::Evidence(evidence.clone()))
        .unwrap();
    evidence.id.as_str().to_owned()
}

#[tokio::test]
async fn approval_and_verification_recorded_facts_are_candidates_metadata_only() {
    let f = fixture().await;
    let w = &f.w;
    let worker = f.worker.as_str();
    // Allowed approval: metadata + bounded preview; raw detail/target never read.
    let allowed = record_approval(w, worker, "Run keyboard fixture");
    w.core
        .store
        .decide_approval(&allowed.id, true, false, "person")
        .unwrap();
    // Denied approval carrying a secret summary is omitted and counted, never listed.
    let secret = record_approval(
        w,
        worker,
        "Use token ghp_qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq",
    );
    w.core
        .store
        .decide_approval(&secret.id, false, false, "person")
        .unwrap();
    // Pending prompt is not a durable decision fact and must not be offered.
    let pending = record_approval(w, worker, "Pending action NOT_RECORDED_FACT");
    assert_eq!(pending.state, ApprovalState::Pending);
    // A different thread's approval never leaks into the worker's candidates.
    let other = w.core.store.thread(&w.lead).unwrap();
    let lead_run = other.active_run.as_ref().map(|run| run.id.clone());
    let foreign = match lead_run {
        Some(run) => {
            let id = format!("appr-foreign-{}", crate::util::new_id());
            w.core
                .store
                .create_approval(NewApproval {
                    id: id.clone(),
                    run_id: run,
                    engine: "alpha".into(),
                    kind: ActionKind::Command,
                    target: "TARGET_CANARY".into(),
                    summary: "FOREIGN_APPROVAL_CANARY".into(),
                    detail: json!({}),
                    decision: PolicyDecision {
                        effect: PolicyEffect::Ask,
                        rule_id: None,
                        source: "default".into(),
                        reason: "test".into(),
                    },
                    via: None,
                })
                .unwrap();
            w.core
                .store
                .decide_approval(&id, true, false, "person")
                .unwrap();
            Some(id)
        }
        None => None,
    };
    // Verification evidence for the worker's own task: one normal pass, one secret excerpt to omit,
    // and one over-cap excerpt that stays listed as too_large and is never trimmed.
    let keyboard = record_evidence(
        w,
        worker,
        "keyboard",
        "npm test -- keyboard",
        CheckOutcome::Pass,
        "Keyboard tests passed.",
    );
    let secret_evidence = record_evidence(
        w,
        worker,
        "secret-check",
        "echo ghp_qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq",
        CheckOutcome::Pass,
        "token ghp_qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq",
    );
    let long_evidence = record_evidence(
        w,
        worker,
        "long-check",
        "npm run long-check",
        CheckOutcome::Fail,
        &"z".repeat(4_000),
    );
    compaction(w, worker, None);

    let list = candidates(w, worker);
    let kinds: Vec<&str> = list.candidates.iter().map(|c| c.kind.as_str()).collect();
    for kind in ["approval", "verification"] {
        assert!(kinds.contains(&kind), "missing {kind}: {kinds:?}");
    }
    // Allowed approval: labelled status/action, source, bounded preview, stable ref; no raw detail/target.
    let approval = list
        .candidates
        .iter()
        .find(|c| c.kind == "approval")
        .expect("approval candidate");
    assert!(approval.id.ends_with(&allowed.id), "{}", approval.id);
    assert_eq!(approval.source, "approval");
    assert_eq!(approval.reference, format!("approval:{}", allowed.id));
    assert_eq!(approval.label.as_deref(), Some("Allowed · Command"));
    assert!(approval.selectable);
    assert_eq!(approval.role, None);
    assert!(approval.at.is_some());
    let approval_preview = approval.preview.as_deref().unwrap();
    assert!(approval_preview.starts_with("Approval allowed by person at "));
    assert!(approval_preview.contains("Run keyboard fixture"));
    assert!(approval_preview.chars().count() <= 160);
    assert!(approval.bytes <= 4 * 1024);
    // Verification: check · outcome label, command · outcome · short commit preview, stable ref.
    let verification = list
        .candidates
        .iter()
        .find(|c| c.id.contains(&keyboard))
        .expect("verification candidate");
    assert_eq!(verification.kind, "verification");
    assert_eq!(verification.source, "verification");
    assert_eq!(verification.reference, format!("evidence:{keyboard}"));
    assert_eq!(verification.label.as_deref(), Some("keyboard · Pass"));
    let preview = verification.preview.as_deref().unwrap();
    assert!(
        preview.starts_with("npm test -- keyboard · Pass · e421c7"),
        "{preview}"
    );
    assert!(preview.contains("Check: keyboard"), "{preview}");
    assert!(preview.chars().count() <= 160, "{preview}");
    assert!(verification.selectable);
    assert!(verification.at.is_some());
    // Over-cap verification stays listed as too_large, never trimmed; secret evidence is omitted.
    let too_large = list
        .candidates
        .iter()
        .find(|c| c.id.contains(&long_evidence))
        .expect("the over-cap evidence is listed");
    assert!(!too_large.selectable);
    assert_eq!(too_large.reason.as_deref(), Some("too_large"));
    assert!(too_large.bytes > 4 * 1024);
    assert!(
        !list
            .candidates
            .iter()
            .any(|c| c.id.contains(&secret_evidence)),
        "secret evidence must not be listed"
    );
    assert_eq!(list.secret_omitted, 2, "secret approval + secret evidence");
    // No full text, secret, raw detail/target, pending or foreign row leaves the list.
    let text = serde_json::to_string(&list).unwrap();
    assert!(!text.contains("RAW_DETAIL_CANARY"));
    assert!(!text.contains("TARGET_CANARY"));
    assert!(!text.contains("ghp_"));
    assert!(!text.contains("NOT_RECORDED_FACT"));
    assert!(!text.contains("FOREIGN_APPROVAL_CANARY"));
    assert!(!text.contains("Keyboard tests passed."));
    assert!(!text.contains(&"z".repeat(100)));
    let _ = foreign;
}
