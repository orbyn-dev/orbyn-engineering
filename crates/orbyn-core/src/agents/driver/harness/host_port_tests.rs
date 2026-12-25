use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use orbyn_contracts::{ApprovalState, CreateThread, PolicyEffect, RunState};
use orbyn_harness::{HostPort, ToolOutcome, ToolProposal};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::SCRIPTED_HARNESS_ID;
use super::host_port::ReadOnlyHostPort;
use crate::Core;
use crate::app::CoreConfig;
use crate::store::Admission;
use crate::testing::TempDir;

struct HostFixture {
    core: Core,
    project_id: String,
    thread_id: String,
    run_id: String,
    checkout: PathBuf,
    outside_dir: PathBuf,
    _dir: TempDir,
}

async fn setup_host_fixture() -> HostFixture {
    let dir = TempDir::new();
    let root = crate::testing::library(&dir.path().join("library"));
    let outside_dir = dir.path().join("outside");
    std::fs::create_dir_all(&outside_dir).expect("outside dir");
    std::fs::write(outside_dir.join("secret.txt"), "OUTSIDE_SECRET").expect("outside secret");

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
        .new_project("host-port-project", false, None)
        .await
        .expect("project created");
    core.store
        .trust_project(&project.id, "t")
        .expect("project trusted");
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
        .expect("thread created");

    let checkout = PathBuf::from(&thread.cwd);
    std::fs::write(checkout.join("notes.txt"), "scoped fixture line\n").expect("notes.txt");
    std::fs::write(checkout.join(".env"), "API_KEY=super-secret\n").expect(".env");
    std::fs::write(checkout.join("id_rsa"), "PRIVATE KEY").expect("id_rsa");
    std::fs::write(checkout.join("cert.pem"), "PEM DATA").expect("cert.pem");
    std::fs::write(checkout.join("binary.bin"), [0u8, 159, 146, 150]).expect("binary.bin");
    std::fs::create_dir_all(checkout.join(".git")).expect(".git dir");
    std::fs::write(checkout.join(".git/config"), "[core]\n").expect(".git/config");

    let run = core
        .store
        .admit_run(Admission {
            thread_id: &thread.id,
            prompt: "test host port",
            actor: "t",
        })
        .expect("run admitted");

    HostFixture {
        core,
        project_id: project.id,
        thread_id: thread.id,
        run_id: run.id,
        checkout,
        outside_dir,
        _dir: dir,
    }
}

fn port_for(f: &HostFixture) -> ReadOnlyHostPort {
    ReadOnlyHostPort::new(
        Arc::clone(&f.core.store),
        f.project_id.clone(),
        f.run_id.clone(),
        f.thread_id.clone(),
        f.checkout.clone(),
    )
}

fn proposal(call_id: &str, name: &str, arguments: serde_json::Value) -> ToolProposal {
    ToolProposal {
        call_id: call_id.into(),
        name: name.into(),
        arguments,
    }
}

#[tokio::test]
async fn scoped_read_succeeds_and_denied_edit_leaves_file_unchanged_with_single_audit_each() {
    let f = setup_host_fixture().await;
    let port = port_for(&f);

    let read_outcome = port
        .execute_tool(
            proposal("c1", "read_file", json!({ "path": "notes.txt" })),
            CancellationToken::new(),
        )
        .await;
    assert_eq!(
        read_outcome,
        ToolOutcome::Completed {
            content: "scoped fixture line\n".into(),
            truncated: false,
        }
    );

    let edit_outcome = port
        .execute_tool(
            proposal(
                "c2",
                "edit_file",
                json!({ "path": "notes.txt", "content": "mutated" }),
            ),
            CancellationToken::new(),
        )
        .await;
    assert_eq!(
        edit_outcome,
        ToolOutcome::Denied {
            reason: "write operations are not enabled in read-only mode".into(),
        }
    );

    let on_disk = std::fs::read_to_string(f.checkout.join("notes.txt")).expect("read notes.txt");
    assert_eq!(on_disk, "scoped fixture line\n");

    // Verify zero pending approvals were created and exactly one audit row was recorded per call.
    assert!(
        f.core
            .store
            .list_approvals(Some(ApprovalState::Pending))
            .expect("pending approvals")
            .is_empty(),
        "read-only harness must never create pending approval prompts"
    );
    let read_audits = f
        .core
        .store
        .list_audit_by_action("harness.tool.read_file", Some(&f.thread_id), 10)
        .expect("read audit");
    assert_eq!(read_audits.len(), 1);
    assert_eq!(read_audits[0].decision, Some(PolicyEffect::Allow));

    let edit_audits = f
        .core
        .store
        .list_audit_by_action("harness.tool.edit_file", Some(&f.thread_id), 10)
        .expect("edit audit");
    assert_eq!(edit_audits.len(), 1);
    assert_eq!(edit_audits[0].decision, Some(PolicyEffect::Deny));
    assert_eq!(edit_audits[0].run_id.as_deref(), Some(f.run_id.as_str()));
}

#[tokio::test]
async fn untrusted_project_is_rejected() {
    let f = setup_host_fixture().await;
    let conn =
        rusqlite::Connection::open(f._dir.path().join("data/orbyn.sqlite3")).expect("open test db");
    conn.execute(
        "UPDATE projects SET trusted = 0 WHERE id = ?1",
        rusqlite::params![&f.project_id],
    )
    .expect("project untrusted");
    drop(conn);
    let port = port_for(&f);

    let outcome = port
        .execute_tool(
            proposal("c1", "read_file", json!({ "path": "notes.txt" })),
            CancellationToken::new(),
        )
        .await;
    assert_eq!(
        outcome,
        ToolOutcome::Denied {
            reason: "project is not trusted".into(),
        }
    );
    let audits = f
        .core
        .store
        .list_audit_by_action("harness.tool.read_file", Some(&f.thread_id), 10)
        .expect("untrusted audit");
    assert_eq!(audits.len(), 1);
    assert_eq!(audits[0].decision, Some(PolicyEffect::Deny));
}

#[tokio::test]
async fn mismatched_checkout_or_project_scope_is_denied_and_audited() {
    let f = setup_host_fixture().await;

    // Mismatched checkout directory vs thread.cwd
    let wrong_checkout = ReadOnlyHostPort::new(
        Arc::clone(&f.core.store),
        f.project_id.clone(),
        f.run_id.clone(),
        f.thread_id.clone(),
        f.outside_dir.clone(),
    );
    let outcome = wrong_checkout
        .execute_tool(
            proposal("c1", "read_file", json!({ "path": "secret.txt" })),
            CancellationToken::new(),
        )
        .await;
    assert_eq!(
        outcome,
        ToolOutcome::Denied {
            reason: "checkout does not match thread scope".into(),
        }
    );

    // Mismatched project_id vs thread.project_id
    let wrong_project = ReadOnlyHostPort::new(
        Arc::clone(&f.core.store),
        "wrong-project-id".into(),
        f.run_id.clone(),
        f.thread_id.clone(),
        f.checkout.clone(),
    );
    let outcome = wrong_project
        .execute_tool(
            proposal("c2", "read_file", json!({ "path": "notes.txt" })),
            CancellationToken::new(),
        )
        .await;
    assert_eq!(
        outcome,
        ToolOutcome::Denied {
            reason: "checkout does not match thread scope".into(),
        }
    );

    let audits = f
        .core
        .store
        .list_audit_by_action("harness.tool.read_file", Some(&f.thread_id), 10)
        .expect("mismatch audits");
    assert_eq!(audits.len(), 2);
    assert!(
        audits
            .iter()
            .all(|a| a.decision == Some(PolicyEffect::Deny))
    );
}

#[tokio::test]
async fn stale_closed_run_is_rejected() {
    let f = setup_host_fixture().await;
    f.core
        .store
        .finish_run(&f.run_id, RunState::Completed, None)
        .expect("run finished");

    let port = port_for(&f);
    let outcome = port
        .execute_tool(
            proposal("c1", "read_file", json!({ "path": "notes.txt" })),
            CancellationToken::new(),
        )
        .await;
    assert_eq!(
        outcome,
        ToolOutcome::Denied {
            reason: "run is no longer active".into(),
        }
    );
    let audits = f
        .core
        .store
        .list_audit_by_action("harness.tool.read_file", Some(&f.thread_id), 10)
        .expect("stale run audit");
    assert_eq!(audits.len(), 1);
    assert_eq!(audits[0].decision, Some(PolicyEffect::Deny));
}

#[tokio::test]
async fn traversal_absolute_sensitive_and_wrong_checkout_paths_are_denied() {
    let f = setup_host_fixture().await;
    let port = port_for(&f);

    let abs_outside = f
        .outside_dir
        .join("secret.txt")
        .to_string_lossy()
        .into_owned();
    for bad_path in [
        "../outside/secret.txt",
        &abs_outside,
        ".env",
        ".git/config",
        "id_rsa",
        "cert.pem",
        "C:notes.txt",
        "\\Windows\\System32\\drivers\\etc\\hosts",
        ".env::$DATA",
        "id_rsa:stream",
        ".env.",
        ".env ",
        "SERVICE.JSON",
    ] {
        let outcome = port
            .execute_tool(
                proposal("c", "read_file", json!({ "path": bad_path })),
                CancellationToken::new(),
            )
            .await;
        assert!(
            matches!(outcome, ToolOutcome::Denied { .. }),
            "expected Denied for {bad_path}, got {outcome:?}"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn symlink_escape_outside_checkout_and_symlink_to_env_are_denied() {
    let f = setup_host_fixture().await;
    std::os::unix::fs::symlink(
        f.outside_dir.join("secret.txt"),
        f.checkout.join("escape-link.txt"),
    )
    .expect("create escape symlink");
    std::os::unix::fs::symlink(f.checkout.join(".env"), f.checkout.join("env-alias.txt"))
        .expect("create env symlink");

    let port = port_for(&f);

    let escape = port
        .execute_tool(
            proposal("c1", "read_file", json!({ "path": "escape-link.txt" })),
            CancellationToken::new(),
        )
        .await;
    assert!(
        matches!(escape, ToolOutcome::Denied { .. }),
        "symlink escape must be denied, got {escape:?}"
    );

    let env_alias = port
        .execute_tool(
            proposal("c2", "read_file", json!({ "path": "env-alias.txt" })),
            CancellationToken::new(),
        )
        .await;
    assert!(
        matches!(env_alias, ToolOutcome::Denied { .. }),
        "symlink to .env must be denied, got {env_alias:?}"
    );
}

#[tokio::test]
async fn oversized_and_binary_files_are_denied() {
    let f = setup_host_fixture().await;
    std::fs::write(f.checkout.join("big.txt"), "0123456789abcdef").expect("big.txt");

    let port = port_for(&f).with_max_read_bytes(8);

    let oversized = port
        .execute_tool(
            proposal("c1", "read_file", json!({ "path": "big.txt" })),
            CancellationToken::new(),
        )
        .await;
    assert!(
        matches!(oversized, ToolOutcome::Denied { ref reason } if reason.contains("maximum read size")),
        "expected size limit denial, got {oversized:?}"
    );

    let binary = port_for(&f)
        .execute_tool(
            proposal("c2", "read_file", json!({ "path": "binary.bin" })),
            CancellationToken::new(),
        )
        .await;
    assert!(
        matches!(binary, ToolOutcome::Denied { ref reason } if reason.contains("binary")),
        "expected binary denial, got {binary:?}"
    );

    let audits = f
        .core
        .store
        .list_audit_by_action("harness.tool.read_file", Some(&f.thread_id), 10)
        .expect("size/binary audits");
    assert_eq!(audits.len(), 2);
    assert!(
        audits
            .iter()
            .all(|a| a.decision == Some(PolicyEffect::Deny)),
        "failed reads must be audited as Deny, not Allow: {audits:?}"
    );
}

#[tokio::test]
async fn unknown_tool_and_bad_schema_return_safe_refusals() {
    let f = setup_host_fixture().await;
    let port = port_for(&f);

    let unknown = port
        .execute_tool(
            proposal("c1", "shell_exec", json!({ "cmd": "whoami" })),
            CancellationToken::new(),
        )
        .await;
    assert_eq!(
        unknown,
        ToolOutcome::Denied {
            reason: "unknown tool: shell_exec".into(),
        }
    );

    for bad_args in [
        json!({}),
        json!({ "path": "" }),
        json!({ "path": 123 }),
        json!("notes.txt"),
    ] {
        let outcome = port
            .execute_tool(
                proposal("c2", "read_file", bad_args.clone()),
                CancellationToken::new(),
            )
            .await;
        assert!(
            matches!(outcome, ToolOutcome::Denied { ref reason } if reason.contains("invalid arguments")),
            "expected bad schema refusal for {bad_args}, got {outcome:?}"
        );
    }

    for write_tool in ["write_file", "delete_file", "apply_patch"] {
        let outcome = port
            .execute_tool(
                proposal("c3", write_tool, json!({ "path": "notes.txt" })),
                CancellationToken::new(),
            )
            .await;
        assert_eq!(
            outcome,
            ToolOutcome::Denied {
                reason: "write operations are not enabled in read-only mode".into(),
            }
        );
    }
}
