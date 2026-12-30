use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use orbyn_harness::{ToolOutcome, ToolProposal};
use serde_json::Value;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::ORBYN_HARNESS_ENGINE_ID;
use super::coding::{CodingModePolicy, PriorReconciliation};
use super::coding_tests::sample_spec as spec;
use super::crew::{
    CrewDelegationHost, CrewExecutorSource, CrewModePolicy, DELEGATE_CREW_TOOL_NAME,
    analyze_delegation_decision, default_crew_delegation_policy, is_delegated_child,
};
use crate::agents::driver::harness::crew_delegation::{
    CrewJobContext, CrewJobOutcome, CrewJobProposal, CrewWorkerExecutor,
};
use crate::agents::driver::harness::verify_cmd::{
    ApprovedVerificationProfile, HostConfinementCapability,
};
use crate::store::{Admission, NewProject, NewThread, Store};
use crate::testing::TempDir;

fn pj(s: &str) -> Value {
    serde_json::from_str(s).expect("json")
}

fn prop(id: &str, paths: &[&str], deps: &[&str], is_trivial: bool) -> CrewJobProposal {
    CrewJobProposal {
        task_id: id.into(),
        owner_preset: "builder".into(),
        branch: format!("crew/{id}"),
        allowed_write_paths: paths.iter().map(|s| (*s).into()).collect(),
        depends_on: deps.iter().map(|s| (*s).into()).collect(),
        expected_revisions: BTreeMap::new(),
        estimated_cost_usd: 0.25,
        is_trivial,
        depth: 0,
    }
}

struct MockExec(Arc<AtomicUsize>);

#[async_trait]
impl CrewWorkerExecutor for MockExec {
    async fn execute(&self, ctx: CrewJobContext) -> CrewJobOutcome {
        self.0.fetch_add(1, Ordering::SeqCst);
        CrewJobOutcome::Completed {
            observed_revision: format!("rev-{}", ctx.proposal.task_id),
            verified_result: "ok".into(),
            spend_usd: ctx.proposal.estimated_cost_usd,
        }
    }
}

async fn run_call(h: &CrewDelegationHost, id: &str, raw: &str) -> ToolOutcome {
    let arguments = pj(&format!(r#"{{"tasks":{raw}}}"#));
    let p = ToolProposal {
        call_id: id.into(),
        name: DELEGATE_CREW_TOOL_NAME.into(),
        arguments,
    };
    h.execute(p, CancellationToken::new()).await
}

#[test]
fn decision_selection_and_child_gating() {
    let p = default_crew_delegation_policy();
    let d0 = analyze_delegation_decision(&p, &[prop("t0", &["a.txt"], &[], true)]);
    let p1 = [
        prop("a", &["s.rs"], &[], false),
        prop("b", &["s.rs"], &[], false),
    ];
    let d1 = analyze_delegation_decision(&p, &p1);
    let pn = [
        prop("a", &["c/a"], &[], false),
        prop("b", &["c/b"], &[], false),
        prop("v", &[], &["a", "b"], false),
    ];
    let dn = analyze_delegation_decision(&p, &pn);
    assert_eq!(d0.selected_workers, 0);
    assert_eq!(d1.selected_workers, 1);
    assert_eq!(dn.selected_workers, 2);
    assert!(d0.explanation.contains("0 workers"));
    assert_eq!(d1.serialized_conflicts.len(), 1);
    assert!(dn.explanation.contains("1 dep(s)"));

    let lead = spec(PathBuf::from("/tmp/r"), "t", "r");
    let sup = HostConfinementCapability::Supported {
        backend: "test".into(),
    };
    let coding = CodingModePolicy::evaluate(true, &lead, &[], sup);
    assert!(!is_delegated_child(&lead));
    assert!(CrewModePolicy::evaluate(Some(&p), &coding, &lead).is_enabled());
    let (mut c1, mut c2, mut c3) = (lead.clone(), lead.clone(), lead);
    c1.crew_task = Some("t1".into());
    c2.options
        .insert("orbyn:delegated_child".into(), "1".into());
    c3.options.insert("crew_depth".into(), "1".into());
    for c in [c1, c2, c3] {
        assert!(is_delegated_child(&c));
        assert!(!CrewModePolicy::evaluate(Some(&p), &coding, &c).is_enabled());
    }
}

#[tokio::test]
async fn host_serialization_privileges_budget_and_unknown_replay_block() {
    let dir = TempDir::new();
    let checkout = dir.path().join("repo");
    std::fs::create_dir_all(&checkout).expect("mkdir");
    let store = Arc::new(Store::open(&dir.path().join("orbyn.sqlite3"), "t").expect("store"));
    let cwd = checkout.to_string_lossy().into_owned();
    let p = store
        .add_project(NewProject {
            path: &cwd,
            name: "p",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .expect("p");
    store.trust_project(&p.id, "t").expect("trust");
    let t = store
        .create_thread(NewThread {
            project_id: p.id,
            title: "t".into(),
            engine: ORBYN_HARNESS_ENGINE_ID.into(),
            model: None,
            cwd,
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .expect("t");
    let r1 = store
        .admit_run(Admission {
            thread_id: &t.id,
            prompt: "t",
            actor: "t",
        })
        .expect("r1");
    let prof = ApprovedVerificationProfile {
        profile_id: "git-status".into(),
        executable: "git".into(),
        args: vec!["status".into()],
        timeout_ms: 5_000,
        max_output_bytes: 4096,
    };
    let s1 = spec(checkout, &t.id, &r1.id);
    let sup = HostConfinementCapability::Supported {
        backend: "test".into(),
    };
    let coding = CodingModePolicy::evaluate(true, &s1, std::slice::from_ref(&prof), sup);
    let mut pol = default_crew_delegation_policy();
    pol.max_total_cost_usd = 1.0;
    let (tx, _rx) = mpsc::channel(16);
    let mk = |cp, prior, cnt| {
        let src = CrewExecutorSource::Custom(Arc::new(MockExec(cnt)));
        CrewDelegationHost::new(
            Arc::clone(&store),
            r1.id.clone(),
            cp,
            coding.clone(),
            vec![prof.clone()],
            tx.clone(),
            prior,
            src,
        )
    };
    let z = Arc::new(AtomicUsize::new(0));
    let mut cs = s1.clone();
    cs.crew_task = Some("child-1".into());
    let ch = mk(
        CrewModePolicy::evaluate(Some(&pol), &coding, &cs),
        Default::default(),
        Arc::clone(&z),
    );
    assert!(matches!(
        run_call(&ch, "c0", r#"[{"task_id":"t1","kind":"read_only"}]"#).await,
        ToolOutcome::Denied { .. }
    ));

    let cp_lead = CrewModePolicy::evaluate(Some(&pol), &coding, &s1);
    let lh = mk(cp_lead.clone(), Default::default(), Arc::clone(&z));
    let bad_v = r#"[{"task_id":"v1","kind":"verify","verify_profile_id":"rm-rf"}]"#;
    assert!(matches!(
        run_call(&lh, "c1", bad_v).await,
        ToolOutcome::Denied { .. }
    ));
    let ser = r#"[{"task_id":"s1","kind":"edit","allowed_write_paths":["x.txt"],"estimated_cost_usd":0.4},{"task_id":"s2","kind":"edit","allowed_write_paths":["x.txt"],"estimated_cost_usd":0.4}]"#;
    let o2 = run_call(&lh, "c2", ser).await;
    assert!(
        matches!(o2, ToolOutcome::Completed { content, .. } if pj(&content)["measured_max_concurrent"] == 1)
    );
    let over = r#"[{"task_id":"s3","kind":"edit","allowed_write_paths":["z.txt"],"estimated_cost_usd":0.3}]"#;
    assert!(matches!(
        run_call(&lh, "c2b", over).await,
        ToolOutcome::Denied { reason } if reason.contains("cost ceiling exceeded")
    ));
    let cycle = r#"[{"task_id":"cy1","kind":"edit","allowed_write_paths":["c1.txt"],"estimated_cost_usd":0.05,"depends_on":["cy2"]},{"task_id":"cy2","kind":"edit","allowed_write_paths":["c2.txt"],"estimated_cost_usd":0.05,"depends_on":["cy1"]}]"#;
    assert!(matches!(
        run_call(&lh, "c2cy", cycle).await,
        ToolOutcome::Denied { reason } if reason.contains("dependency cycle")
    ));
    let dup_id = r#"[{"task_id":"s1","kind":"edit","allowed_write_paths":["x.txt"],"estimated_cost_usd":0.1}]"#;
    assert!(matches!(
        run_call(&lh, "c2c", dup_id).await,
        ToolOutcome::Denied { .. }
    ));

    let calls = Arc::new(AtomicUsize::new(0));
    let prior = PriorReconciliation {
        context_notice: None,
        unknown_call_ids: HashSet::from(["task_dup".into()]),
        unknown_digests: HashSet::new(),
    };
    let h2 = mk(cp_lead.clone(), prior, Arc::clone(&calls));
    let dup = r#"[{"task_id":"task_dup","kind":"edit","allowed_write_paths":["a.txt"]}]"#;
    assert!(
        matches!(run_call(&h2, "c4", dup).await, ToolOutcome::Failed { reason } if reason.contains("Unknown"))
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    // Storage receipt errors must surface as ToolOutcome::Failed, not a policy denial.
    let conn = rusqlite::Connection::open(dir.path().join("orbyn.sqlite3")).unwrap();
    conn.execute_batch("DROP TABLE harness_step_receipts")
        .unwrap();
    let h3 = mk(cp_lead, Default::default(), Arc::clone(&calls));
    let fresh = r#"[{"task_id":"after_drop","kind":"edit","allowed_write_paths":["d.txt"],"estimated_cost_usd":0.1}]"#;
    assert!(matches!(
        run_call(&h3, "c5", fresh).await,
        ToolOutcome::Failed { reason } if reason.contains("crew delegation receipt error")
    ));
}

#[tokio::test(flavor = "current_thread")]
async fn temp_checkout_prepare_and_cleanup_run_off_tokio_worker() {
    let worker_tid = std::thread::current().id();
    let dir = TempDir::new();
    let src = dir.path().join("src-repo");
    std::fs::create_dir_all(src.join("nested")).unwrap();
    std::fs::write(src.join("nested/file.txt"), b"hello crew").unwrap();
    let service = src.join("service");
    for dir in [src.join("harness"), service.join("harness")] {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("auth.json"), b"fixture").unwrap();
    }
    let run_dir = service.join("runs/run-1");

    let _ = super::crew_worker::take_checkout_threads();
    let guard = super::crew_worker::TempCheckoutGuard::prepare_async(
        run_dir,
        "run-1".into(),
        "task-1".into(),
        src,
        Some(service),
    )
    .await
    .expect("prepare_async");
    let isolated_path = guard.path().to_path_buf();
    assert_eq!(
        std::fs::read(isolated_path.join("nested/file.txt")).unwrap(),
        b"hello crew"
    );
    assert!(!isolated_path.join("service/harness").exists());
    assert!(
        !isolated_path
            .join("service/runs/run-1/crew-workers")
            .exists()
    );
    assert_eq!(
        std::fs::read(isolated_path.join("harness/auth.json")).unwrap(),
        b"fixture"
    );
    guard.cleanup().await;
    assert!(
        !isolated_path.exists(),
        "cleanup must remove isolated checkout before returning"
    );
    let (prepare_tid, cleanup_tid) = super::crew_worker::take_checkout_threads();
    assert!(prepare_tid.is_some() && cleanup_tid.is_some());
    assert_ne!(
        prepare_tid,
        Some(worker_tid),
        "TempCheckoutGuard::prepare_async must run off the Tokio worker thread"
    );
    assert_ne!(
        cleanup_tid,
        Some(worker_tid),
        "TempCheckoutGuard::cleanup must run off the Tokio worker thread"
    );
}
