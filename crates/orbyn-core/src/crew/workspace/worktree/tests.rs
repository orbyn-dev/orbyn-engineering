use super::*;
use crate::CoreConfig;
use crate::store::NewProject;
use crate::testing::TempDir;
use std::process::Command;

fn init_git(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    let run = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?} failed: {out:?}");
    };
    run(&["init", "-q", "-b", "main"]);
    run(&["config", "user.email", "test@example.com"]);
    run(&["config", "user.name", "Test"]);
    run(&["config", "commit.gpgsign", "false"]);
    std::fs::write(dir.join("README.md"), "# demo\n").unwrap();
    run(&["add", "."]);
    run(&["commit", "-q", "-m", "initial"]);
}

#[test]
fn resolve_nested_target_repo_extracts_single_nested_git_root_and_strips_prefix() {
    let dir = TempDir::new();
    let outer = dir.path().join("workspace");
    let nested_a = outer.join("repo").join("app-a");
    let nested_b = outer.join("repo").join("app-b");
    let non_git = outer.join("repo").join("plain");
    std::fs::create_dir_all(nested_a.join(".git")).unwrap();
    std::fs::create_dir_all(nested_b.join(".git")).unwrap();
    std::fs::create_dir_all(&non_git).unwrap();

    let (root, stripped) = resolve_nested_target_repo(
        &outer,
        &[
            "repo/app-a/crates/core/**".to_owned(),
            "repo/app-a/Cargo.toml".to_owned(),
        ],
    )
    .expect("single nested git repo must resolve");
    assert_eq!(root, crate::util::canonicalize(&nested_a).unwrap());
    assert_eq!(
        stripped,
        vec!["crates/core/**".to_owned(), "Cargo.toml".to_owned()]
    );

    // Bare repo/<slug> and repo/<slug>/** map to "**".
    let (_, bare) = resolve_nested_target_repo(&outer, &["repo/app-a".to_owned()]).unwrap();
    assert_eq!(bare, vec!["**".to_owned()]);
    let (_, glob_all) = resolve_nested_target_repo(&outer, &["repo/app-a/**".to_owned()]).unwrap();
    assert_eq!(glob_all, vec!["**".to_owned()]);

    // A `.git` file (gitdir pointer / linked worktree) is rejected so it cannot escape.
    let linked = outer.join("repo").join("linked-wt");
    std::fs::create_dir_all(&linked).unwrap();
    std::fs::write(
        linked.join(".git"),
        "gitdir: /outside/repo/.git/worktrees/x\n",
    )
    .unwrap();
    assert!(resolve_nested_target_repo(&outer, &["repo/linked-wt/src/**".to_owned()]).is_none());

    // Mixed outer + nested, multi-repo, traversal, or non-git all return None.
    assert!(resolve_nested_target_repo(&outer, &[]).is_none());
    assert!(
        resolve_nested_target_repo(
            &outer,
            &["repo/app-a/src/**".to_owned(), "AGENTS.md".to_owned()]
        )
        .is_none()
    );
    assert!(
        resolve_nested_target_repo(
            &outer,
            &[
                "repo/app-a/src/**".to_owned(),
                "repo/app-b/src/**".to_owned()
            ]
        )
        .is_none()
    );
    assert!(resolve_nested_target_repo(&outer, &["repo/app-a/../outside/x".to_owned()]).is_none());
    assert!(resolve_nested_target_repo(&outer, &["repo/plain/a.txt".to_owned()]).is_none());
}

#[tokio::test]
async fn crew_bot_worktree_uses_nested_repo_wt_and_respects_untrusted_nested_registration() {
    let dir = TempDir::new();
    let outer = dir.path().join("outer-skills");
    init_git(&outer);
    let nested = outer.join("repo").join("target-app");
    init_git(&nested);

    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = "orbyn-test-no-such-claude".into();
    config.engines.codex_program = "orbyn-test-no-such-codex".into();
    config.engines.known_engine_ids = Some(Vec::new());
    config.crew_preview = true;
    let core = std::sync::Arc::new(Core::open(config).unwrap());

    let outer_proj = core
        .store
        .add_project(NewProject {
            path: outer.to_string_lossy().as_ref(),
            name: "outer-skills",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&outer_proj.id, "test").unwrap();

    // 1. Scoped owned_paths inside repo/target-app create target-app-wt/crew-bot-build-<hash>
    //    and strip the repo/target-app/ prefix.
    let (wt, scoped) = core
        .crew_bot_worktree(
            &outer_proj.id,
            "thread-1",
            "build",
            &["repo/target-app/src/**".to_owned()],
            None,
        )
        .await
        .unwrap()
        .expect("nested repo worktree created");
    assert!(
        wt.path.contains("target-app-wt"),
        "worktree must live under target-app-wt, got {}",
        wt.path
    );
    assert_eq!(scoped, vec!["src/**".to_owned()]);

    // 1b. A second parent thread delegating to the same bot gets its own distinct worktree and branch.
    let (wt2, scoped2) = core
        .crew_bot_worktree(&outer_proj.id, "thread-2", "build", &[], Some("target-app"))
        .await
        .unwrap()
        .expect("explicit target_repo worktree created");
    assert!(
        wt2.path.contains("target-app-wt"),
        "explicit target_repo worktree must live under target-app-wt, got {}",
        wt2.path
    );
    assert_ne!(wt.path, wt2.path, "two threads must not share one worktree");
    assert_ne!(
        wt.branch, wt2.branch,
        "two threads must not share one branch"
    );
    assert!(scoped2.is_empty());

    // 2. If nested repo is registered as its own untrusted project, fail closed.
    let _nested_untrusted = core
        .store
        .add_project(NewProject {
            path: nested.to_string_lossy().as_ref(),
            name: "target-app",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let err = core
        .crew_bot_worktree(
            &outer_proj.id,
            "thread-1",
            "build",
            &["repo/target-app/src/**".to_owned()],
            None,
        )
        .await
        .unwrap_err();
    assert!(err.contains("not trusted"), "expected trust refusal: {err}");
    let err_explicit = core
        .crew_bot_worktree(&outer_proj.id, "thread-1", "build", &[], Some("target-app"))
        .await
        .unwrap_err();
    assert!(
        err_explicit.contains("not trusted"),
        "expected trust refusal for explicit target_repo: {err_explicit}"
    );

    core.runs.shutdown().await;
}

#[test]
fn bot_worktree_purpose_scopes_per_thread_and_avoids_punctuation_or_truncation_collisions() {
    let t1_build = bot_worktree_purpose("thread-1", "build").unwrap();
    let t1_build_repeat = bot_worktree_purpose("thread-1", "build").unwrap();
    let t2_build = bot_worktree_purpose("thread-2", "build").unwrap();
    assert_eq!(t1_build, t1_build_repeat);
    assert_ne!(t1_build, t2_build);

    let underscore = bot_worktree_purpose("thread-1", "bot_a").unwrap();
    let hyphen = bot_worktree_purpose("thread-1", "bot-a").unwrap();
    assert_ne!(underscore, hyphen);

    let long_a = bot_worktree_purpose("thread-1", &"a".repeat(60)).unwrap();
    let long_b = bot_worktree_purpose("thread-1", &format!("{}b", "a".repeat(59))).unwrap();
    assert_ne!(long_a, long_b);

    for p in [&t1_build, &t2_build, &underscore, &hyphen, &long_a, &long_b] {
        assert!(git::valid_purpose(p), "invalid purpose: {p}");
        assert!(p.len() <= git::MAX_PURPOSE_CHARS, "too long: {p}");
    }
}

#[test]
fn resolve_explicit_target_repo_handles_slug_prefix_empty_paths_and_conflicts() {
    let dir = TempDir::new();
    let outer = dir.path().join("workspace");
    let app_a = outer.join("repo").join("app-a");
    let app_b = outer.join("repo").join("app-b");
    std::fs::create_dir_all(app_a.join(".git")).unwrap();
    std::fs::create_dir_all(app_b.join(".git")).unwrap();

    // Bare slug + empty owned_paths
    let (root, scoped) = resolve_explicit_target_repo(&outer, "app-a", &[]).unwrap();
    assert_eq!(root, crate::util::canonicalize(&app_a).unwrap());
    assert!(scoped.is_empty());

    // Prefixed `repo/app-a` + repo-relative owned_paths
    let (root2, scoped2) =
        resolve_explicit_target_repo(&outer, "repo/app-a", &["src/**".to_owned()]).unwrap();
    assert_eq!(root2, root);
    assert_eq!(scoped2, vec!["src/**".to_owned()]);

    // Prefixed owned_paths matching target_repo get stripped cleanly
    let (_, scoped3) =
        resolve_explicit_target_repo(&outer, "app-a", &["repo/app-a/crates/core/**".to_owned()])
            .unwrap();
    assert_eq!(scoped3, vec!["crates/core/**".to_owned()]);

    // Conflicting nested repo in owned_paths is rejected
    let err = resolve_explicit_target_repo(&outer, "app-a", &["repo/app-b/src/**".to_owned()])
        .unwrap_err();
    assert!(err.contains("conflicts with target_repo"), "{err}");

    // Traversal and invalid slugs are rejected
    assert!(resolve_explicit_target_repo(&outer, "../outside", &[]).is_err());
    assert!(resolve_explicit_target_repo(&outer, "app-a/sub", &[]).is_err());
    assert!(resolve_explicit_target_repo(&outer, "missing", &[]).is_err());
}
