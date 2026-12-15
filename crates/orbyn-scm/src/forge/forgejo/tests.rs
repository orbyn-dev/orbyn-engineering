use super::*;
use crate::forge;
use orbyn_contracts::{AddPullComment, ReviewLineComment, SubmitReview, UpdatePull};
use serde_json::json;
use std::sync::Arc;

const BASE: &str = "https://forgejo.example:8443/forge";
const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

fn repo() -> Repository<'static> {
    Repository {
        cwd: Path::new("."),
        base: BASE.into(),
        repo: "org/invoice".into(),
        user: "ada".into(),
    }
}

#[test]
fn origin_preserves_mount_and_only_https_api_port() {
    for (url, host) in [
        ("https://forgejo.example:8443/forge/org/invoice.git", BASE),
        ("git@codeberg.org:org/invoice.git", "https://codeberg.org"),
        (
            "ssh://git@codeberg.org:2222/org/invoice",
            "https://codeberg.org",
        ),
    ] {
        assert_eq!(
            origin(url).unwrap(),
            (host.to_owned(), "org/invoice".to_owned())
        );
    }
    for bad in [
        "https://user@host/org/invoice",
        "https://host/org/../repo",
        "https://host/org/%2e%2e/repo",
        "https://host/org/repo#other",
        "https://host/org/repo?user=foo",
        "file:///org/invoice",
        "https://host//org/repo",
        "http://host/org/repo",
        "/tmp/path/to/project",
    ] {
        assert!(origin(bad).is_err(), "{bad}");
    }
}

#[test]
fn login_requires_a_unique_active_identity_on_the_exact_instance() {
    let active = json!({"host":BASE,"user":"ada","active":true,"credential_available":true});
    let accounts = json!([active,{"host":BASE,"user":"sam","active":false}]);
    assert_eq!(login(&accounts, BASE).unwrap(), "ada");
    assert!(login(&accounts, "https://forgejo.example:8443").is_err());
    assert!(login(&json!([active, active]), BASE).is_err());
    assert!(
        login(
            &json!([{"host":BASE,"user":"ada","active":true,"credential_available":false}]),
            BASE
        )
        .is_err()
    );
}

#[tokio::test]
async fn mounts_and_reviews_stay_bound_to_the_selected_account_and_commit() {
    let payload = review::review_body(
        &SubmitReview {
            expected_head: Some(SHA.into()),
            event: "request_changes".into(),
            body: "Check totals".into(),
            comments: vec![ReviewLineComment {
                path: "export.py".into(),
                line: 4,
                body: "Keep decimals".into(),
            }],
        },
        SHA,
    )
    .unwrap();
    process::with_crew_input_fixture(
        Arc::new(|forge, _, args, input| {
            assert_eq!(forge, Forge::Forgejo);
            assert_eq!(
                args,
                [
                    "api",
                    "--include",
                    "--host",
                    BASE,
                    "--user",
                    "ada",
                    "--method",
                    "POST",
                    "--input",
                    "-",
                    "https://forgejo.example:8443/forge/api/v1/repos/org/invoice/pulls/8/reviews"
                ]
            );
            let body: Value = serde_json::from_str(input.unwrap()).unwrap();
            assert_eq!(body["event"], "REQUEST_CHANGES");
            assert_eq!(body["commit_id"], SHA);
            assert_eq!(body["comments"][0]["new_position"], 4);
            Ok("{}".into())
        }),
        async {
            repo()
                .send("POST", "pulls/8/reviews", &payload)
                .await
                .unwrap();
        },
    )
    .await;
}

#[tokio::test]
async fn pages_preserve_filters_and_reject_repeated_or_malformed_data() {
    for mode in ["complete", "repeat", "malformed"] {
        process::with_crew_fixture(
            Arc::new(move |_, _, args| {
                let url = args.last().unwrap();
                assert!(url.contains("/pulls?state=closed&limit=50&page="));
                if url.ends_with("page=1") || mode == "repeat" {
                    return Ok(json!(vec![1; 50]).to_string());
                }
                assert!(url.ends_with("page=2"));
                Ok(if mode == "complete" { "[2]" } else { "{}" }.into())
            }),
            async {
                let result = repo().pages("pulls?state=closed").await;
                if mode == "complete" {
                    assert_eq!(result.unwrap().len(), 51);
                } else {
                    assert!(result.is_err());
                }
            },
        )
        .await;
    }
}

#[tokio::test]
async fn a_response_for_another_repository_or_pull_is_rejected() {
    for (owner, number) in [("other", 1), ("org", 2)] {
        process::with_crew_fixture(
            Arc::new(move |_, _, _| {
                Ok(json!({
                    "number":number,"html_url":format!("{BASE}/{owner}/invoice/pulls/{number}")
                })
                .to_string())
            }),
            async {
                assert!(repo().pull(1).await.is_err());
            },
        )
        .await;
    }
}

#[test]
fn files_match_exact_paths_and_count_only_hunk_edits() {
    let diff = "diff --git a/b b/b\n--- a/b\n+++ b/b\n@@ -1 +1 @@\n-old\n+new\ndiff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -0,0 +1 @@\n+added\n";
    let files = reads::files(
        &[
            json!({"filename":"a","status":"added"}),
            json!({"filename":"b","status":"modified"}),
            json!({"filename":"bin","status":"added"}),
        ],
        diff,
    )
    .unwrap();
    assert_eq!(files[0].additions, 1);
    assert_eq!(files[0].deletions, 0);
    assert!(files[0].patch.as_deref().unwrap().contains("+added"));
    assert_eq!(files[1].deletions, 1);
    assert!(files[2].patch.is_none());
}

#[tokio::test]
async fn unsupported_operations_never_mutate_the_pull() {
    let cwd = Path::new(".");
    assert!(matches!(
        update_pull(
            cwd,
            1,
            &UpdatePull {
                draft: Some(true),
                title: Some("Title".into()),
                ..Default::default()
            }
        )
        .await,
        Err(CoreError::Unsupported(_))
    ));
    assert!(matches!(
        reply_to_thread(cwd, 1, "1", "reply").await,
        Err(CoreError::Unsupported(_))
    ));
    assert!(matches!(
        set_thread_resolved(cwd, 1, "1", true).await,
        Err(CoreError::Unsupported(_))
    ));
}

/// Explicit opt-in only. This creates and updates one comment on a disposable
/// loopback Forgejo instance and checks the write through the public routes.
#[tokio::test]
#[ignore = "requires ORBYN_FORGEJO_FIXTURE_CWD and the isolated loopback fixture"]
async fn live_loopback_forgejo() {
    let path = std::env::var_os("ORBYN_FORGEJO_FIXTURE_CWD")
        .expect("provide the disposable fixture checkout");
    let cwd = Path::new(&path);
    let remote = git(cwd, &["remote", "get-url", "origin"]).await.unwrap();
    assert!(matches!(
        text(&remote).as_str(),
        "https://127.0.0.1:39421/devfixture/invoice.git"
            | "https://127.0.0.1:39422/devfixture/invoice.git"
    ));
    let forge = forge::forge_of(cwd).await.unwrap();
    assert_eq!(forge, Forge::Forgejo);
    assert_eq!(viewer(cwd).await.as_deref(), Some("devfixture"));
    let list = forge::list_pulls(
        forge,
        cwd,
        &forge::PullFilter {
            state: "all".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(
        list.iter()
            .any(|p| p.number == 1 && p.title == "Add CSV export")
    );
    let detail = forge::pull_detail(forge, cwd, 1).await.unwrap();
    assert_eq!(detail.body, "Export invoices by date");
    let sha = detail.head_sha.unwrap();
    assert!(
        forge::pull_checks(forge, cwd, 1)
            .await
            .unwrap()
            .iter()
            .any(|c| c.name == "build" && c.state == "pass")
    );
    assert!(
        forge::timeline(forge, cwd, 1)
            .await
            .unwrap()
            .iter()
            .any(|event| event.kind == "comment")
    );
    assert!(
        forge::pull_revisions(forge, cwd, 1)
            .await
            .unwrap()
            .iter()
            .any(|c| c.sha == sha)
    );
    for files in [
        forge::pull_files(forge, cwd, 1).await.unwrap(),
        forge::revision_files(forge, cwd, &sha).await.unwrap(),
    ] {
        assert!(files.iter().any(|f| {
            f.path == "export.py"
                && f.patch
                    .as_deref()
                    .is_some_and(|p| p.contains("+def export"))
        }));
    }
    let before = forge::conversation(forge, cwd, 1).await.unwrap();
    assert!(
        before
            .comments
            .iter()
            .any(|c| c.body == "Please add tests.")
    );
    let body = format!("Loopback fixture {}", orbyn_util::util::new_id());
    forge::add_comment(
        forge,
        cwd,
        1,
        &AddPullComment {
            expected_head: None,
            body: body.clone(),
            path: None,
            line: None,
            reply_to: None,
        },
    )
    .await
    .unwrap();
    let created = forge::conversation(forge, cwd, 1)
        .await
        .unwrap()
        .comments
        .into_iter()
        .find(|c| c.body == body)
        .unwrap();
    let edited = format!("{body} edited");
    forge::edit_comment(forge, cwd, 1, &created.id, "issue", &edited)
        .await
        .unwrap();
    forge::react(forge, cwd, 1, &created.id, "issue", "heart")
        .await
        .unwrap();
    let after = forge::conversation(forge, cwd, 1).await.unwrap();
    assert!(
        after
            .comments
            .iter()
            .any(|c| c.id == created.id && c.body == edited)
    );
    let repo = Repository::open(cwd).await.unwrap();
    let reactions = repo
        .array(&format!("issues/comments/{}/reactions", created.id))
        .await
        .unwrap();
    assert!(
        reactions
            .iter()
            .any(|r| r["content"] == "heart" && r["user"]["login"] == "devfixture")
    );
}

#[test]
fn review_payload_requires_the_displayed_commit() {
    for expected_head in [None, Some("a".repeat(40))] {
        let review = SubmitReview {
            expected_head,
            event: "approve".into(),
            body: String::new(),
            comments: vec![],
        };
        assert!(matches!(
            review::review_body(&review, SHA),
            Err(CoreError::PullHeadChanged)
        ));
    }
}

#[tokio::test]
async fn pinned_checks_reject_a_different_head_before_or_during_an_empty_read() {
    use orbyn_util::testing::{TempDir, run_git};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let dir = TempDir::new();
    run_git(dir.path(), &["init", "-q"]);
    run_git(
        dir.path(),
        &[
            "remote",
            "add",
            "origin",
            &format!("{BASE}/org/invoice.git"),
        ],
    );
    for change_at in [0, 1, 2] {
        let pulls = AtomicUsize::new(0);
        let fixture = Arc::new(move |_: forge::Forge, _: &Path, args: &[&str]| {
            if args == ["--version"] {
                return Ok("gt version 2.1.0".into());
            }
            if args.starts_with(&["auth", "status"]) {
                return Ok(
                    json!([{"host":BASE,"user":"ada","active":true,"credential_available":true}])
                        .to_string(),
                );
            }
            let url = args.last().unwrap();
            if url.ends_with("/pulls/5") {
                let sha = if pulls.fetch_add(1, Ordering::SeqCst) >= change_at {
                    "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
                } else {
                    SHA
                };
                return Ok(json!({"number":5,"html_url":format!("{BASE}/org/invoice/pulls/5"),"head":{"sha":sha}}).to_string());
            }
            assert!(url.contains(&format!("/statuses/{SHA}?")));
            Ok("[]".to_owned())
        });
        let result = forge::process::GT_AVAILABLE
            .scope(
                true,
                forge::with_crew_fixture(fixture, pull_checks(dir.path(), 5, Some(SHA))),
            )
            .await;
        if change_at == 2 {
            assert!(result.unwrap().is_empty());
        } else {
            assert!(matches!(
                result,
                Err(orbyn_util::error::CoreError::PullHeadChanged)
            ));
        }
    }
}

#[tokio::test]
async fn latest_status_uses_the_largest_id_per_context_across_pages_in_either_order() {
    for newest_first in [false, true] {
        process::with_crew_fixture(
            Arc::new(move |_, _, args| {
                let url = args.last().unwrap();
                assert!(url.contains(&format!("/statuses/{SHA}?sort=highestindex&limit=50&page=")));
                let mut rows = vec![
                    json!({"id":1,"context":"Receipt / rounding (pull_request)","status":"pending"}),
                    json!({"id":2,"context":"Receipt / rounding (pull_request)","status":"pending","updated_at":"2026-12-14T01:12:00Z"}),
                ];
                rows.extend((4..=51).map(|id| json!({"id":id,"context":"lint","status":"success"})));
                rows.push(json!({"id":3,"context":"Receipt / rounding (pull_request)","status":"failure","updated_at":"2026-12-14T01:12:00Z"}));
                if newest_first {
                    rows.reverse();
                }
                let page = if url.ends_with("page=1") {
                    &rows[..50]
                } else {
                    assert!(url.ends_with("page=2"));
                    &rows[50..]
                };
                Ok(json!(page).to_string())
            }),
            async {
                let rows = reads::statuses(&repo(), &json!({"head":{"sha":SHA}})).await.unwrap();
                assert_eq!(rows.len(), 2);
                assert_eq!(rows[0]["id"], 3);
                assert_eq!(rows[0]["status"], "failure");
                assert_eq!(rows[1]["id"], 51);
            },
        )
        .await;
    }
}

#[tokio::test]
async fn a_failed_forgejo_job_replaces_pending_and_exposes_the_verified_attempt() {
    use orbyn_util::testing::{TempDir, run_git};
    let dir = TempDir::new();
    run_git(dir.path(), &["init", "-q"]);
    run_git(
        dir.path(),
        &[
            "remote",
            "add",
            "origin",
            &format!("{BASE}/org/invoice.git"),
        ],
    );
    const CONTEXT: &str = "Receipt / rounding (pull_request)";
    let target = "/forge/org/invoice/actions/runs/1/jobs/0";
    let fixture = Arc::new(move |_: forge::Forge, _: &Path, args: &[&str]| {
        if args == ["--version"] {
            return Ok("gt version 2.1.0".into());
        }
        if args.starts_with(&["auth", "status"]) {
            return Ok(
                json!([{"host":BASE,"user":"ada","active":true,"credential_available":true}])
                    .to_string(),
            );
        }
        let url = args.last().unwrap();
        let pull = json!({"number":5,"html_url":format!("{BASE}/org/invoice/pulls/5"),"state":"open","merged":false,
            "head":{"sha":SHA,"repo":{"id":6},"ref":"fix"},
            "base":{"sha":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","repo":{"id":6},"ref":"main"}});
        if url.ends_with("/pulls/5") {
            return Ok(pull.to_string());
        }
        if url.contains(&format!("/statuses/{SHA}?")) {
            return Ok(json!([
                {"id":1,"context":CONTEXT,"status":"pending"},
                {"id":2,"context":CONTEXT,"status":"pending","updated_at":"2026-12-14T01:12:00Z"},
                {"id":3,"context":CONTEXT,"status":"failure","updated_at":"2026-12-14T01:12:00Z","target_url":target}
            ]).to_string());
        }
        if url.ends_with(&format!(
            "/actions/runs?run_number=1&head_sha={SHA}&limit=2"
        )) {
            return Ok(json!({"workflow_runs":[{"id":414,"index_in_repo":1,"html_url":format!("{BASE}/org/invoice/actions/runs/1"),
                "commit_sha":SHA,"trigger_event":"pull_request","need_approval":false,"is_fork_pull_request":false,
                "event_payload":json!({"pull_request":pull}).to_string(),
                "repository":{"id":6,"full_name":"org/invoice","permissions":{"push":true}},"status":"failure"}]}).to_string());
        }
        assert!(url.ends_with("/actions/runs/414/jobs"), "{url}");
        Ok(json!([{"id":919,"run_id":414,"repo_id":6,"status":"failure","name":"rounding","attempt":1,
            "task_id":118,"html_url":format!("{BASE}/org/invoice/actions/runs/1/jobs/0/attempt/1")}]).to_string())
    });
    let checks = forge::process::GT_AVAILABLE
        .scope(
            true,
            forge::with_crew_fixture(fixture, pull_checks(dir.path(), 5, Some(SHA))),
        )
        .await
        .unwrap();
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0].name, CONTEXT);
    assert_eq!(checks[0].state, "fail");
    assert_eq!(checks[0].can_view_log, Some(true));
    assert_eq!(checks[0].can_rerun, Some(true));
    assert!(checks[0].action_selector.is_some());
}

#[test]
fn local_marks_require_matching_gt_account_repository_and_target() {
    let mut repo = repo();
    let mut pull = json!({"head":{"sha":SHA, "ref":"fix"},
        "base":{"sha":SHA, "ref":"main", "repo":{"id":11}}});
    let viewer = json!({"login":"ada","id":7});
    let original = reads::forgejo_scope(&repo, &pull, &viewer).unwrap();
    for bad in [
        json!({"login":"ada"}),
        json!({"login":"bob","id":7}),
        json!({"login":"ada","id":0}),
    ] {
        assert!(reads::forgejo_scope(&repo, &pull, &bad).is_none());
    }
    repo.base = "https://another.example/forge".into();
    assert_ne!(
        reads::forgejo_scope(&repo, &pull, &viewer).unwrap(),
        original
    );
    repo.base = BASE.into();
    pull["base"]["ref"] = json!("release");
    assert_ne!(
        reads::forgejo_scope(&repo, &pull, &viewer).unwrap(),
        original
    );
    pull["base"]["ref"] = json!("main");
    pull["base"]["repo"]["id"] = json!(12);
    assert_ne!(
        reads::forgejo_scope(&repo, &pull, &viewer).unwrap(),
        original
    );
    pull["base"]["repo"]["id"] = Value::Null;
    assert!(reads::forgejo_scope(&repo, &pull, &viewer).is_none());
}

#[tokio::test]
async fn pull_detail_tracks_blocking_dependencies_separately_from_references() {
    use orbyn_util::testing::{TempDir, run_git};
    let dir = TempDir::new();
    run_git(dir.path(), &["init", "-q"]);
    run_git(
        dir.path(),
        &[
            "remote",
            "add",
            "origin",
            &format!("{BASE}/org/invoice.git"),
        ],
    );
    let cases = [
        ("open", true, Some("blocked")),
        ("missing_state", true, Some("blocked")),
        ("closed", true, Some("mergeable")),
        ("refs_only", true, Some("mergeable")),
        ("server_error", true, Some("unknown")),
        ("not_found", true, Some("mergeable")),
        ("conflict_wins", false, Some("conflicting")),
    ];
    for (case, pr_mergeable, expected) in cases {
        let fixture = Arc::new(move |_: forge::Forge, _: &Path, args: &[&str]| {
            if args == ["--version"] {
                return Ok("gt version 2.1.0".into());
            }
            if args.starts_with(&["auth", "status"]) {
                return Ok(
                    json!([{"host":BASE,"user":"ada","active":true,"credential_available":true}])
                        .to_string(),
                );
            }
            let url = args.last().unwrap();
            if url.ends_with("/pulls/5") {
                return Ok(json!({
                    "number": 5,
                    "title": "Export invoices",
                    "body": "Body",
                    "html_url": format!("{BASE}/org/invoice/pulls/5"),
                    "state": "open",
                    "merged": false,
                    "mergeable": pr_mergeable,
                    "user": {"login": "ada"},
                    "head": {"ref": "fix", "sha": SHA},
                    "base": {"ref": "main", "sha": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}
                })
                .to_string());
            }
            if url.contains("/issues/5/dependencies") {
                return match case {
                    "open" | "conflict_wins" => {
                        Ok(json!([{"number": 1, "state": "open"}]).to_string())
                    }
                    "missing_state" => Ok(json!([{"number": 2}]).to_string()),
                    "closed" => Ok(json!([{"number": 1, "state": "closed"}]).to_string()),
                    "refs_only" => Ok("[]".into()),
                    "server_error" => Err(CoreError::Git(
                        "Forgejo did not confirm the operation. Refresh before retrying.".into(),
                    )),
                    "not_found" => Err(CoreError::NotFound("Forgejo resource".into())),
                    _ => unreachable!(),
                };
            }
            if url.ends_with("/issues/5/comments") {
                return Ok(if case == "refs_only" {
                    json!([{"id": 10, "body": "Refs #1", "user": {"login": "ada"}}]).to_string()
                } else {
                    "[]".into()
                });
            }
            if url.contains("/issues/5/timeline") || url.contains(&format!("/statuses/{SHA}?")) {
                return Ok("[]".into());
            }
            panic!("unexpected Forgejo request: {url}");
        });
        let detail = forge::process::GT_AVAILABLE
            .scope(
                true,
                forge::with_crew_fixture(fixture, pull_detail(dir.path(), 5)),
            )
            .await
            .unwrap();
        assert_eq!(detail.mergeable.as_deref(), expected, "case {case}");
    }
}
