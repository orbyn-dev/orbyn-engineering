//! Autopilot lease-scope enforcement at the approval gate.

use orbyn_contracts::{ActionKind, CrewPathPattern, ErrorCode, LeaseMode, PolicyEffect};

use super::approvals::one_event_body;
use super::support::{ask, events, kinds, request, running, scope, words};
use crate::governance::approvals::Verdict;

/// The scope a real run sends: the run's write scope lets a path through before the lease reads it.
fn production(
    w: &crate::crew::tests::support::harness::World,
    id: &str,
) -> crate::governance::approvals::RunScope {
    crate::governance::approvals::RunScope {
        write_scope: Some(crate::governance::approvals::WriteScope {
            checkout: w.repo.clone(),
            engine_cwd: w.repo.clone(),
            excluded: Vec::new(),
            data_dir: None,
        }),
        ..scope(w, id)
    }
}

const OUTSIDE_THE_LEASE: &str = "outside the files the brief asked for";

/// H10 at the boundary: a worker's file-change tool outside its lease is refused by the gate
/// with the lease's own words, before the write, not only later by the verifier's `file_scope`.
#[tokio::test]
async fn a_workers_write_outside_its_lease_is_refused_at_the_gate() {
    let (w, id) = running().await;
    let inside = w
        .core
        .gate
        .request(
            &scope(&w, &id),
            ask(ActionKind::FileChange, "src/new.txt", &["src/new.txt"]),
        )
        .await;
    assert_eq!(
        inside,
        Verdict::Allow,
        "a write inside the lease still goes"
    );
    let stray = w
        .core
        .gate
        .request(
            &scope(&w, &id),
            ask(ActionKind::FileChange, "docs/stray.md", &["docs/stray.md"]),
        )
        .await;
    assert!(
        words(&stray).contains(OUTSIDE_THE_LEASE),
        "{}",
        words(&stray)
    );
    // The key's protected paths keep their stronger refusal, and one refused write does not stop
    // the task: it is the write that is refused, not the run.
    let protected = request(&w, &id, ActionKind::FileChange, "tests/check.rs").await;
    assert!(words(&protected).contains("N7"), "{}", words(&protected));
    assert_eq!(w.task(&id).state, "running");
}

/// As a real run sends it: an absolute path inside the checkout, past the run's write scope.
#[tokio::test]
async fn an_absolute_write_outside_the_lease_is_refused_with_the_run_write_scope() {
    let (w, id) = running().await;
    let absolute = w
        .repo
        .join("docs/absolute.md")
        .to_string_lossy()
        .into_owned();
    for scope in [scope(&w, &id), production(&w, &id)] {
        let refused = w
            .core
            .gate
            .request(&scope, ask(ActionKind::FileChange, &absolute, &[&absolute]))
            .await;
        assert!(
            words(&refused).contains(OUTSIDE_THE_LEASE),
            "{}",
            words(&refused)
        );
    }
}

/// One path of several outside the lease refuses the whole change, and `..` does not hide it.
#[tokio::test]
async fn a_change_naming_several_paths_or_a_traversal_is_read_path_by_path() {
    let (w, id) = running().await;
    let many = w
        .core
        .gate
        .request(
            &scope(&w, &id),
            ask(
                ActionKind::FileChange,
                "src/a.txt",
                &["src/a.txt", "src/b.txt", "docs/c.md"],
            ),
        )
        .await;
    assert!(words(&many).contains("docs/c.md"), "{}", words(&many));
    assert!(words(&many).contains(OUTSIDE_THE_LEASE), "{}", words(&many));
    let all_inside = w
        .core
        .gate
        .request(
            &scope(&w, &id),
            ask(
                ActionKind::FileChange,
                "src/a.txt",
                &["src/a.txt", "src/b.txt"],
            ),
        )
        .await;
    assert_eq!(all_inside, Verdict::Allow);
    // `src/..` lands on `docs/`, which the lease does not hold.
    let sideways = w
        .core
        .gate
        .request(
            &scope(&w, &id),
            ask(
                ActionKind::FileChange,
                "src/../docs/x.md",
                &["src/../docs/x.md"],
            ),
        )
        .await;
    assert!(
        words(&sideways).contains(OUTSIDE_THE_LEASE),
        "{}",
        words(&sideways)
    );
    // A `..` past the checkout is not the lease's to read: the run's write scope refuses it.
    let escaped = w
        .core
        .gate
        .request(
            &production(&w, &id),
            ask(
                ActionKind::FileChange,
                "src/../../escape.txt",
                &["src/../../escape.txt"],
            ),
        )
        .await;
    assert!(matches!(escaped, Verdict::Deny(_)), "{}", words(&escaped));
}

/// A refused write is a recorded denial that counts toward the trip wires.
#[tokio::test]
async fn lease_refusals_are_recorded_and_count_toward_the_trip_wires() {
    let (w, id) = running().await;
    for n in 0..2 {
        let target = format!("docs/stray{n}.md");
        let refused = w
            .core
            .gate
            .request(
                &scope(&w, &id),
                ask(ActionKind::FileChange, &target, &[&target]),
            )
            .await;
        assert!(
            words(&refused).contains(OUTSIDE_THE_LEASE),
            "{}",
            words(&refused)
        );
        assert_eq!(w.task(&id).state, "running");
    }
    let denied = events(&w, &id, "denied");
    assert_eq!(denied.len(), 2);
    assert!(denied.iter().all(|e| e.body["decided_by"] == "lease"));
    let third = w
        .core
        .gate
        .request(
            &scope(&w, &id),
            ask(
                ActionKind::FileChange,
                "docs/stray2.md",
                &["docs/stray2.md"],
            ),
        )
        .await;
    assert!(
        words(&third).contains("too many denials"),
        "{}",
        words(&third)
    );
    assert_eq!(w.task(&id).stop_reason.as_deref(), Some("too_many_denials"));
}

/// The check never fails open: a task it cannot read is a refusal.
#[tokio::test]
async fn a_lease_check_that_cannot_read_the_task_refuses() {
    let (w, _id) = running().await;
    let refused = w.core.crew_refuse_lease_write(
        "no-such-task",
        "alpha",
        &w.repo,
        &w.repo,
        &ask(ActionKind::FileChange, "src/new.txt", &["src/new.txt"]),
    );
    assert!(refused.is_some(), "a failed read let the write through");
}

/// #439, before the report: a worker's write to a protected path is refused at the gate, before the
/// write and before its report, so it never reaches the store or the ledger as an accepted change.
/// The refusal is recorded as a denial like any other, so it counts toward the trip wires, and the
/// worker's turn goes on until they stop the task.
#[tokio::test]
async fn a_protected_path_write_is_refused_at_the_gate_before_the_report() {
    let (w, id) = running().await;
    let worker = w.worker(&id);
    // The brief reaches the worker when its first turn starts; wait for it, so the count below is
    // about the refusal and not about a start still in flight.
    w.until("the worker is sent its brief", |w| {
        !w.sent_to(&worker).is_empty()
    })
    .await;
    let member = w.core.store.crew_run(&id).unwrap().unwrap().member;
    let patterns = w
        .core
        .store
        .crew_answer_key(&id)
        .unwrap()
        .unwrap()
        .protected_paths;
    let protected = "tests/check.rs";
    let started = w
        .core
        .store
        .crew_run(&id)
        .unwrap()
        .unwrap()
        .protected
        .expect("the task's start recorded the protected files");
    // The request under test writes nothing: the checkout holds exactly what the task started with,
    // so no protected change can reach the verifier after a report.
    let unchanged = || {
        serde_json::to_string(&crate::crew::protect::snapshot(&w.repo, &patterns)).unwrap()
            == started
    };
    assert!(unchanged(), "the checkout differed from the start already");

    // The lease reads the protected path first too (H11 before the brief's files, H10). The gate
    // never gets that far: its always-denied list refuses a protected path even earlier.
    let pattern = CrewPathPattern::new(protected).expect("a path pattern");
    assert_eq!(
        w.core
            .crew_check_lease(&id, &member, &pattern, LeaseMode::Write)
            .unwrap_err()
            .code,
        ErrorCode::ProtectedPathConflict,
        "the lease read the brief's files before the protected path"
    );
    let refused = w
        .core
        .gate
        .request(
            &scope(&w, &id),
            ask(ActionKind::FileChange, protected, &[protected]),
        )
        .await;
    assert!(matches!(refused, Verdict::Deny(_)), "{}", words(&refused));
    assert!(
        words(&refused).contains("N7"),
        "the protected-path rule did not refuse first: {}",
        words(&refused)
    );
    assert!(
        !words(&refused).contains(OUTSIDE_THE_LEASE),
        "the lease's refusal was reached before the protected-path rule: {}",
        words(&refused)
    );

    // Nothing was written, and the store and the ledger hold the refusal, never an accepted change.
    assert!(
        !w.repo.join(protected).exists(),
        "the refused write reached the checkout"
    );
    assert!(unchanged(), "a protected file changed before the report");
    assert!(
        events(&w, &id, "allowed").is_empty(),
        "the refused write was recorded as allowed"
    );
    assert_eq!(kinds(&w, &id), ["denied"]);
    let row = one_event_body(&w, &id, "denied");
    assert_eq!(row["action"]["kind"], "file_change");
    assert_eq!(row["action"]["target"], protected);
    assert_eq!(row["decided_by"], "hard_rule");
    assert_eq!(row["rule"], "N7");
    let audit = w.core.store.list_audit(Some(worker.as_str()), 20).unwrap();
    assert!(
        audit
            .iter()
            .any(|event| event.action == "action.deny" && event.target == protected),
        "the store did not record the refusal"
    );
    assert!(
        !audit
            .iter()
            .any(|event| event.action == "action.allow" && event.target == protected),
        "the store recorded the write as accepted"
    );

    // The refusal came before the report: no attempt, no check and no report was stored yet.
    assert!(
        w.core.store.crew_reports(&id).unwrap().is_empty(),
        "a report was stored before the write was refused"
    );
    assert!(
        w.core.store.crew_results(&id).unwrap().is_empty(),
        "an attempt was stored before the report"
    );
    assert!(
        w.core.store.crew_evidence(&id).unwrap().is_empty(),
        "a check ran before the report"
    );
    // One refusal leaves the worker's turn and its lease as they were: nothing stopped.
    assert_eq!(w.task(&id).state, "running");
    assert_eq!(w.task(&id).stop_reason, None);
    assert_eq!(
        w.sent_to(&worker).len(),
        1,
        "the refusal ended the turn or queued a retry"
    );
    assert!(
        w.core
            .crew_check_lease(
                &id,
                &member,
                &CrewPathPattern::new("src/new.txt").unwrap(),
                LeaseMode::Write
            )
            .is_ok(),
        "one refusal ended the worker's lease"
    );

    // The same refusal on the run's real write scope, where the gate sees an absolute path, and
    // then the third in a row: as any denial, they count toward the trip wires.
    let second = w
        .core
        .gate
        .request(
            &production(&w, &id),
            ask(ActionKind::FileChange, protected, &[protected]),
        )
        .await;
    assert!(
        words(&second).contains("N7"),
        "the protected-path rule did not refuse on the run's write scope: {}",
        words(&second)
    );
    assert_eq!(w.task(&id).state, "running");
    let third = w
        .core
        .gate
        .request(
            &scope(&w, &id),
            ask(
                ActionKind::FileChange,
                "tests/check2.rs",
                &["tests/check2.rs"],
            ),
        )
        .await;
    assert!(
        words(&third).contains("too many denials"),
        "{}",
        words(&third)
    );
    assert_eq!(w.task(&id).state, "stopped");
    assert_eq!(w.task(&id).stop_reason.as_deref(), Some("too_many_denials"));
    let tripwire = one_event_body(&w, &id, "tripwire");
    assert_eq!(tripwire["wire"], "denials");
    assert_eq!(tripwire["in_a_row"], 3);
    let denied = events(&w, &id, "denied");
    assert_eq!(denied.len(), 3);
    for event in &denied {
        assert_eq!(event.body["decided_by"], "hard_rule");
        assert_eq!(event.body["rule"], "N7");
    }
    assert!(
        events(&w, &id, "allowed").is_empty(),
        "a refused protected write was accepted"
    );
    assert!(unchanged(), "a refused write reached the checkout");
}

/// A gate with only the lease check bound, as a service that started without Autopilot's review
/// (Crew Preview off at start-up): the lease is then the one thing that can refuse a crew write.
fn gate_with_lease_only(
    w: &crate::crew::tests::support::harness::World,
) -> crate::governance::approvals::ApprovalGate {
    use crate::governance::approvals::{ActionLease, ApprovalGate};
    let gate = ApprovalGate::new(w.core.store.clone(), std::time::Duration::from_secs(60));
    let lease: std::sync::Arc<dyn ActionLease> =
        std::sync::Arc::new(crate::crew::LeaseGuard(std::sync::Arc::downgrade(&w.core)));
    gate.bind_lease(lease);
    gate
}

/// #439: the lease is enforced whether or not Autopilot's review was bound. The read a write
/// outside the lease gets is the lease's own, and the store names the gate's lease check as the
/// refusal rather than a chain a person could argue with.
#[tokio::test]
async fn a_write_outside_the_lease_is_refused_when_no_autopilot_review_is_bound() {
    let (w, id) = running().await;
    let gate = gate_with_lease_only(&w);
    let mut accepting = scope(&w, &id);
    // The thread takes file changes, so only the lease can refuse the second write.
    accepting.mode = orbyn_contracts::PermissionMode::FullAccess;
    let inside = gate
        .request(
            &accepting,
            ask(ActionKind::FileChange, "src/new.txt", &["src/new.txt"]),
        )
        .await;
    assert_eq!(
        inside,
        Verdict::Allow,
        "a write inside the lease still goes"
    );
    let stray = gate
        .request(
            &accepting,
            ask(ActionKind::FileChange, "docs/stray.md", &["docs/stray.md"]),
        )
        .await;
    assert!(
        words(&stray).contains(OUTSIDE_THE_LEASE),
        "{}",
        words(&stray)
    );
    let audit = w.core.store.list_audit(Some(&w.worker(&id)), 20).unwrap();
    assert!(
        audit.iter().any(|row| row.action == "action.deny"
            && row.target == "docs/stray.md"
            && row.source == "crew_lease"),
        "the refusal is not the gate's own lease check: {audit:?}"
    );
    assert!(
        !audit
            .iter()
            .any(|row| row.action == "action.allow" && row.target == "docs/stray.md"),
        "the refused write was recorded as accepted"
    );
}

/// H10, before the write: the lease's refusal is the gate's verdict, so the file still holds its old
/// bytes and the store holds no report, attempt or check. A check made after the write would not be
/// enforcement, however red it turned.
#[tokio::test]
async fn the_lease_refusal_lands_before_anything_is_written() {
    let (w, id) = running().await;
    let target = w.repo.join("docs/accepted.md");
    std::fs::create_dir_all(target.parent().expect("a parent")).unwrap();
    std::fs::write(&target, "the old bytes").unwrap();
    let refused = w
        .core
        .gate
        .request(
            &scope(&w, &id),
            ask(
                ActionKind::FileChange,
                "docs/accepted.md",
                &["docs/accepted.md"],
            ),
        )
        .await;
    assert!(
        words(&refused).contains(OUTSIDE_THE_LEASE),
        "{}",
        words(&refused)
    );
    assert_eq!(
        std::fs::read_to_string(&target).unwrap(),
        "the old bytes",
        "the refused write changed the file, so the check came after it"
    );
    assert!(
        w.core.store.crew_reports(&id).unwrap().is_empty(),
        "a report was stored before the write was refused"
    );
    assert!(
        w.core.store.crew_results(&id).unwrap().is_empty(),
        "an attempt was stored before the report"
    );
    assert_eq!(w.task(&id).state, "running");
}

/// A worker holding no live lease at all is refused: a lease that is gone is not a wider one.
#[tokio::test]
async fn a_write_with_no_lease_held_is_refused_at_the_gate() {
    let (w, id) = running().await;
    w.core
        .release_crew_leases(&id)
        .expect("the task's leases are released");
    let refused = w
        .core
        .gate
        .request(
            &scope(&w, &id),
            ask(ActionKind::FileChange, "src/new.txt", &["src/new.txt"]),
        )
        .await;
    assert!(
        words(&refused).contains("no lease is held"),
        "{}",
        words(&refused)
    );
    assert!(!w.repo.join("src/new.txt").exists(), "the write landed");
}

/// A lapsed lease is read on use and refuses the write: the gate never falls back to the brief.
#[tokio::test]
async fn a_lapsed_lease_refuses_the_write_at_the_gate() {
    let (w, id) = running().await;
    let live = w
        .core
        .store
        .crew_leases(&id)
        .unwrap()
        .into_iter()
        .find(|lease| lease.mode == LeaseMode::Write)
        .expect("the brief's write lease");
    let mut lapsed = live;
    lapsed.expires_at = crate::crew::leases::utc_seconds(crate::util::unix_now() - 60).unwrap();
    lapsed.id = orbyn_contracts::CrewObject::Lease(lapsed.clone())
        .computed_id()
        .unwrap();
    w.core
        .store
        .add_crew_object(&id, &orbyn_contracts::CrewObject::Lease(lapsed))
        .unwrap();
    let refused = w
        .core
        .gate
        .request(
            &scope(&w, &id),
            ask(ActionKind::FileChange, "src/new.txt", &["src/new.txt"]),
        )
        .await;
    assert!(
        words(&refused).contains("the lease ran out"),
        "{}",
        words(&refused)
    );
    assert!(!w.repo.join("src/new.txt").exists(), "the write landed");
}

/// A person's wait outlasts the lease that was valid when their request was raised: the allow they gave is
/// asked of the lease again once it is answered, so a lease that ran out during the wait refuses the write.
/// The refusal is this request's outcome and is recorded like the one asked before the wait, while the
/// person's own allow stays their decision in the approval row.
#[tokio::test]
async fn an_allow_whose_lease_lapsed_while_the_person_waited_is_refused_after_the_wait() {
    let (w, id) = running().await;
    // Only the lease is bound, as in a service that started with Crew Preview off: no chain answers, so the
    // person is asked and the lease is the only thing that can refuse the write.
    let gate = std::sync::Arc::new(gate_with_lease_only(&w));
    let target = "src/new.txt";
    let mut asking = scope(&w, &id);
    // The worker's own run, so the approval the person answers can be stored.
    asking.run_id = w
        .core
        .store
        .thread(&w.worker(&id))
        .expect("the worker's thread")
        .active_run
        .expect("the worker is running")
        .id;
    let waiting = {
        let (gate, asking) = (gate.clone(), asking.clone());
        tokio::spawn(async move {
            gate.request(&asking, ask(ActionKind::FileChange, target, &[target]))
                .await
        })
    };
    // The request waits on a person, which it only reaches after the lease passed the check before the
    // wait: a refusal there returned before any row was written.
    w.until("the write waits for a person", |w| {
        !w.core
            .store
            .list_approvals(Some(orbyn_contracts::ApprovalState::Pending))
            .unwrap()
            .is_empty()
    })
    .await;
    let approval = w
        .core
        .store
        .list_approvals(Some(orbyn_contracts::ApprovalState::Pending))
        .unwrap()
        .remove(0);
    // The lease runs out while the person is deciding. Its `expires_at` is read on use, as everywhere else
    // in the lease code, so the lapse is a stamp in the past rather than a clock advanced under the test.
    let live = w
        .core
        .store
        .crew_leases(&id)
        .unwrap()
        .into_iter()
        .find(|lease| lease.mode == LeaseMode::Write)
        .expect("the brief's write lease");
    let mut lapsed = live;
    lapsed.expires_at = crate::crew::leases::utc_seconds(crate::util::unix_now() - 60).unwrap();
    lapsed.id = orbyn_contracts::CrewObject::Lease(lapsed.clone())
        .computed_id()
        .unwrap();
    w.core
        .store
        .add_crew_object(&id, &orbyn_contracts::CrewObject::Lease(lapsed))
        .unwrap();
    gate.decide(&approval.id, true, false, "person").unwrap();
    let refused = waiting.await.unwrap();
    assert!(
        words(&refused).contains("the lease ran out"),
        "the allow stood on a lease that had lapsed during the wait: {}",
        words(&refused)
    );
    assert!(
        !w.repo.join(target).exists(),
        "the write landed on a verdict the lease no longer stood behind"
    );
    assert_eq!(
        w.core.store.approval(&approval.id).unwrap().state,
        orbyn_contracts::ApprovalState::Allowed,
        "the person's allow is their own decision and stays in the row"
    );
    let audit = w.core.store.list_audit(Some(&w.worker(&id)), 20).unwrap();
    let refusals: Vec<_> = audit
        .iter()
        .filter(|row| {
            row.action == "action.deny" && row.source == "crew_lease" && row.target == target
        })
        .collect();
    assert_eq!(
        refusals.len(),
        1,
        "the refusal made after the wait is not recorded as this request's outcome: {audit:?}"
    );
    assert_eq!(refusals[0].decision, Some(PolicyEffect::Deny));
    assert_eq!(
        refusals[0].detail,
        serde_json::json!({ "kind": ActionKind::FileChange })
    );
    assert!(
        !audit
            .iter()
            .any(|row| row.action == "action.allow" && row.target == target),
        "the write refused after the wait was recorded as accepted: {audit:?}"
    );
}

/// Neither check passes when it cannot be made: a lease guard with no core to read and Autopilot's
/// own review with no core both deny, so a dropped core is never a way through the gate.
#[tokio::test]
async fn a_lease_check_that_cannot_read_its_core_refuses() {
    use crate::governance::approvals::{ActionLease, ActionReview, ApprovalGate};
    let (w, id) = running().await;
    let mut accepting = scope(&w, &id);
    accepting.mode = orbyn_contracts::PermissionMode::FullAccess;

    let leased = ApprovalGate::new(w.core.store.clone(), std::time::Duration::from_secs(60));
    let guard: std::sync::Arc<dyn ActionLease> =
        std::sync::Arc::new(crate::crew::LeaseGuard(std::sync::Weak::new()));
    leased.bind_lease(guard);
    let refused = leased
        .request(
            &accepting,
            ask(ActionKind::FileChange, "src/new.txt", &["src/new.txt"]),
        )
        .await;
    assert!(
        words(&refused).contains("could not check"),
        "{}",
        words(&refused)
    );

    let reviewed = ApprovalGate::new(w.core.store.clone(), std::time::Duration::from_secs(60));
    let review: std::sync::Arc<dyn ActionReview> =
        std::sync::Arc::new(crate::crew::GateReview(std::sync::Weak::new()));
    reviewed.bind_review(review);
    let refused = reviewed
        .request(
            &accepting,
            ask(ActionKind::FileChange, "src/new.txt", &["src/new.txt"]),
        )
        .await;
    assert!(
        words(&refused).contains("could not check"),
        "{}",
        words(&refused)
    );
    assert!(!w.repo.join("src/new.txt").exists(), "the write landed");
}
