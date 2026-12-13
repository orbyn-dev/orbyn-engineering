use super::*;
use crate::source_control::forge::{
    merge, process::GT_AVAILABLE, with_crew_fixture, with_crew_input_fixture,
};
use crate::testing::{TempDir, run_git};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

const HEAD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const OTHER: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const REPO: &str = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
const PROJECT: &str = "11111111-2222-3333-4444-555555555555";

fn options(head: &str) -> MergePull {
    serde_json::from_value(json!({"method":"merge","expected_head":head})).unwrap()
}
fn checkout(remote: &str) -> TempDir {
    let folder = TempDir::new();
    run_git(folder.path(), &["init", "-q"]);
    run_git(folder.path(), &["remote", "add", "origin", remote]);
    folder
}

/// Only a disposable local instance, an exact checkout and an explicit
/// fixture SHA may run this one-shot mutation. Never derive the SHA to merge.
#[tokio::test]
#[ignore = "requires disposable local Forgejo PR 3"]
async fn forgejo_loopback_guarded_merge() {
    let cwd = std::path::PathBuf::from(std::env::var_os("ORBYN_FORGEJO_FIXTURE_CWD").unwrap());
    let expected = std::env::var("ORBYN_FORGEJO_MERGE_HEAD").unwrap();
    assert!(is_commit(&expected));
    let repo = Repository::open(&cwd).await.unwrap();
    assert!(matches!(
        repo.browser_url(3).as_str(),
        "https://127.0.0.1:39421/devfixture/invoice/pulls/3"
            | "https://127.0.0.1:39422/devfixture/invoice/pulls/3"
    ));
    let stale = if expected == OTHER { HEAD } else { OTHER };
    assert!(matches!(
        merge_forgejo(&cwd, 3, &options(stale), None).await,
        Err(CoreError::PullHeadChanged)
    ));
    merge_forgejo(&cwd, 3, &options(&expected), None)
        .await
        .unwrap();
    assert_eq!(repo.pull(3).await.unwrap()["merged"], true);
}

#[tokio::test]
async fn azure_requires_one_matching_patch_route_and_checks_completion() {
    let dir = checkout("https://dev.azure.com/org/p/_git/r");
    for case in ["ambiguous", "moved", "wrong-repo", "pending", "complete"] {
        let patches = Arc::new(AtomicUsize::new(0));
        let writes = patches.clone();
        let fixture = Arc::new(move |forge: Forge, _: &Path, args: &[&str]| {
            assert_eq!(forge, Forge::Azure);
            let repository = json!({"id":REPO,"name":"r","project":{"id":PROJECT,"name":"p"}});
            if args.contains(&"repositories") {
                return Ok(repository.to_string());
            }
            let mut row = json!({"pullRequestId":5,"repository":repository,"status":"active","sourceRefName":"refs/heads/fix","targetRefName":"refs/heads/main","lastMergeSourceCommit":{"commitId":HEAD}});
            if args.contains(&"pullRequests") && args.contains(&"GET") {
                match case {
                    "ambiguous" => return Ok(json!({"value":[row]}).to_string()),
                    "moved" => row["lastMergeSourceCommit"]["commitId"] = json!(OTHER),
                    "wrong-repo" => row["repository"]["id"] = json!(PROJECT),
                    _ => {}
                }
            } else if args.contains(&"PATCH") {
                assert!(args.contains(&"pullRequests") && args.contains(&"pullRequestId=5"));
                let body = args.windows(2).find(|pair| pair[0] == "--in-file").unwrap()[1];
                let payload: Value = serde_json::from_slice(&std::fs::read(body).unwrap()).unwrap();
                assert_eq!(payload["lastMergeSourceCommit"]["commitId"], HEAD);
                assert_eq!(payload["completionOptions"]["bypassPolicy"], false);
                assert_eq!(
                    payload["completionOptions"]["mergeStrategy"],
                    "noFastForward"
                );
                writes.fetch_add(1, Ordering::SeqCst);
            } else {
                assert!(args.starts_with(&["repos", "pr", "show"]));
            }
            if writes.load(Ordering::SeqCst) > 0 && case == "complete" {
                row["status"] = json!("completed");
                row["lastMergeCommit"] = json!({"commitId":OTHER});
            }
            Ok(row.to_string())
        });
        let result =
            with_crew_fixture(fixture, merge(Forge::Azure, dir.path(), 5, &options(HEAD))).await;
        assert_eq!(result.is_ok(), case == "complete", "{case}: {result:?}");
        if case == "moved" {
            assert!(matches!(result, Err(CoreError::PullHeadChanged)));
        }
        assert_eq!(
            patches.load(Ordering::SeqCst),
            usize::from(matches!(case, "pending" | "complete"))
        );
    }
}

#[tokio::test]
async fn gt_merge_pins_head_and_requires_a_final_commit() {
    let dir = checkout("https://codeberg.org/org/repo.git");
    for outcome in ["moved", "pending", "done"] {
        let posts = Arc::new(AtomicUsize::new(0));
        let writes = posts.clone();
        let fixture = Arc::new(
            move |forge: Forge, _: &Path, args: &[&str], input: Option<&str>| {
                assert_eq!(forge, Forge::Forgejo);
                if args == ["--version"] {
                    return Ok("gt version 2.1.0".into());
                }
                if args.starts_with(&["auth", "status"]) {
                    return Ok(json!([{"host":"https://codeberg.org","user":"ada","active":true,"credential_available":true}]).to_string());
                }
                assert!(args.contains(&"ada"));
                if args.contains(&"POST") {
                    assert_eq!(
                        args.last(),
                        Some(&"https://codeberg.org/api/v1/repos/org/repo/pulls/5/merge")
                    );
                    let body: Value = serde_json::from_str(input.unwrap()).unwrap();
                    assert_eq!(body["head_commit_id"], HEAD);
                    assert_eq!(body["Do"], "merge");
                    assert_eq!(body["force_merge"], false);
                    assert_eq!(body["merge_when_checks_succeed"], false);
                    writes.fetch_add(1, Ordering::SeqCst);
                    if outcome == "moved" {
                        return Err(CoreError::Git("Conflict".into()));
                    }
                    return Ok(String::new());
                }
                assert!(args.contains(&"GET"));
                if args
                    .last()
                    .is_some_and(|url| url.contains("/issues/5/dependencies"))
                {
                    return Ok("[]".into());
                }
                let after = writes.load(Ordering::SeqCst) > 0;
                let done = after && outcome == "done";
                Ok(json!({"number":5,"html_url":"https://codeberg.org/org/repo/pulls/5","state":if done{"closed"}else{"open"},"merged":done,"head":{"sha":if after && outcome=="moved"{OTHER}else{HEAD}},"base":{"ref":"main"},"merge_commit_sha":OTHER}).to_string())
            },
        );
        let result = GT_AVAILABLE
            .scope(
                true,
                with_crew_input_fixture(
                    fixture,
                    merge(Forge::Forgejo, dir.path(), 5, &options(HEAD)),
                ),
            )
            .await;
        assert_eq!(result.is_ok(), outcome == "done", "{outcome}: {result:?}");
        if outcome == "moved" {
            assert!(matches!(result, Err(CoreError::PullHeadChanged)));
        }
        assert_eq!(posts.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn guarded_merge_never_falls_back_to_tea_after_logout() {
    let dir = checkout("https://codeberg.org/org/repo.git");
    for installed in [false, true] {
        let result = GT_AVAILABLE
            .scope(
                installed,
                with_crew_fixture(
                    Arc::new(|_, _, args| {
                        if args == ["--version"] {
                            return Ok("gt version 2.1.0".into());
                        }
                        assert!(
                            args.starts_with(&["auth", "status"]),
                            "unexpected fallback to tea"
                        );
                        Ok("[]".into())
                    }),
                    merge(Forge::Forgejo, dir.path(), 5, &options(HEAD)),
                ),
            )
            .await;
        assert!(result.is_err());
    }
}

#[tokio::test]
async fn branch_update_confirms_both_parents_and_never_writes_to_forks() {
    const NEW: &str = "cccccccccccccccccccccccccccccccccccccccc";
    let dir = checkout("https://codeberg.org/org/repo.git");
    for case in ["fork", "unrelated", "confirmed"] {
        let posts = Arc::new(AtomicUsize::new(0));
        let writes = posts.clone();
        let fixture = Arc::new(move |_: Forge, _: &Path, args: &[&str]| {
            if args == ["--version"] {
                return Ok("gt version 2.1.0".into());
            }
            if args.starts_with(&["auth", "status"]) {
                return Ok(json!([{"host":"https://codeberg.org","user":"ada","active":true,"credential_available":true}]).to_string());
            }
            let url = args.last().unwrap();
            if args.contains(&"POST") {
                assert!(url.ends_with("/repos/org/repo/pulls/5/update?style=merge"));
                writes.fetch_add(1, Ordering::SeqCst);
                return Ok(String::new());
            }
            if url.ends_with(&format!("git/commits/{NEW}?files=false")) {
                let second = if case == "unrelated" { HEAD } else { OTHER };
                return Ok(json!({"sha":NEW,"parents":[{"sha":HEAD},{"sha":second}]}).to_string());
            }
            assert!(url.ends_with("/repos/org/repo/pulls/5"));
            let base = json!({"id":6,"full_name":"org/repo","permissions":{"push":true}});
            let mut source = base.clone();
            if case == "fork" {
                source["id"] = json!(7);
            }
            let sha = if writes.load(Ordering::SeqCst) > 0 {
                NEW
            } else {
                HEAD
            };
            Ok(json!({"number":5,"html_url":"https://codeberg.org/org/repo/pulls/5","state":"open","merged":false,"mergeable":true,
                "merge_base":HEAD,"head":{"sha":sha,"ref":"fix","repo":source},"base":{"ref":"main","sha":OTHER,"repo":base}}).to_string())
        });
        let result = GT_AVAILABLE
            .scope(
                true,
                with_crew_fixture(fixture, update_forgejo_branch(dir.path(), 5)),
            )
            .await;
        assert_eq!(result.is_ok(), case == "confirmed", "{case}: {result:?}");
        assert_eq!(posts.load(Ordering::SeqCst), usize::from(case != "fork"));
    }
}

/// Repeatable only in the disposable loopback fixture. Reuse our exact PR and
/// line note after an interruption. Never merge or publish a branch here.
#[tokio::test]
#[ignore = "requires disposable local Forgejo review-live branch and reviewfixture"]
async fn forgejo_loopback_review_lifecycle() {
    use crate::source_control::{
        forge,
        git::{git, text},
    };
    use orbyn_contracts::{AddPullComment, SetPullPeople};
    const SOURCE: &str = "review-live";
    const TITLE: &str = "Orbyn loopback review lifecycle";
    const BODY: &str = "Disposable review-live fixture";
    const NOTE: &str = "Orbyn loopback line review";
    let dir = std::env::var_os("ORBYN_FORGEJO_FIXTURE_CWD").unwrap();
    let cwd = Path::new(&dir);
    let origin = text(&git(cwd, &["remote", "get-url", "origin"]).await.unwrap());
    assert!(matches!(
        origin.as_str(),
        "https://127.0.0.1:39421/devfixture/invoice.git"
            | "https://127.0.0.1:39422/devfixture/invoice.git"
    ));
    let provider = forge::forge_of(cwd).await.unwrap();
    assert_eq!(provider, Forge::Forgejo);
    let api = Repository::open(cwd).await.unwrap();
    assert_eq!(api.user(), "devfixture");
    assert_eq!(
        forge::viewer(provider, cwd).await.as_deref(),
        Some("devfixture")
    );
    let head = text(
        &git(
            cwd,
            &[
                "rev-parse",
                "--verify",
                "refs/remotes/origin/review-live^{commit}",
            ],
        )
        .await
        .unwrap(),
    );
    let base = text(
        &git(
            cwd,
            &["rev-parse", "--verify", "refs/remotes/origin/main^{commit}"],
        )
        .await
        .unwrap(),
    );
    assert!(is_commit(&head) && is_commit(&base) && head != base);
    let existing = forge::list_pulls(
        provider,
        cwd,
        &forge::PullFilter {
            state: "all".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap()
    .into_iter()
    .filter(|p| p.head == SOURCE)
    .collect::<Vec<_>>();
    let url = match existing.as_slice() {
        [] => forge::create_pull(provider, cwd, SOURCE, TITLE, BODY, Some("main"))
            .await
            .unwrap(),
        [pull] if pull.title == TITLE && pull.base == "main" && pull.state != "merged" => {
            pull.url.clone()
        }
        _ => panic!("The review-live branch is already used by an unrelated or merged PR."),
    };
    let n = forge::number_from_url(&url).unwrap();
    assert_eq!(url, api.browser_url(n));
    let detail = forge::pull_detail(provider, cwd, n).await.unwrap();
    assert_eq!(detail.pull.title, TITLE);
    assert_eq!(detail.pull.author.as_deref(), Some("devfixture"));
    assert_eq!(detail.body, BODY);
    assert_eq!(detail.pull.url, url);
    assert_eq!(detail.pull.head, SOURCE);
    assert_eq!(detail.pull.base, "main");
    assert_eq!(detail.head_sha.as_ref(), Some(&head));
    assert_eq!(detail.base_sha.as_ref(), Some(&base));
    let repo = forge::crew::goals::repository(provider, cwd, &origin)
        .await
        .unwrap();
    if detail.pull.state == "closed" {
        forge::pull_action(provider, cwd, n, "reopen", SOURCE)
            .await
            .unwrap();
    }
    let proof = forge::crew::goals::receipt(&repo, cwd, n).await.unwrap();
    assert_eq!(proof.source, SOURCE);
    assert_eq!(proof.target, "main");
    assert_eq!(proof.head, head);
    assert_eq!(proof.base, base);
    assert!(proof.checks.is_empty());
    for (action, state) in [("close", "closed"), ("reopen", "open")] {
        forge::pull_action(provider, cwd, n, action, SOURCE)
            .await
            .unwrap();
        assert_eq!(
            forge::fetch_pull(provider, cwd, n).await.unwrap().state,
            state
        );
    }
    let requested = |detail: &orbyn_contracts::PullRequestDetail| {
        detail.reviewers.iter().any(|v| v == "reviewfixture")
    };
    if !requested(&forge::pull_detail(provider, cwd, n).await.unwrap()) {
        forge::set_reviewers(
            provider,
            cwd,
            n,
            &SetPullPeople {
                add: vec!["reviewfixture".into()],
                remove: vec![],
            },
        )
        .await
        .unwrap();
    }
    assert!(requested(
        &forge::pull_detail(provider, cwd, n).await.unwrap()
    ));
    let files = forge::pull_files(provider, cwd, n).await.unwrap();
    assert!(files.iter().any(|f| {
        f.path == "review.py"
            && f.patch
                .as_deref()
                .is_some_and(|p| p.contains("+def review()"))
    }));
    let noted = |conversation: &orbyn_contracts::PullConversation| {
        conversation.threads.iter().any(|t| {
            t.path.as_deref() == Some("review.py")
                && t.line == Some(2)
                && t.comments.iter().any(|c| c.body == NOTE)
        })
    };
    if !noted(&forge::conversation(provider, cwd, n).await.unwrap()) {
        forge::add_comment(
            provider,
            cwd,
            n,
            &AddPullComment {
                body: NOTE.into(),
                path: Some("review.py".into()),
                line: Some(2),
                expected_head: Some(head.clone()),
                reply_to: None,
            },
        )
        .await
        .unwrap();
    }
    assert!(noted(&forge::conversation(provider, cwd, n).await.unwrap()));
    assert!(matches!(
        merge_forgejo(cwd, n, &options(&base), None).await,
        Err(CoreError::PullHeadChanged)
    ));
    assert_eq!(
        forge::crew::goals::receipt(&repo, cwd, n)
            .await
            .unwrap()
            .head,
        head
    );
}

#[tokio::test]
async fn gt_merge_refuses_open_or_unverified_dependencies_without_merging() {
    let dir = checkout("https://codeberg.org/org/repo.git");
    for case in ["open", "open_no_number", "error", "not_found"] {
        let posts = Arc::new(AtomicUsize::new(0));
        let writes = posts.clone();
        let fixture = Arc::new(
            move |forge: Forge, _: &Path, args: &[&str], _input: Option<&str>| {
                assert_eq!(forge, Forge::Forgejo);
                if args == ["--version"] {
                    return Ok("gt version 2.1.0".into());
                }
                if args.starts_with(&["auth", "status"]) {
                    return Ok(json!([{"host":"https://codeberg.org","user":"ada","active":true,"credential_available":true}]).to_string());
                }
                let url = args.last().unwrap();
                if args.contains(&"POST") {
                    writes.fetch_add(1, Ordering::SeqCst);
                    return Ok(String::new());
                }
                if url.contains("/issues/5/dependencies") {
                    return match case {
                        "open" => Ok(json!([
                            {"number": 1, "state": "open"},
                            {"number": 2, "state": "open"},
                            {"number": 3, "state": "closed"}
                        ])
                        .to_string()),
                        "open_no_number" => Ok(json!([{"state": "open"}]).to_string()),
                        "error" => Err(CoreError::Git(
                            "Forgejo did not confirm the operation. Refresh before retrying."
                                .into(),
                        )),
                        "not_found" => Err(CoreError::NotFound("Forgejo resource".into())),
                        _ => unreachable!(),
                    };
                }
                let done = writes.load(Ordering::SeqCst) > 0;
                Ok(json!({
                    "number": 5,
                    "html_url": "https://codeberg.org/org/repo/pulls/5",
                    "state": if done { "closed" } else { "open" },
                    "merged": done,
                    "head": {"sha": HEAD},
                    "base": {"ref": "main"},
                    "merge_commit_sha": OTHER
                })
                .to_string())
            },
        );
        let result = GT_AVAILABLE
            .scope(
                true,
                with_crew_input_fixture(
                    fixture,
                    merge(Forge::Forgejo, dir.path(), 5, &options(HEAD)),
                ),
            )
            .await;
        match case {
            "open" => {
                assert!(
                    matches!(&result, Err(CoreError::Invalid(msg)) if msg.contains("#1, #2")),
                    "{case}: {result:?}"
                );
                assert_eq!(posts.load(Ordering::SeqCst), 0);
            }
            "open_no_number" => {
                assert!(
                    matches!(&result, Err(CoreError::Invalid(msg)) if msg.contains("Merge is blocked by an open dependency.")),
                    "{case}: {result:?}"
                );
                assert_eq!(posts.load(Ordering::SeqCst), 0);
            }
            "error" => {
                assert!(
                    matches!(&result, Err(CoreError::Git(msg)) if msg.contains("Could not verify pull request dependencies")),
                    "{case}: {result:?}"
                );
                assert_eq!(posts.load(Ordering::SeqCst), 0);
            }
            "not_found" => {
                assert!(result.is_ok(), "{case}: {result:?}");
                assert_eq!(posts.load(Ordering::SeqCst), 1);
            }
            _ => unreachable!(),
        }
    }
}

#[tokio::test]
async fn gt_merge_reconciles_lost_response_only_for_verified_merge() {
    let dir = checkout("https://codeberg.org/org/repo.git");
    for case in ["reconciled", "moved", "still_open", "missing_sha"] {
        let posts = Arc::new(AtomicUsize::new(0));
        let writes = posts.clone();
        let fixture = Arc::new(
            move |forge: Forge, _: &Path, args: &[&str], _input: Option<&str>| {
                assert_eq!(forge, Forge::Forgejo);
                if args == ["--version"] {
                    return Ok("gt version 2.1.0".into());
                }
                if args.starts_with(&["auth", "status"]) {
                    return Ok(json!([{"host":"https://codeberg.org","user":"ada","active":true,"credential_available":true}]).to_string());
                }
                let url = args.last().unwrap();
                if args.contains(&"POST") {
                    writes.fetch_add(1, Ordering::SeqCst);
                    return Err(CoreError::Git("connection reset".into()));
                }
                if url.contains("/issues/5/dependencies") {
                    return Ok("[]".into());
                }
                let after = writes.load(Ordering::SeqCst) > 0;
                let merged = after && matches!(case, "reconciled" | "missing_sha");
                let sha = if after && case == "moved" {
                    OTHER
                } else {
                    HEAD
                };
                let merge_sha = if case == "missing_sha" { "" } else { OTHER };
                Ok(json!({
                    "number": 5,
                    "html_url": "https://codeberg.org/org/repo/pulls/5",
                    "state": if merged { "closed" } else { "open" },
                    "merged": merged,
                    "head": {"sha": sha},
                    "base": {"ref": "main"},
                    "merge_commit_sha": merge_sha
                })
                .to_string())
            },
        );
        let result = GT_AVAILABLE
            .scope(
                true,
                with_crew_input_fixture(
                    fixture,
                    merge(Forge::Forgejo, dir.path(), 5, &options(HEAD)),
                ),
            )
            .await;
        match case {
            "reconciled" => assert!(result.is_ok(), "{case}: {result:?}"),
            "moved" => assert!(
                matches!(result, Err(CoreError::PullHeadChanged)),
                "{case}: {result:?}"
            ),
            "still_open" | "missing_sha" => assert!(
                matches!(&result, Err(CoreError::Git(msg)) if msg == "connection reset"),
                "{case}: {result:?}"
            ),
            _ => unreachable!(),
        }
        assert_eq!(posts.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn azure_merge_reconciles_lost_response_only_for_verified_completion() {
    let dir = checkout("https://dev.azure.com/org/p/_git/r");
    for case in ["reconciled", "moved", "still_active", "missing_sha"] {
        let patches = Arc::new(AtomicUsize::new(0));
        let writes = patches.clone();
        let fixture = Arc::new(move |forge: Forge, _: &Path, args: &[&str]| {
            assert_eq!(forge, Forge::Azure);
            let repository = json!({"id":REPO,"name":"r","project":{"id":PROJECT,"name":"p"}});
            if args.contains(&"repositories") {
                return Ok(repository.to_string());
            }
            if args.contains(&"PATCH") {
                writes.fetch_add(1, Ordering::SeqCst);
                return Err(CoreError::Git("connection reset".into()));
            }
            let after = writes.load(Ordering::SeqCst) > 0;
            let completed = after && matches!(case, "reconciled" | "missing_sha");
            let head_sha = if after && case == "moved" {
                OTHER
            } else {
                HEAD
            };
            let mut row = json!({
                "pullRequestId": 5,
                "repository": repository,
                "status": if completed { "completed" } else { "active" },
                "sourceRefName": "refs/heads/fix",
                "targetRefName": "refs/heads/main",
                "lastMergeSourceCommit": {"commitId": head_sha}
            });
            if completed && case == "reconciled" {
                row["lastMergeCommit"] = json!({"commitId": OTHER});
            }
            Ok(row.to_string())
        });
        let result =
            with_crew_fixture(fixture, merge(Forge::Azure, dir.path(), 5, &options(HEAD))).await;
        match case {
            "reconciled" => assert!(result.is_ok(), "{case}: {result:?}"),
            "moved" => assert!(
                matches!(result, Err(CoreError::PullHeadChanged)),
                "{case}: {result:?}"
            ),
            "still_active" | "missing_sha" => assert!(
                matches!(&result, Err(CoreError::Git(msg)) if msg == "connection reset"),
                "{case}: {result:?}"
            ),
            _ => unreachable!(),
        }
        assert_eq!(patches.load(Ordering::SeqCst), 1);
    }
}
