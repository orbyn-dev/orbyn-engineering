//! Device gate tests (H27): an agent device request always asks, and a
//! person's `thread` answer stores one grant for one device. Kept in a
//! `_tests.rs` file so the architecture guard's 1500-line source limit holds.

use std::sync::{Arc, Weak};
use std::time::Duration;

use orbyn_contracts::{
    ActionKind, AgentDeviceStatus, ApprovalState, CreatePolicyRule, PermissionMode, PolicyEffect,
    RunState,
};
use serde_json::json;

use super::tests::{fixture, next_pending};
use super::{
    ActionAsk, ActionReview, ApprovalGate, DeviceAsk, DeviceDecision, DeviceFacts,
    MAX_WAITING_APPROVALS, Review, RunScope, Verdict,
};

fn device_ask(device: &str) -> DeviceAsk {
    DeviceAsk {
        device_id: device.into(),
        agent: "alpha".into(),
    }
}

#[tokio::test]
async fn auto_and_full_access_still_ask_before_a_device_is_used() {
    for mode in [PermissionMode::Auto, PermissionMode::FullAccess] {
        let mut f = fixture();
        f.scope.mode = mode;
        // Even a rule written for the device kind must not answer this.
        f.store
            .add_rule(
                &CreatePolicyRule {
                    effect: PolicyEffect::Allow,
                    kind: ActionKind::Device,
                    pattern: "*".into(),
                    engine: None,
                    note: None,
                },
                "t",
            )
            .unwrap();
        let gate = Arc::new(ApprovalGate::new(f.store.clone(), Duration::from_secs(5)));
        let waiting = {
            let (gate, scope) = (gate.clone(), f.scope.clone());
            tokio::spawn(async move { gate.request_device(&scope, device_ask("sim-1")).await })
        };
        let approval = next_pending(&f.store, &f.scope.thread_id).await;
        assert_eq!(approval.kind, ActionKind::Device);
        assert_eq!(approval.state, ApprovalState::Pending);
        assert!(
            !waiting.is_finished(),
            "{mode:?} allowed a device without a person"
        );
        gate.decide_device(&approval.id, DeviceDecision::Once, None, "person")
            .unwrap();
        assert_eq!(waiting.await.unwrap(), Verdict::Allow);
    }
}

#[tokio::test]
async fn a_once_answer_leaves_the_approval_row_and_no_grant() {
    let f = fixture();
    let gate = Arc::new(ApprovalGate::new(f.store.clone(), Duration::from_secs(5)));
    let waiting = {
        let (gate, scope) = (gate.clone(), f.scope.clone());
        tokio::spawn(async move { gate.request_device(&scope, device_ask("sim-1")).await })
    };
    let approval = next_pending(&f.store, &f.scope.thread_id).await;
    gate.decide_device(&approval.id, DeviceDecision::Once, None, "person")
        .unwrap();
    assert_eq!(waiting.await.unwrap(), Verdict::Allow);
    assert_eq!(
        f.store.approval(&approval.id).unwrap().state,
        ApprovalState::Allowed
    );
    assert!(
        f.store
            .device_grant(&f.scope.thread_id, "sim-1")
            .unwrap()
            .is_none()
    );
    let audit = f.store.list_audit(Some(&f.scope.thread_id), 20).unwrap();
    assert!(audit.iter().any(|row| row.action == "device.agent.request"));
    assert!(audit.iter().any(|row| row.action == "device.agent.grant"));
}

#[tokio::test]
async fn a_thread_answer_stores_one_grant_for_that_device_only() {
    let f = fixture();
    let gate = Arc::new(ApprovalGate::new(f.store.clone(), Duration::from_secs(5)));
    let waiting = {
        let (gate, scope) = (gate.clone(), f.scope.clone());
        tokio::spawn(async move { gate.request_device(&scope, device_ask("sim-1")).await })
    };
    let approval = next_pending(&f.store, &f.scope.thread_id).await;
    gate.decide_device(&approval.id, DeviceDecision::Thread, None, "person")
        .unwrap();
    assert_eq!(waiting.await.unwrap(), Verdict::Allow);
    let grant = f
        .store
        .device_grant(&f.scope.thread_id, "sim-1")
        .unwrap()
        .expect("the thread grant exists");
    assert_eq!(grant.agent, "alpha");
    assert!(
        f.store
            .device_grant(&f.scope.thread_id, "sim-2")
            .unwrap()
            .is_none(),
        "a grant never covers another device"
    );
    // The grant answers later requests for the same device without a person or a row.
    let pending_before = f
        .store
        .pending_for_thread(&f.scope.thread_id)
        .unwrap()
        .len();
    assert_eq!(
        gate.request_device(&f.scope, device_ask("sim-1")).await,
        Verdict::Allow
    );
    assert_eq!(
        f.store
            .pending_for_thread(&f.scope.thread_id)
            .unwrap()
            .len(),
        pending_before
    );
    // Another device still asks.
    let other_waiting = {
        let (gate, scope) = (gate.clone(), f.scope.clone());
        tokio::spawn(async move { gate.request_device(&scope, device_ask("sim-2")).await })
    };
    let other = next_pending(&f.store, &f.scope.thread_id).await;
    assert_eq!(other.detail["device"], json!("sim-2"));
    gate.decide_device(&other.id, DeviceDecision::Deny, None, "person")
        .unwrap();
    assert!(!other_waiting.await.unwrap().is_allowed());
    let audit = f.store.list_audit(Some(&f.scope.thread_id), 20).unwrap();
    assert_eq!(
        audit
            .iter()
            .filter(|row| row.action == "device.agent.grant")
            .count(),
        1
    );
}

#[tokio::test]
async fn a_denied_device_request_keeps_the_reply_for_the_agent() {
    let f = fixture();
    let gate = Arc::new(ApprovalGate::new(f.store.clone(), Duration::from_secs(5)));
    let waiting = {
        let (gate, scope) = (gate.clone(), f.scope.clone());
        tokio::spawn(async move { gate.request_device(&scope, device_ask("sim-1")).await })
    };
    let approval = next_pending(&f.store, &f.scope.thread_id).await;
    gate.decide_device(
        &approval.id,
        DeviceDecision::Deny,
        Some("Not on my watch.".into()),
        "person",
    )
    .unwrap();
    assert_eq!(
        waiting.await.unwrap(),
        Verdict::Deny("Not on my watch.".into())
    );
    assert_eq!(
        f.store.approval(&approval.id).unwrap().state,
        ApprovalState::Denied
    );
    assert!(
        f.store
            .device_grant(&f.scope.thread_id, "sim-1")
            .unwrap()
            .is_none()
    );
    let audit = f.store.list_audit(Some(&f.scope.thread_id), 20).unwrap();
    let denied = audit
        .iter()
        .find(|row| row.action == "device.agent.deny")
        .expect("the deny audit row");
    assert_eq!(denied.decision, Some(PolicyEffect::Deny));
    assert!(!denied.detail.to_string().contains("Not on my watch."));
}

#[tokio::test]
async fn a_second_denial_of_a_decided_request_keeps_the_first_words() {
    let f = fixture();
    let gate = Arc::new(ApprovalGate::new(f.store.clone(), Duration::from_secs(5)));
    let waiting = {
        let (gate, scope) = (gate.clone(), f.scope.clone());
        tokio::spawn(async move { gate.request_device(&scope, device_ask("sim-1")).await })
    };
    let approval = next_pending(&f.store, &f.scope.thread_id).await;
    gate.decide_device(
        &approval.id,
        DeviceDecision::Deny,
        Some("First words.".into()),
        "person",
    )
    .unwrap();
    // The waiter is gone, so the words stay for a shim poll to take.
    let _ = waiting.await.unwrap();
    gate.decide_device(
        &approval.id,
        DeviceDecision::Deny,
        Some("Second words.".into()),
        "person",
    )
    .unwrap_err();
    assert_eq!(
        gate.take_device_reply(&approval.id),
        None,
        "the waiter already took the first words and the refused answer left none"
    );
}

#[tokio::test]
async fn a_run_cannot_heap_up_device_approvals_past_the_cap() {
    let f = fixture();
    let gate = Arc::new(ApprovalGate::new(f.store.clone(), Duration::from_secs(30)));
    let mut waiting = Vec::new();
    for _ in 0..MAX_WAITING_APPROVALS {
        let (gate, scope) = (gate.clone(), f.scope.clone());
        waiting.push(tokio::spawn(async move {
            gate.request_device(&scope, device_ask("sim-1")).await
        }));
    }
    for _ in 0..500 {
        if f.store
            .pending_for_thread(&f.scope.thread_id)
            .unwrap()
            .len()
            == MAX_WAITING_APPROVALS
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    assert_eq!(
        f.store
            .pending_for_thread(&f.scope.thread_id)
            .unwrap()
            .len(),
        MAX_WAITING_APPROVALS,
        "the cap is reached"
    );
    let refused = gate.request_device(&f.scope, device_ask("sim-1")).await;
    assert!(
        matches!(&refused, Verdict::Deny(why) if why.contains("Too many approvals")),
        "{refused:?}"
    );
    assert_eq!(
        f.store
            .pending_for_thread(&f.scope.thread_id)
            .unwrap()
            .len(),
        MAX_WAITING_APPROVALS,
        "the refused request writes no row"
    );
    for task in waiting {
        task.abort();
        let _ = task.await;
    }
}

#[tokio::test]
async fn a_dropped_device_waiter_expires_its_approval() {
    let f = fixture();
    let gate = Arc::new(ApprovalGate::new(f.store.clone(), Duration::from_secs(5)));
    let waiting = {
        let (gate, scope) = (gate.clone(), f.scope.clone());
        tokio::spawn(async move { gate.request_device(&scope, device_ask("sim-1")).await })
    };
    let approval = next_pending(&f.store, &f.scope.thread_id).await;
    waiting.abort();
    let _ = waiting.await;
    assert_eq!(
        f.store.approval(&approval.id).unwrap().state,
        ApprovalState::Expired
    );
    assert!(
        f.store
            .device_grant(&f.scope.thread_id, "sim-1")
            .unwrap()
            .is_none()
    );
    assert_eq!(
        f.store.run(&f.scope.run_id).unwrap().state,
        RunState::Running
    );
}

/// A review that answers as the lead does under Autopilot Full.
struct LeadReview;

#[async_trait::async_trait]
impl ActionReview for LeadReview {
    async fn review(&self, _scope: &RunScope, _ask: &ActionAsk) -> Review {
        Review::Approved
    }
}

#[tokio::test]
async fn the_lead_path_is_the_only_non_person_answerer_and_says_by_lead() {
    let f = fixture();
    let gate = Arc::new(ApprovalGate::new(f.store.clone(), Duration::from_secs(5)));
    gate.bind_review(Arc::new(LeadReview));
    let facts = DeviceFacts {
        platform: "android".into(),
        name: "Pixel_8".into(),
    };
    assert_eq!(
        gate.request_device_with(&f.scope, device_ask("sim-1"), Some(&facts))
            .await,
        Verdict::Allow
    );
    let grant = f
        .store
        .device_grant(&f.scope.thread_id, "sim-1")
        .unwrap()
        .expect("the lead answer stores its thread grant");
    assert_eq!(grant.platform.as_deref(), Some("android"));
    assert_eq!(grant.name.as_deref(), Some("Pixel_8"));
    assert_eq!(grant.by.as_deref(), Some("lead"));
    let audit = f.store.list_audit(Some(&f.scope.thread_id), 20).unwrap();
    let grant_row = audit
        .iter()
        .find(|row| row.action == "device.agent.grant")
        .expect("the lead's grant audit row");
    assert_eq!(grant_row.detail["by"], "lead");
    assert_eq!(grant_row.actor, "lead");
}

#[tokio::test]
async fn reusing_a_lead_grant_keeps_it_attributed_to_the_lead() {
    let f = fixture();
    let gate = Arc::new(ApprovalGate::new(f.store.clone(), Duration::from_secs(5)));
    gate.bind_review(Arc::new(LeadReview));
    let facts = DeviceFacts {
        platform: "android".into(),
        name: "Pixel_8".into(),
    };
    let ask = device_ask("sim-1");
    let first = gate
        .open_device_request(&f.scope, &ask, Some(&facts), false)
        .await
        .unwrap();
    assert_eq!(first.status, AgentDeviceStatus::Thread);
    let before = f
        .store
        .device_grant(&f.scope.thread_id, "sim-1")
        .unwrap()
        .expect("the lead stored its grant");
    assert_eq!(before.by.as_deref(), Some("lead"));

    let second = gate
        .open_device_request(&f.scope, &ask, Some(&facts), true)
        .await
        .unwrap();
    assert_eq!(second.status, AgentDeviceStatus::Thread);
    assert_ne!(first.id, second.id);
    let after = f
        .store
        .device_grant(&f.scope.thread_id, "sim-1")
        .unwrap()
        .unwrap();
    assert_eq!(after, before, "the reuse left the grant as it was");
    let latest = f
        .store
        .latest_device_grant(Some(&f.scope.project_id))
        .unwrap()
        .unwrap();
    assert_eq!(latest.by.as_deref(), Some("lead"));
    let reused = f.store.approval(&second.id).unwrap();
    assert_eq!(reused.state, ApprovalState::Allowed);
    assert_eq!(reused.detail["answer"], "thread");
}

#[tokio::test]
async fn opening_a_pending_device_request_does_not_cycle_the_gate_or_store() {
    let dir = crate::testing::TempDir::new();
    let store = Arc::new(crate::store::Store::open(&dir.path().join("db"), "e").unwrap());
    let project = store
        .add_project(crate::store::NewProject {
            path: "/r",
            name: "r",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    store.trust_project(&project.id, "t").unwrap();
    let thread = store
        .create_thread(crate::store::NewThread {
            project_id: project.id,
            title: "t".into(),
            engine: "fake".into(),
            model: None,
            cwd: "/r".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let run = store
        .admit_run(crate::store::Admission {
            thread_id: &thread.id,
            prompt: "p",
            actor: "t",
        })
        .unwrap();
    store.mark_starting(&run.id).unwrap();
    store.mark_running(&run.id).unwrap();
    let scope = RunScope {
        run_id: run.id,
        thread_id: thread.id,
        project_id: thread.project_id,
        engine: "fake".into(),
        family: "fake".into(),
        write_scope: None,
        mode: PermissionMode::Supervised,
    };

    let gate = Arc::new(ApprovalGate::new(store.clone(), Duration::from_secs(60)));
    let weak_store = Arc::downgrade(&store);
    let weak_gate = Arc::downgrade(&gate);

    let opened = gate
        .open_device_request(&scope, &device_ask("sim-1"), None, false)
        .await
        .unwrap();
    assert_eq!(opened.status, AgentDeviceStatus::Waiting);

    drop(store);
    drop(gate);
    assert_eq!(Weak::strong_count(&weak_gate), 0);
    assert_eq!(Weak::strong_count(&weak_store), 0);
}
