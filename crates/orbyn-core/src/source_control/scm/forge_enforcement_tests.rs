use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use orbyn_contracts::{
    ActionKind, ApprovalState, ForgeHostAccount, ForgeIdentityScope, ForgeProvider, GitAction,
    PolicyDecision, PolicyEffect, SetProjectForgeIdentity, UpsertForgeIdentityRule,
};
use orbyn_scm::forge::auth_context::with_token_resolver;
use serde_json::json;
use tokio::sync::Barrier;

use crate::app::{Core, CoreConfig};
use crate::error::CoreError;
use crate::governance::approvals::{ActionAsk, RunScope, WriteScope};
use crate::store::{Admission, NewApproval, NewProject, NewThread};

pub(in crate::source_control::scm) fn acct(
    host: &str,
    account: &str,
    active: bool,
    available: bool,
) -> ForgeHostAccount {
    ForgeHostAccount {
        host: host.into(),
        account: account.into(),
        active,
        available,
    }
}

fn seed_github(core: &Core, host_accounts: Vec<ForgeHostAccount>) {
    let accounts = host_accounts
        .iter()
        .filter(|a| a.available)
        .map(|a| a.account.clone())
        .collect();
    let signed_in = host_accounts.iter().any(|a| a.available);
    core.seed_forges_for_test(vec![orbyn_contracts::ForgeStatus {
        id: "github".into(),
        name: "GitHub".into(),
        program: Some("gh".into()),
        installed: true,
        version: Some("gh version 2.60.0".into()),
        signed_in,
        enabled: true,
        accounts,
        host_accounts,
        viewer: None,
        problem: None,
    }]);
}

fn add_project(core: &Core, dir: &Path, name: &str, remote: &str) -> String {
    let repo = dir.join(name);
    std::fs::create_dir_all(&repo).unwrap();
    for args in [
        &["init", "-q"][..],
        &["config", "user.email", "t@example.com"],
        &["config", "user.name", "T"],
        &["remote", "add", "origin", remote],
    ] {
        assert!(
            Command::new("git")
                .args(args)
                .current_dir(&repo)
                .status()
                .unwrap()
                .success()
        );
    }
    let p = core
        .store
        .add_project(NewProject {
            path: repo.to_str().unwrap(),
            name,
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&p.id, "tester").unwrap();
    p.id
}

fn setup(dir: &Path, name: &str, remote: &str) -> (Core, String, String) {
    let mut cfg = CoreConfig::new(dir.join("data"), "http://127.0.0.1:1".into());
    cfg.engines.lookup_latest = false;
    let core = Core::open(cfg).unwrap();
    let pid = add_project(&core, dir, name, remote);
    let t = core
        .store
        .create_thread(NewThread {
            project_id: pid.clone(),
            title: "t".into(),
            engine: "claude".into(),
            model: None,
            cwd: dir.join(name).to_str().unwrap().into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    (core, pid, t.id)
}

async fn pin_repo(core: &Core, pid: &str, account: &str) {
    let req = SetProjectForgeIdentity {
        account: Some(account.into()),
        origin_id: None,
    };
    core.set_project_forge_identity(pid, &req, "tester")
        .await
        .unwrap();
}

fn add_approval(core: &Core, run_id: &str, detail: serde_json::Value) -> String {
    let id = format!("appr-{}", crate::util::new_id());
    let decision = PolicyDecision {
        effect: PolicyEffect::Ask,
        rule_id: None,
        source: "policy".into(),
        reason: "confirm".into(),
    };
    core.store
        .create_approval(NewApproval {
            id: id.clone(),
            run_id: run_id.into(),
            engine: "claude".into(),
            kind: ActionKind::Command,
            target: "git push origin main".into(),
            summary: "git push origin main".into(),
            detail,
            decision,
            via: None,
        })
        .unwrap();
    id
}

fn pending_for_thread(core: &Core, thread_id: &str) -> String {
    let run = core
        .store
        .admit_run(Admission {
            thread_id,
            prompt: "hi",
            actor: "tester",
        })
        .unwrap();
    add_approval(core, &run.id, json!({}))
}

#[tokio::test]
async fn simultaneous_github_writes_isolate_accounts_and_tokens() {
    let dir = crate::testing::TempDir::new();
    let (core, proj_a, _) = setup(dir.path(), "repo-1", "https://github.com/org-a/repo-1.git");
    let proj_b = add_project(
        &core,
        dir.path(),
        "repo-2",
        "https://github.com/org-b/repo-2.git",
    );
    seed_github(
        &core,
        vec![
            acct("github.com", "acct-red", true, true),
            acct("github.com", "acct-blue", false, true),
        ],
    );
    pin_repo(&core, &proj_a, "acct-red").await;
    pin_repo(&core, &proj_b, "acct-blue").await;
    let resolver = Arc::new(|host: &str, account: &str| match (host, account) {
        ("github.com", "acct-red") => Ok("gho_synth_red_111111111111".into()),
        ("github.com", "acct-blue") => Ok("gho_synth_blue_222222222222".into()),
        _ => Err(CoreError::PolicyDenied("unknown".into())),
    });
    let barrier = Arc::new(Barrier::new(2));
    let (a, b) = tokio::join!(
        with_token_resolver(resolver.clone(), async {
            barrier.wait().await;
            core.enforce_project_forge_write(&proj_a, None).await
        }),
        with_token_resolver(resolver, async {
            barrier.wait().await;
            core.enforce_project_forge_write(&proj_b, None).await
        }),
    );
    let (a, b) = (a.unwrap().unwrap(), b.unwrap().unwrap());
    assert_eq!(
        (a.account.as_str(), a.token.expose()),
        ("acct-red", "gho_synth_red_111111111111")
    );
    assert_eq!(
        (b.account.as_str(), b.token.expose()),
        ("acct-blue", "gho_synth_blue_222222222222")
    );
}

#[tokio::test]
async fn revoked_token_during_dispatch_blocks_write_and_invalidates_pending_approval() {
    let dir = crate::testing::TempDir::new();
    let (core, pid, tid) = setup(dir.path(), "repo-1", "https://github.com/org-a/repo-1.git");
    seed_github(&core, vec![acct("github.com", "acct-red", true, true)]);
    let appr = pending_for_thread(&core, &tid);
    let resolver = Arc::new(|_: &str, _: &str| Err(CoreError::PolicyDenied("revoked".into())));
    let err = with_token_resolver(resolver, core.enforce_project_forge_write(&pid, None))
        .await
        .unwrap_err();
    assert!(matches!(err, CoreError::PolicyDenied(_)));
    assert_eq!(
        core.store.approval(&appr).unwrap().state,
        ApprovalState::Expired
    );
}

#[tokio::test]
async fn revoked_repo_pin_with_valid_owner_fails_closed_without_fallback() {
    let dir = crate::testing::TempDir::new();
    let (core, pid, _) = setup(dir.path(), "repo-1", "https://github.com/org-a/repo-1.git");
    seed_github(
        &core,
        vec![
            acct("github.com", "acct-owner", true, true),
            acct("github.com", "acct-revoked", false, false),
        ],
    );
    let owner_rule = UpsertForgeIdentityRule {
        provider: ForgeProvider::Github,
        host: "github.com".into(),
        scope: ForgeIdentityScope::Owner,
        target: "org-a".into(),
        account: "acct-owner".into(),
        origin_id: None,
    };
    core.upsert_forge_identity_rule(&owner_rule, "tester")
        .unwrap();
    pin_repo(&core, &pid, "acct-revoked").await;
    assert!(matches!(
        core.enforce_project_forge_write(&pid, None)
            .await
            .unwrap_err(),
        CoreError::PolicyDenied(_)
    ));
}

#[tokio::test]
async fn missing_mapping_and_remote_drift_block_and_invalidate_approvals() {
    let dir = crate::testing::TempDir::new();
    let (core, pid, tid) = setup(dir.path(), "repo-1", "https://github.com/org-a/repo-1.git");
    seed_github(
        &core,
        vec![
            acct("github.com", "acct-red", true, true),
            acct("github.com", "acct-blue", false, true),
        ],
    );
    assert!(matches!(
        core.enforce_project_forge_write(&pid, None)
            .await
            .unwrap_err(),
        CoreError::PolicyDenied(_)
    ));

    let repo_dir = dir.path().join("repo-1");
    std::fs::write(repo_dir.join("hello.txt"), "hi\n").unwrap();
    let commit = GitAction {
        commit_message: Some("local".into()),
        push: false,
        pull_request: None,
        repo_id: None,
    };
    assert!(
        core.git_action(&tid, &commit, "tester")
            .await
            .unwrap()
            .phases[0]
            .ok
    );

    pin_repo(&core, &pid, "acct-red").await;
    let appr = pending_for_thread(&core, &tid);
    let set_url = [
        "remote",
        "set-url",
        "origin",
        "https://github.com/org-a/repo-1",
    ];
    assert!(
        Command::new("git")
            .args(set_url)
            .current_dir(&repo_dir)
            .status()
            .unwrap()
            .success()
    );
    assert!(matches!(
        core.enforce_project_forge_write(&pid, None)
            .await
            .unwrap_err(),
        CoreError::SettingsConflict
    ));
    assert_eq!(
        core.store.approval(&appr).unwrap().state,
        ApprovalState::Expired
    );
}

#[tokio::test]
async fn scm_approval_populates_forge_identity_detail_and_rule_change_invalidates_it() {
    let dir = crate::testing::TempDir::new();
    let (core, pid, tid) = setup(dir.path(), "repo-1", "https://github.com/org-a/repo-1.git");
    seed_github(&core, vec![acct("github.com", "acct-red", true, true)]);
    pin_repo(&core, &pid, "acct-red").await;
    let run = core
        .store
        .admit_run(Admission {
            thread_id: &tid,
            prompt: "hi",
            actor: "tester",
        })
        .unwrap();
    let repo_dir = dir.path().join("repo-1");
    let ws = WriteScope {
        checkout: repo_dir.clone(),
        engine_cwd: repo_dir,
        excluded: Vec::new(),
        data_dir: None,
    };
    let scope = RunScope {
        run_id: run.id.clone(),
        thread_id: tid,
        project_id: pid,
        engine: "claude".into(),
        family: "claude".into(),
        write_scope: Some(ws),
        mode: orbyn_contracts::PermissionMode::Supervised,
    };
    let ask = ActionAsk {
        kind: ActionKind::Command,
        target: "git push origin main".into(),
        summary: "Push".into(),
        detail: json!({}),
        paths: Vec::new(),
    };
    let mut detail = ask.detail.clone();
    let seeded_status = orbyn_contracts::ForgeStatus {
        id: "github".into(),
        name: "GitHub".into(),
        program: Some("gh".into()),
        installed: true,
        version: Some("gh version 2.60.0".into()),
        signed_in: true,
        enabled: true,
        accounts: vec!["acct-red".into()],
        host_accounts: vec![acct("github.com", "acct-red", true, true)],
        viewer: None,
        problem: None,
    };
    super::enrich_scm_approval_detail_with_status(
        &core.store,
        &scope,
        &ask,
        &mut detail,
        Some(&seeded_status),
    )
    .await;
    assert_eq!(detail["forge_identity"]["host"], "github.com");
    assert_eq!(detail["forge_identity"]["repository"], "org-a/repo-1");
    assert_eq!(detail["forge_identity"]["account"], "acct-red");
    assert_eq!(detail["forge_identity"]["status"], "ready");
    assert_eq!(detail["forge_identity"]["rule_scope"], "repository");
    assert_eq!(detail["forge_identity"]["rule_target"], "org-a/repo-1");
    assert_eq!(
        detail["forge_identity"]["available_accounts"],
        json!(["acct-red"])
    );

    let appr = add_approval(&core, &run.id, detail);
    // Non-SCM approval must remain untouched when a forge identity rule changes.
    let non_scm_id = format!("appr-{}", crate::util::new_id());
    core.store
        .create_approval(NewApproval {
            id: non_scm_id.clone(),
            run_id: run.id.clone(),
            engine: "claude".into(),
            kind: ActionKind::FileChange,
            target: "README.md".into(),
            summary: "Edit file".into(),
            detail: json!({}),
            decision: PolicyDecision {
                effect: PolicyEffect::Ask,
                rule_id: None,
                source: "policy".into(),
                reason: "confirm".into(),
            },
            via: None,
        })
        .unwrap();
    let rule = UpsertForgeIdentityRule {
        provider: ForgeProvider::Github,
        host: "github.com".into(),
        scope: ForgeIdentityScope::HostDefault,
        target: "*".into(),
        account: "acct-red".into(),
        origin_id: None,
    };
    core.upsert_forge_identity_rule(&rule, "tester").unwrap();
    assert_eq!(
        core.store.approval(&appr).unwrap().state,
        ApprovalState::Expired
    );
    assert_eq!(
        core.store.approval(&non_scm_id).unwrap().state,
        ApprovalState::Pending
    );
}

#[tokio::test]
async fn merge_pull_applies_remove_agent_credits_setting_and_option() {
    use std::collections::BTreeMap;

    use orbyn_contracts::MergePull;

    let dir = crate::testing::TempDir::new();
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    let core = Core::open(config).unwrap();
    let project_id = add_project(
        &core,
        dir.path(),
        "forgejo-repo",
        "https://codeberg.org/org/repo.git",
    );
    let cwd = dir
        .path()
        .join("forgejo-repo")
        .to_string_lossy()
        .into_owned();
    let thread = core
        .store
        .create_thread(NewThread {
            project_id: project_id.clone(),
            title: "t".into(),
            engine: "fake".into(),
            model: None,
            cwd,
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let opts = |own: Option<bool>| MergePull {
        method: "squash".into(),
        auto: false,
        delete_branch: false,
        subject: None,
        body: None,
        strip_credits: false,
        remove_agent_credits: own,
        expected_head: None,
    };

    let mut prefs = BTreeMap::from([("remove_agent_credits_on_merge".into(), json!(true))]);
    core.set_preferences(Some(&project_id), &prefs).unwrap();
    let err_from_pref = core
        .merge_pull(&thread.id, 1, &opts(None), "tester")
        .await
        .unwrap_err();
    assert!(
        err_from_pref
            .to_string()
            .contains("merge with these options"),
        "merge_pull must apply remove_agent_credits_on_merge preference, got: {err_from_pref}"
    );

    prefs.insert("remove_agent_credits_on_merge".into(), json!(false));
    core.set_preferences(Some(&project_id), &prefs).unwrap();
    let err_from_opt = core
        .merge_pull(&thread.id, 1, &opts(Some(true)), "tester")
        .await
        .unwrap_err();
    assert!(
        err_from_opt
            .to_string()
            .contains("merge with these options"),
        "merge_pull must apply options.remove_agent_credits, got: {err_from_opt}"
    );
}
