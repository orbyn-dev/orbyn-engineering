use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use orbyn_contracts::{ChangeStatus, CreateThread, PolicyEffect, RunState};
use orbyn_harness::{HostPort, StepReceiptKey, StepReceiptState, ToolOutcome, ToolProposal};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::{
    ApprovalDecision, ApprovedEditHostPort, EditApprovalGate, EditError, EditGrantBinding,
    EditGrantToken, revert_approved_edit, sha256_hex,
};
use crate::Core;
use crate::agents::driver::harness::SCRIPTED_HARNESS_ID;
use crate::agents::driver::harness::receipts::StepReceiptCoordinator;
use crate::app::CoreConfig;
use crate::store::Admission;
use crate::testing::TempDir;

pub(super) struct EditFixture {
    pub(super) core: Core,
    pub(super) project_id: String,
    pub(super) thread_id: String,
    pub(super) run_id: String,
    pub(super) checkout: PathBuf,
    pub(super) outside: PathBuf,
    _dir: TempDir,
}

impl EditFixture {
    pub(super) fn notes(&self) -> Vec<u8> {
        std::fs::read(self.checkout.join("notes.txt")).expect("read notes.txt")
    }
    pub(super) fn notes_rev(&self) -> String {
        sha256_hex(&self.notes())
    }
    pub(super) fn host(&self, gate: Arc<dyn EditApprovalGate>) -> ApprovedEditHostPort {
        ApprovedEditHostPort::new(
            Arc::clone(&self.core.store),
            self.project_id.clone(),
            self.run_id.clone(),
            self.thread_id.clone(),
            self.checkout.clone(),
            gate,
        )
        .with_edit_enabled(true)
    }
}

pub(super) async fn setup_fixture() -> EditFixture {
    let dir = TempDir::new();
    let root = crate::testing::library(&dir.path().join("library"));
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(&outside).expect("outside");
    std::fs::write(outside.join("secret.txt"), "OUTSIDE_SECRET\n").expect("outside secret");

    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.harness_scripted_test = true;
    let core = Core::open(config).expect("core opens");
    core.workspace
        .setup(orbyn_contracts::WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .expect("workspace setup");

    let project = core
        .new_project("edit-host-project", false, None)
        .await
        .expect("project");
    core.store.trust_project(&project.id, "t").expect("trust");
    let thread = core
        .create_thread(CreateThread {
            project_id: Some(project.id.clone()),
            engine: SCRIPTED_HARNESS_ID.into(),
            model: None,
            title: None,
            worktree: None,
            skill_profile: None,
            base_branch: None,
            branch_name_seed: None,
            effort: None,
            options: BTreeMap::new(),
        })
        .await
        .expect("thread");

    let checkout = PathBuf::from(&thread.cwd);
    std::fs::write(checkout.join("notes.txt"), "line 1\nold value\nline 3\n").expect("notes.txt");
    std::fs::write(checkout.join(".env"), "API_KEY=secret\n").expect(".env");
    std::fs::create_dir_all(checkout.join(".git")).expect(".git");
    std::fs::write(checkout.join(".git/config"), "[core]\n").expect(".git/config");

    let run = core
        .store
        .admit_run(Admission {
            thread_id: &thread.id,
            prompt: "edit test",
            actor: "t",
        })
        .expect("run");

    EditFixture {
        core,
        project_id: project.id,
        thread_id: thread.id,
        run_id: run.id,
        checkout,
        outside,
        _dir: dir,
    }
}

type GateFn =
    Box<dyn Fn(&EditGrantBinding, &str, &CancellationToken) -> ApprovalDecision + Send + Sync>;

struct ScriptedGate {
    calls: AtomicUsize,
    seen: Mutex<Vec<(EditGrantBinding, String)>>,
    responder: GateFn,
}

impl ScriptedGate {
    fn approve(prefix: &'static str) -> Arc<Self> {
        let seq = AtomicUsize::new(0);
        Self::new(move |b, _, _| {
            let n = seq.fetch_add(1, Ordering::SeqCst);
            ApprovalDecision::Approved(EditGrantToken::for_binding(format!("{prefix}-{n}"), b))
        })
    }

    fn new<F>(f: F) -> Arc<Self>
    where
        F: Fn(&EditGrantBinding, &str, &CancellationToken) -> ApprovalDecision
            + Send
            + Sync
            + 'static,
    {
        Arc::new(Self {
            calls: AtomicUsize::new(0),
            seen: Mutex::new(Vec::new()),
            responder: Box::new(f),
        })
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
    fn last_seen(&self) -> (EditGrantBinding, String) {
        self.seen
            .lock()
            .expect("lock")
            .last()
            .cloned()
            .expect("seen")
    }
}

#[async_trait]
impl EditApprovalGate for ScriptedGate {
    async fn request_approval(
        &self,
        binding: &EditGrantBinding,
        unified_diff: &str,
        cancel: CancellationToken,
    ) -> ApprovalDecision {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.seen
            .lock()
            .expect("lock")
            .push((binding.clone(), unified_diff.to_owned()));
        (self.responder)(binding, unified_diff, &cancel)
    }
}

fn path_call(call_id: &str, name: &str, path: &str) -> ToolProposal {
    ToolProposal {
        call_id: call_id.into(),
        name: name.into(),
        arguments: json!({ "path": path }),
    }
}

pub(super) fn edit_call(
    call_id: &str,
    path: &str,
    rev: &str,
    old: &str,
    new: &str,
) -> ToolProposal {
    ToolProposal {
        call_id: call_id.into(),
        name: "edit_file".into(),
        arguments: json!({ "path": path, "expected_revision": rev, "old_text": old, "new_text": new }),
    }
}

async fn apply_edit(
    host: &ApprovedEditHostPort,
    id: &str,
    path: &str,
    rev: &str,
    old: &str,
    new: &str,
) -> ToolOutcome {
    host.execute_tool(edit_call(id, path, rev, old, new), CancellationToken::new())
        .await
}

async fn edit_notes(host: &ApprovedEditHostPort, id: &str, rev: &str, new: &str) -> ToolOutcome {
    apply_edit(host, id, "notes.txt", rev, "old value", new).await
}

fn resulting_rev(outcome: &ToolOutcome) -> String {
    let ToolOutcome::Completed { content, .. } = outcome else {
        panic!("expected completed, got {outcome:?}");
    };
    serde_json::from_str::<serde_json::Value>(content).expect("json")["resulting_revision"]
        .as_str()
        .expect("resulting_revision")
        .to_owned()
}

#[tokio::test]
async fn edit_disabled_by_default_denies_without_prompting_gate() {
    let f = setup_fixture().await;
    let gate = ScriptedGate::approve("unused");
    let host = ApprovedEditHostPort::new(
        Arc::clone(&f.core.store),
        f.project_id.clone(),
        f.run_id.clone(),
        f.thread_id.clone(),
        f.checkout.clone(),
        Arc::clone(&gate) as Arc<dyn EditApprovalGate>,
    );
    let orig = f.notes();
    let out = edit_notes(&host, "c-off", &f.notes_rev(), "new").await;
    assert!(matches!(out, ToolOutcome::Denied { .. }));
    assert_eq!(gate.calls(), 0);
    assert_eq!(f.notes(), orig);
}

#[tokio::test]
async fn end_to_end_read_approve_apply_records_audit_receipt_and_changed_file() {
    let f = setup_fixture().await;
    let gate = ScriptedGate::approve("grant");
    let host = f.host(Arc::clone(&gate) as Arc<dyn EditApprovalGate>);

    let read = host
        .execute_tool(
            path_call("c-r", "read_file", "notes.txt"),
            CancellationToken::new(),
        )
        .await;
    let ToolOutcome::Completed { content, .. } = read else {
        panic!("read failed: {read:?}")
    };
    let input_rev = sha256_hex(content.as_bytes());

    let edit = edit_notes(&host, "c-e1", &input_rev, "new value").await;
    let ToolOutcome::Completed {
        content: body,
        truncated: false,
    } = &edit
    else {
        panic!("edit failed: {edit:?}");
    };
    let payload: serde_json::Value = serde_json::from_str(body).expect("json");
    let expected = "line 1\nnew value\nline 3\n";
    let expected_rev = sha256_hex(expected.as_bytes());

    assert_eq!(String::from_utf8(f.notes()).expect("utf8"), expected);
    assert_eq!(payload["path"], "notes.txt");
    assert_eq!(payload["previous_revision"], input_rev);
    assert_eq!(payload["resulting_revision"], expected_rev);
    assert!(
        payload["diff"]
            .as_str()
            .expect("diff")
            .contains("-old value\n+new value\n")
    );

    assert_eq!(gate.calls(), 1);
    let (b, diff) = gate.last_seen();
    assert_eq!(
        (&b.run_id, &b.thread_id, &b.project_id),
        (&f.run_id, &f.thread_id, &f.project_id)
    );
    assert_eq!(
        (&b.relative_path, &b.expected_input_revision_sha256),
        (&"notes.txt".to_owned(), &input_rev)
    );
    assert_eq!(b.exact_patch_digest_sha256.len(), 64);
    assert!(diff.contains("+new value"));

    let audits = f
        .core
        .store
        .list_audit_by_action("harness.tool.edit_file", Some(&f.thread_id), 20)
        .expect("audit");
    let row = audits
        .iter()
        .find(|r| r.run_id.as_deref() == Some(&f.run_id))
        .expect("audit row");
    assert_eq!(row.decision, Some(PolicyEffect::Allow));
    assert_eq!(row.detail["resulting_revision"], expected_rev);

    let receipts = StepReceiptCoordinator::new(Arc::clone(&f.core.store))
        .list_receipts(&f.run_id)
        .expect("receipts");
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0].state, StepReceiptState::Completed);
    assert_eq!(
        receipts[0].observed_revision.as_deref(),
        Some(expected_rev.as_str())
    );

    let changed = f.core.store.changed_files(&f.run_id).expect("changed");
    assert_eq!(changed.len(), 1);
    assert_eq!(
        (changed[0].path.as_str(), changed[0].status),
        ("notes.txt", ChangeStatus::Modified)
    );
}

#[tokio::test]
async fn denial_expiry_cancel_mismatched_token_and_scope_change_leave_disk_untouched() {
    let f = setup_fixture().await;
    let orig = f.notes();
    let rev = f.notes_rev();

    let cancel = CancellationToken::new();
    let cancel_g = ScriptedGate::new(|_, _, tok| {
        tok.cancel();
        ApprovalDecision::Cancelled
    });
    let out = f
        .host(cancel_g)
        .execute_tool(
            edit_call("c-can", "notes.txt", &rev, "old value", "x"),
            cancel,
        )
        .await;
    assert_eq!(out, ToolOutcome::Cancelled);
    assert_eq!(f.notes(), orig);

    let now = Arc::new(AtomicU64::new(1_000));
    let now_g = Arc::clone(&now);
    let store_g = Arc::clone(&f.core.store);
    let run_g = f.run_id.clone();
    let denied_hosts = [
        (
            "c-deny",
            f.host(ScriptedGate::new(|_, _, _| {
                ApprovalDecision::Denied("no".into())
            })),
        ),
        (
            "c-exp",
            f.host(ScriptedGate::new(|_, _, _| ApprovalDecision::Expired)),
        ),
        (
            "c-late",
            f.host(ScriptedGate::new(move |b, _, _| {
                now_g.store(2_000, Ordering::SeqCst);
                ApprovalDecision::Approved(EditGrantToken::for_binding("late", b))
            }))
            .with_approval_ttl_secs(60)
            .with_clock(Arc::new(move || now.load(Ordering::SeqCst))),
        ),
        (
            "c-mis",
            f.host(ScriptedGate::new(|b, _, _| {
                let mut wrong = b.clone();
                wrong.relative_path = "other.txt".into();
                ApprovalDecision::Approved(EditGrantToken::for_binding("forged", &wrong))
            })),
        ),
        (
            "c-scope",
            f.host(ScriptedGate::new(move |b, _, _| {
                let _ = store_g.finish_run(&run_g, RunState::Cancelled, None);
                ApprovalDecision::Approved(EditGrantToken::for_binding("after-stop", b))
            })),
        ),
    ];

    for (call_id, host) in denied_hosts {
        let out = edit_notes(&host, call_id, &rev, "x").await;
        assert!(
            matches!(out, ToolOutcome::Denied { .. }),
            "{call_id}: {out:?}"
        );
        assert_eq!(f.notes(), orig, "mutated on {call_id}");
    }
}

#[tokio::test]
async fn external_edit_between_approval_and_apply_aborts_without_overwriting() {
    let f = setup_fixture().await;
    let rev = f.notes_rev();
    let target = f.checkout.join("notes.txt");
    let external = "line 1\nexternal concurrent edit\nline 3\n";
    let race = ScriptedGate::new(move |b, _, _| {
        std::fs::write(&target, external).expect("external write");
        ApprovalDecision::Approved(EditGrantToken::for_binding("race", b))
    });
    assert!(matches!(
        edit_notes(&f.host(race), "c-race", &rev, "new").await,
        ToolOutcome::Denied { .. }
    ));
    assert_eq!(String::from_utf8(f.notes()).expect("utf8"), external);
}

#[tokio::test]
async fn forbids_implicit_create_delete_and_sensitive_paths() {
    let f = setup_fixture().await;
    let gate = ScriptedGate::approve("never");
    let host = f.host(Arc::clone(&gate) as Arc<dyn EditApprovalGate>);
    let dummy = sha256_hex(b"anything");

    assert!(matches!(
        apply_edit(&host, "c-new", "brand_new.txt", &dummy, "a", "b").await,
        ToolOutcome::Denied { .. }
    ));
    assert!(!f.checkout.join("brand_new.txt").exists());

    let del = host
        .execute_tool(
            path_call("c-del", "delete_file", "notes.txt"),
            CancellationToken::new(),
        )
        .await;
    assert!(matches!(del, ToolOutcome::Denied { .. }));
    assert!(f.checkout.join("notes.txt").exists());

    for (idx, path) in [".env", ".git/config", "../outside/secret.txt"]
        .into_iter()
        .enumerate()
    {
        assert!(matches!(
            apply_edit(&host, &format!("c-s-{idx}"), path, &dummy, "a", "b").await,
            ToolOutcome::Denied { .. }
        ));
    }
    assert_eq!(gate.calls(), 0);
}

#[tokio::test]
async fn lost_ack_replays_completed_once_and_unknown_receipt_holds_without_reapplying() {
    let f = setup_fixture().await;
    let gate = ScriptedGate::approve("replay");
    let host = f.host(Arc::clone(&gate) as Arc<dyn EditApprovalGate>);
    let rev = f.notes_rev();
    let prop = edit_call("c-idem", "notes.txt", &rev, "old value", "new value");

    let first = host
        .execute_tool(prop.clone(), CancellationToken::new())
        .await;
    assert!(matches!(first, ToolOutcome::Completed { .. }));
    assert_eq!(
        host.execute_tool(prop, CancellationToken::new()).await,
        first
    );
    assert_eq!(gate.calls(), 1);

    assert!(matches!(
        edit_notes(&host, "c-idem", &rev, "diff").await,
        ToolOutcome::Failed { .. }
    ));

    let current = f.notes();
    let current_rev = sha256_hex(&current);
    let unk = edit_call("c-unk", "notes.txt", &current_rev, "new value", "v3");
    let coord = StepReceiptCoordinator::new(Arc::clone(&f.core.store));
    let key = StepReceiptKey {
        run_id: f.run_id.clone(),
        step_index: 0,
        call_id: "c-unk".into(),
    };
    let intent = coord
        .persist_intent(
            key.clone(),
            "edit_file",
            &unk.arguments,
            1,
            Some(current_rev),
        )
        .expect("intent");
    coord
        .mark_dispatched(&key, &intent.request_digest)
        .expect("dispatched");
    coord.reconcile_run(&f.run_id).expect("reconcile");

    assert_eq!(
        host.execute_tool(unk, CancellationToken::new()).await,
        ToolOutcome::Failed {
            reason: "unconfirmed prior edit requires reconciliation".into()
        }
    );
    assert_eq!(gate.calls(), 1);
    assert_eq!(f.notes(), current);
}

#[tokio::test]
async fn safe_revert_restores_baseline_and_refuses_if_externally_modified() {
    let f = setup_fixture().await;
    let gate = ScriptedGate::approve("rev");
    let host = f.host(Arc::clone(&gate) as Arc<dyn EditApprovalGate>);
    let orig = f.notes();
    let orig_rev = sha256_hex(&orig);

    let edited_rev = resulting_rev(&edit_notes(&host, "c-r1", &orig_rev, "edited").await);
    assert_eq!(
        revert_approved_edit(&f.checkout, "notes.txt", &edited_rev, &orig).expect("revert"),
        orig_rev
    );
    assert_eq!(f.notes(), orig);

    let edited_rev2 = resulting_rev(&edit_notes(&host, "c-r2", &orig_rev, "edited2").await);
    let external = b"line 1\nuser manual edit\nline 3\n";
    std::fs::write(f.checkout.join("notes.txt"), external).expect("external");
    assert!(matches!(
        revert_approved_edit(&f.checkout, "notes.txt", &edited_rev2, &orig),
        Err(EditError::Denied(_))
    ));
    assert_eq!(f.notes(), external);
}
