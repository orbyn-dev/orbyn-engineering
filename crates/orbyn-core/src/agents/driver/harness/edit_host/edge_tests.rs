use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use orbyn_harness::{HostPort, ToolOutcome};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use super::patch::apply_verified_edit;
use super::tests::{edit_call, setup_fixture};
use super::{
    ApprovalDecision, EditApprovalGate, EditError, EditGrantBinding, EditGrantToken, sha256_hex,
};

struct StaticGrantIdGate {
    grant_id: String,
    calls: AtomicUsize,
}

#[async_trait]
impl EditApprovalGate for StaticGrantIdGate {
    async fn request_approval(
        &self,
        binding: &EditGrantBinding,
        _diff: &str,
        _cancel: CancellationToken,
    ) -> ApprovalDecision {
        self.calls.fetch_add(1, Ordering::SeqCst);
        ApprovalDecision::Approved(EditGrantToken::for_binding(self.grant_id.clone(), binding))
    }
}

#[cfg(unix)]
#[tokio::test]
async fn rejects_symlink_targets_inside_and_outside_checkout() {
    use std::os::unix::fs::symlink;

    let f = setup_fixture().await;
    symlink(f.checkout.join("notes.txt"), f.checkout.join("in_link.txt")).expect("in symlink");
    symlink(
        f.outside.join("secret.txt"),
        f.checkout.join("out_link.txt"),
    )
    .expect("out symlink");

    let gate = Arc::new(StaticGrantIdGate {
        grant_id: "unused".into(),
        calls: AtomicUsize::new(0),
    });
    let host = f.host(Arc::clone(&gate) as Arc<dyn EditApprovalGate>);
    let orig = f.notes();
    let in_rev = f.notes_rev();
    let out_rev = sha256_hex(b"OUTSIDE_SECRET\n");

    assert!(matches!(
        host.execute_tool(
            edit_call("c-in", "in_link.txt", &in_rev, "old value", "x"),
            CancellationToken::new(),
        )
        .await,
        ToolOutcome::Denied { .. }
    ));
    assert!(matches!(
        host.execute_tool(
            edit_call("c-out", "out_link.txt", &out_rev, "OUTSIDE", "x"),
            CancellationToken::new(),
        )
        .await,
        ToolOutcome::Denied { .. }
    ));
    assert_eq!(gate.calls.load(Ordering::SeqCst), 0);
    assert_eq!(f.notes(), orig);
    assert_eq!(
        std::fs::read_to_string(f.outside.join("secret.txt")).expect("read"),
        "OUTSIDE_SECRET\n"
    );
}

#[tokio::test]
async fn rejects_replayed_grant_id_and_binds_step_index_and_call_id() {
    let f = setup_fixture().await;
    let gate = Arc::new(StaticGrantIdGate {
        grant_id: "single-use-1".into(),
        calls: AtomicUsize::new(0),
    });
    let host = f.host(Arc::clone(&gate) as Arc<dyn EditApprovalGate>);

    let rev1 = f.notes_rev();
    let first = host
        .execute_tool(
            edit_call("c-1", "notes.txt", &rev1, "old value", "VALUE_1"),
            CancellationToken::new(),
        )
        .await;
    assert!(matches!(first, ToolOutcome::Completed { .. }));

    // Replaying the same grant_id on a second call is denied without touching disk.
    let rev2 = f.notes_rev();
    let second = host
        .execute_tool(
            edit_call("c-2", "notes.txt", &rev2, "VALUE_1", "VALUE_2"),
            CancellationToken::new(),
        )
        .await;
    assert!(matches!(second, ToolOutcome::Denied { .. }));
    assert_eq!(
        String::from_utf8(f.notes()).expect("utf8"),
        "line 1\nVALUE_1\nline 3\n"
    );

    // Verify EditGrantBinding digest changes when step_index or call_id changes.
    let base = EditGrantBinding {
        run_id: f.run_id.clone(),
        step_index: 0,
        call_id: "c-1".into(),
        thread_id: f.thread_id.clone(),
        project_id: f.project_id.clone(),
        checkout_canonical: f.checkout.clone(),
        relative_path: "notes.txt".into(),
        expected_input_revision_sha256: rev1,
        exact_patch_digest_sha256: sha256_hex(b"patch"),
        expires_at_unix_secs: 2_000,
    };
    let tok = EditGrantToken::for_binding("g-step", &base);
    let mut diff_step = base.clone();
    diff_step.step_index = 1;
    let mut diff_call = base.clone();
    diff_call.call_id = "c-2".into();
    assert!(tok.matches_binding(&base, 1_000).is_ok());
    assert!(tok.matches_binding(&diff_step, 1_000).is_err());
    assert!(tok.matches_binding(&diff_call, 1_000).is_err());
}

#[tokio::test]
async fn large_diff_is_bounded_valid_json_and_replays_cleanly_on_lost_ack() {
    let f = setup_fixture().await;
    let old_block = "old-line-0123456789abcdef\n".repeat(160);
    let new_block = "new-line-fedcba9876543210\n".repeat(160);
    std::fs::write(f.checkout.join("large.txt"), &old_block).expect("large.txt");
    let rev = sha256_hex(old_block.as_bytes());

    let gate = Arc::new(StaticGrantIdGate {
        grant_id: "g-large".into(),
        calls: AtomicUsize::new(0),
    });
    let host = f.host(Arc::clone(&gate) as Arc<dyn EditApprovalGate>);
    let prop = edit_call("c-large", "large.txt", &rev, &old_block, &new_block);

    let first = host
        .execute_tool(prop.clone(), CancellationToken::new())
        .await;
    let ToolOutcome::Completed {
        ref content,
        truncated,
    } = first
    else {
        panic!("expected completed, got {first:?}");
    };
    assert!(truncated, "large diff should set truncated=true");
    let parsed: serde_json::Value = serde_json::from_str(content).expect("must be valid JSON");
    assert_eq!(parsed["diff_truncated"], true);
    assert_eq!(
        parsed["resulting_revision"],
        sha256_hex(new_block.as_bytes())
    );

    let replay = host.execute_tool(prop, CancellationToken::new()).await;
    assert_eq!(replay, first);
    assert_eq!(gate.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn rejects_checkout_canonical_mismatch_and_concurrent_duplicate_call_id() {
    let f = setup_fixture().await;
    let orig = f.notes();
    let rev = f.notes_rev();

    let err = apply_verified_edit(
        &super::super::host_port::checkout_scope(f.checkout.clone()),
        &f.outside,
        "notes.txt",
        &rev,
        b"line 1\nnew\nline 3\n",
        1024 * 1024,
    )
    .expect_err("mismatched checkout_canonical must be denied");
    assert!(matches!(err, EditError::Denied(_)));
    assert_eq!(f.notes(), orig);

    struct BlockingGate {
        entered: Arc<Notify>,
        release: Arc<Notify>,
    }
    #[async_trait]
    impl EditApprovalGate for BlockingGate {
        async fn request_approval(
            &self,
            binding: &EditGrantBinding,
            _diff: &str,
            _cancel: CancellationToken,
        ) -> ApprovalDecision {
            self.entered.notify_one();
            self.release.notified().await;
            ApprovalDecision::Approved(EditGrantToken::for_binding("g-conc", binding))
        }
    }

    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let gate = Arc::new(BlockingGate {
        entered: Arc::clone(&entered),
        release: Arc::clone(&release),
    });
    let host = Arc::new(f.host(gate));
    let prop = edit_call("c-conc", "notes.txt", &rev, "old value", "CONC");

    let h1 = Arc::clone(&host);
    let p1 = prop.clone();
    let t1 = tokio::spawn(async move { h1.execute_tool(p1, CancellationToken::new()).await });
    entered.notified().await;

    let dup = host.execute_tool(prop, CancellationToken::new()).await;
    assert_eq!(
        dup,
        ToolOutcome::Failed {
            reason: "edit for this call_id is already in progress".into()
        }
    );

    release.notify_one();
    assert!(matches!(
        t1.await.expect("join"),
        ToolOutcome::Completed { .. }
    ));
}

#[tokio::test]
async fn harness_tools_deny_the_service_store_but_allow_project_auth_files() {
    let f = setup_fixture().await;
    let gate = Arc::new(StaticGrantIdGate {
        grant_id: "unused".into(),
        calls: AtomicUsize::new(0),
    });
    let host = f
        .host(gate.clone())
        .with_data_dir(Some(f.checkout.join("service")));
    for path in ["service/harness/auth.json", "harness/auth.json"] {
        let file = f.checkout.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, "fixture").unwrap();
    }
    let read = |id: &str, path: &str| orbyn_harness::ToolProposal {
        call_id: id.into(),
        name: "read_file".into(),
        arguments: serde_json::json!({"path":path}),
    };
    let private = "service/harness/auth.json";
    assert!(matches!(
        host.execute_tool(read("private", private), CancellationToken::new())
            .await,
        ToolOutcome::Denied { .. }
    ));
    assert!(matches!(
        host.execute_tool(
            edit_call("change", private, &sha256_hex(b"fixture"), "fixture", "new"),
            CancellationToken::new()
        )
        .await,
        ToolOutcome::Denied { .. }
    ));
    assert_eq!(gate.calls.load(Ordering::SeqCst), 0);
    assert!(matches!(
        host.execute_tool(
            read("project", "harness/auth.json"),
            CancellationToken::new()
        )
        .await,
        ToolOutcome::Completed { .. }
    ));
}
