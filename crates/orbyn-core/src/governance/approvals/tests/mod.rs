use std::path::Path;

use serde_json::json;

use super::*;
use crate::store::{Admission, NewThread};
use crate::testing::TempDir;
use orbyn_contracts::{CreatePolicyRule, RunState};

pub(crate) struct Fixture {
    pub(crate) store: Arc<Store>,
    pub(crate) scope: RunScope,
    _dir: TempDir,
}

pub(crate) fn fixture() -> Fixture {
    let dir = TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("db"), "e").unwrap());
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
        .create_thread(NewThread {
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
        .admit_run(Admission {
            thread_id: &thread.id,
            prompt: "p",
            actor: "t",
        })
        .unwrap();
    store.mark_starting(&run.id).unwrap();
    store.mark_running(&run.id).unwrap();
    Fixture {
        _dir: dir,
        store,
        scope: RunScope {
            run_id: run.id,
            thread_id: thread.id,
            project_id: thread.project_id,
            engine: "fake".into(),
            family: "fake".into(),
            write_scope: None,
            mode: PermissionMode::Supervised,
        },
    }
}

fn ask() -> ActionAsk {
    ActionAsk {
        kind: ActionKind::Command,
        target: "ls".into(),
        summary: "ls".into(),
        detail: Value::Null,
        paths: Vec::new(),
    }
}

fn rule(store: &Store, effect: PolicyEffect) {
    store
        .add_rule(
            &CreatePolicyRule {
                effect,
                kind: ActionKind::Command,
                pattern: "*".into(),
                engine: None,
                note: None,
            },
            "t",
        )
        .unwrap();
}

/// The data folder's parent as the checkout, as a project added there would be.
fn scope_over(data_dir: &Path) -> WriteScope {
    let parent = data_dir.parent().unwrap().to_path_buf();
    WriteScope {
        checkout: parent.clone(),
        engine_cwd: parent,
        excluded: Vec::new(),
        data_dir: Some(data_dir.to_path_buf()),
    }
}

pub(super) async fn next_pending(store: &Store, thread: &str) -> Approval {
    loop {
        if let Some(approval) = store.pending_for_thread(thread).unwrap().pop() {
            return approval;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

#[test]
fn modes_widen_only_what_they_name() {
    use ActionKind::{Browser, Command, Computer, Device, FileChange, Network};
    use PermissionMode::{Auto, AutoEdits, FullAccess, Supervised};
    assert!(!mode_accepts(Supervised, FileChange));
    assert!(mode_accepts(AutoEdits, FileChange));
    assert!(!mode_accepts(AutoEdits, Command));
    assert!(mode_accepts(Auto, Command));
    assert!(!mode_accepts(Auto, Network));
    assert!(mode_accepts(FullAccess, Network));
    for kind in [Computer, Browser, Device] {
        assert!(!mode_accepts(FullAccess, kind), "{kind:?}");
        assert!(!mode_accepts(Auto, kind), "{kind:?}");
    }
}

#[tokio::test]
async fn full_access_still_loses_to_a_deny_rule_and_to_the_write_scope() {
    let mut f = fixture();
    f.scope.mode = PermissionMode::FullAccess;
    let dir = TempDir::new();
    std::fs::create_dir_all(dir.path().join("checkout")).unwrap();
    f.scope.write_scope = Some(WriteScope {
        checkout: dir.path().join("checkout"),
        engine_cwd: dir.path().to_path_buf(),
        excluded: Vec::new(),
        data_dir: None,
    });
    let gate = ApprovalGate::new(f.store.clone(), Duration::from_secs(1));
    assert!(gate.request(&f.scope, ask()).await.is_allowed());
    let outside = ActionAsk {
        kind: ActionKind::FileChange,
        target: "../elsewhere".into(),
        summary: "w".into(),
        detail: Value::Null,
        paths: Vec::new(),
    };
    assert!(!gate.request(&f.scope, outside).await.is_allowed());
    rule(&f.store, PolicyEffect::Deny);
    assert!(!gate.request(&f.scope, ask()).await.is_allowed());
}

#[test]
fn a_checkout_above_the_data_folder_cannot_touch_its_protected_files() {
    let dir = TempDir::new();
    let data = dir.path().join("data");
    std::fs::create_dir_all(data.join("workspace/repo/p")).unwrap();
    let scope = scope_over(&data);
    for name in [
        "account-keys-default.store",
        "account-snapshot-default.sealed",
        "service.json",
    ] {
        assert!(!scope.permits(&data.join(name).to_string_lossy()), "{name}");
    }
    assert!(scope.permits(&data.join("workspace/repo/p/file.txt").to_string_lossy()));
    assert!(
        scope.permits(
            &data
                .join("workspace/repo/p/account-keys-x.store")
                .to_string_lossy()
        )
    );
}

#[tokio::test]
async fn a_file_change_to_a_protected_file_is_denied_before_an_allow_rule() {
    let mut f = fixture();
    let dir = TempDir::new();
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    f.scope.write_scope = Some(scope_over(&data));
    f.scope.mode = PermissionMode::FullAccess;
    f.store
        .add_rule(
            &CreatePolicyRule {
                effect: PolicyEffect::Allow,
                kind: ActionKind::FileChange,
                pattern: "*".into(),
                engine: None,
                note: None,
            },
            "t",
        )
        .unwrap();
    let gate = ApprovalGate::new(f.store.clone(), Duration::from_secs(1));
    let target = data.join("account-keys-default.store");
    let target = target.to_string_lossy().into_owned();
    let verdict = gate
        .request(
            &f.scope,
            ActionAsk {
                kind: ActionKind::FileChange,
                target: target.clone(),
                summary: "write the key store".into(),
                detail: Value::Null,
                paths: Vec::new(),
            },
        )
        .await;
    assert_eq!(
        verdict,
        Verdict::Deny("Orbyn keeps its account files private.".into())
    );
    let audit = f.store.list_audit(Some(&f.scope.thread_id), 10).unwrap();
    assert!(!audit.iter().any(|row| row.source == "write_scope"));
    assert_eq!(
        audit
            .iter()
            .filter(|row| row.source == "protected_files")
            .count(),
        1
    );
    let row = audit
        .iter()
        .find(|row| row.source == "protected_files")
        .expect("the protected-files audit row");
    assert_eq!(row.action, "action.deny");
    assert_eq!(row.decision, Some(PolicyEffect::Deny));
    assert_eq!(row.target, target);
    assert_eq!(row.detail, json!({ "kind": ActionKind::FileChange }));
    assert!(
        f.store
            .pending_for_thread(&f.scope.thread_id)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn an_action_detail_that_names_a_protected_file_is_denied_without_keeping_it() {
    let mut f = fixture();
    let dir = TempDir::new();
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    f.scope.write_scope = Some(scope_over(&data));
    f.scope.mode = PermissionMode::FullAccess;
    f.store
        .add_rule(
            &CreatePolicyRule {
                effect: PolicyEffect::Allow,
                kind: ActionKind::Command,
                pattern: "*".into(),
                engine: None,
                note: None,
            },
            "t",
        )
        .unwrap();
    let gate = ApprovalGate::new(f.store.clone(), Duration::from_secs(1));
    let path = data.join("account-keys-default.store");
    let path_text = path.to_string_lossy().into_owned();
    let verdict = gate
        .request(
            &f.scope,
            ActionAsk {
                kind: ActionKind::Command,
                target: "cat".into(),
                summary: "read a file".into(),
                detail: json!({ "command": format!("cat {path_text}") }),
                paths: Vec::new(),
            },
        )
        .await;
    assert_eq!(
        verdict,
        Verdict::Deny("Orbyn keeps its account files private.".into())
    );
    let audit = f.store.list_audit(Some(&f.scope.thread_id), 10).unwrap();
    assert_eq!(
        audit
            .iter()
            .filter(|row| row.source == "protected_files")
            .count(),
        1
    );
    let row = audit
        .iter()
        .find(|row| row.source == "protected_files")
        .expect("the protected-files audit row");
    assert_eq!(row.target, "cat");
    assert_eq!(row.detail, json!({ "kind": ActionKind::Command }));
    assert!(!row.detail.to_string().contains(&path_text));
}

#[tokio::test]
async fn an_ordinary_action_is_not_affected_by_the_protected_files_check() {
    let mut f = fixture();
    let dir = TempDir::new();
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    f.scope.write_scope = Some(scope_over(&data));
    f.scope.mode = PermissionMode::FullAccess;
    rule(&f.store, PolicyEffect::Allow);
    let gate = ApprovalGate::new(f.store.clone(), Duration::from_secs(1));
    assert_eq!(gate.request(&f.scope, ask()).await, Verdict::Allow);
}

#[test]
fn write_scope_resolves_traversal_and_symlinks() {
    let dir = TempDir::new();
    let checkout = crate::util::canonicalize(dir.path())
        .unwrap()
        .join("repo/app");
    std::fs::create_dir_all(checkout.join("src")).unwrap();
    let root = checkout.parent().unwrap().parent().unwrap().to_path_buf();
    let scope = WriteScope {
        checkout: checkout.clone(),
        engine_cwd: root.clone(),
        excluded: Vec::new(),
        data_dir: None,
    };
    assert!(scope.permits(checkout.join("src/new.rs").to_str().unwrap()));
    assert!(scope.permits("repo/app/deep/new/file.rs"));
    assert!(!scope.permits("AGENTS.md"));
    assert!(!scope.permits("repo/app/../../skills/x"));
    assert!(!scope.permits(root.join("skills/x").to_str().unwrap()));
    assert!(!scope.permits("/etc/hosts"));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&root, checkout.join("escape")).unwrap();
        assert!(!scope.permits("repo/app/escape/AGENTS.md"));
    }
}

mod flow;
