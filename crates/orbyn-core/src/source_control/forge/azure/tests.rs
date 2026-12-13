use super::*;
use crate::source_control::forge::with_crew_fixture;
use crate::testing::{TempDir, run_git};
use serde_json::json;
use std::sync::{Arc, Mutex};

const ORG: &str = "https://dev.azure.com/fabrikam";
const PROJECT: &str = "11221122-1234-4321-aabb-112233445566";
const REPO: &str = "00112233-4455-6677-8899-aabbccddeeff";
const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const OTHER: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn fixture() -> TempDir {
    let dir = TempDir::new();
    run_git(dir.path(), &["init", "-q"]);
    run_git(
        dir.path(),
        &[
            "remote",
            "add",
            "origin",
            "git@ssh.dev.azure.com:v3/fabrikam/Project/App",
        ],
    );
    dir
}
fn repository() -> Value {
    json!({"id":REPO,"name":"App","project":{"id":PROJECT,"name":"Project"}})
}
fn pr() -> Value {
    json!({"repository":repository(),"status":"active","isDraft":true,"sourceRefName":"refs/heads/fix",
        "targetRefName":"refs/heads/main","createdBy":{"uniqueName":"ada@example.invalid"},
        "pullRequestId":10,"url":"https://example.invalid/api","title":"Fix invoice","description":"Details",
        "lastMergeSourceCommit":{"commitId":SHA},"lastMergeTargetCommit":{"commitId":OTHER},
        "reviewers":[{"displayName":"A","vote":5},{"displayName":"B","vote":-5}],"mergeStatus":"conflicts",
        "autoCompleteSetBy":{"id":REPO},"labels":[{"name":"billing"}]})
}

fn arg<'a>(args: &[&'a str], key: &str) -> Option<&'a str> {
    args.windows(2).find_map(|p| (p[0] == key).then_some(p[1]))
}

#[test]
fn remote_is_a_cloud_repository_not_an_arbitrary_request_target() {
    for remote in [
        "https://user@dev.azure.com/fabrikam/My%20Project/_git/App",
        "git@ssh.dev.azure.com:v3/fabrikam/My%20Project/App.git",
        "ssh://git@ssh.dev.azure.com:22/v3/fabrikam/My%20Project/App",
        "https://fabrikam.visualstudio.com/DefaultCollection/My%20Project/_git/App",
        "https://fabrikam.visualstudio.com/My%20Project/_git/App/",
    ] {
        assert_eq!(
            transport::origin(remote),
            Some((ORG.into(), "My Project".into(), "App".into()))
        );
    }
    for remote in [
        "https://dev.azure.com.evil/fabrikam/p/_git/r",
        "https://dev.azure.com/fabrikam/p/_git/r?x",
        "http://dev.azure.com/fabrikam/p/_git/r",
        "https://dev.azure.com/org/p/_git/../other",
        "https://dev.azure.com/fabrikam/p/_git/%2e%2e",
        "https://dev.azure.com/fabrikam/p/_git/%2f",
        "https://u:p@dev.azure.com/org/p/_git/app",
        "git@ssh.dev.azure.com:v3/o/p/-flag",
        "https://org.else.visualstudio.com/p/_git/a",
        "https://dev.azure.com/org/p/_git/app#x",
    ] {
        assert_eq!(transport::origin(remote), None, "{remote}");
    }
}

#[tokio::test]
async fn detail_pins_identity_and_uses_browser_url() {
    let dir = fixture();
    with_crew_fixture(
        Arc::new(|forge, _, args| {
            assert_eq!(forge, Forge::Azure);
            assert_eq!(arg(args, "--organization"), Some(ORG));
            assert_eq!(arg(args, "--detect"), Some("false"));
            if arg(args, "--resource") == Some("repositories") {
                assert!(args.contains(&"project=Project"));
                assert!(args.contains(&"repositoryId=App"));
                return Ok(repository().to_string());
            }
            assert!(args.starts_with(&["repos", "pr", "show"]));
            Ok(pr().to_string())
        }),
        async {
            let detail = pull_detail(dir.path(), 10).await.unwrap();
            assert_eq!(
                detail.pull.url,
                format!("{ORG}/Project/_git/App/pullrequest/10")
            );
            assert!(detail.pull.draft && detail.auto_merge);
            assert_eq!(detail.mergeable.as_deref(), Some("conflicting"));
            assert_eq!(detail.head_sha.as_deref(), Some(SHA));
            assert_eq!(detail.base_sha.as_deref(), Some(OTHER));
            assert_eq!(detail.reviewers, ["A", "B"]);
            assert_eq!(detail.body, "Details");
            assert_eq!(
                detail.pull.review_state.as_deref(),
                Some("changes_requested")
            );
            assert!(fetch_pull(dir.path(), 11).await.is_err());
        },
    )
    .await;
}

#[tokio::test]
async fn a_pull_in_another_repository_cannot_receive_a_vote() {
    let dir = fixture();
    with_crew_fixture(
        Arc::new(|_, _, args| {
            if arg(args, "--resource") == Some("repositories") {
                return Ok(repository().to_string());
            }
            assert!(args.starts_with(&["repos", "pr", "show"]));
            let mut row = pr();
            row["repository"]["id"] = json!(PROJECT);
            Ok(row.to_string())
        }),
        submit_review(
            dir.path(),
            10,
            &orbyn_contracts::SubmitReview {
                expected_head: Some(SHA.into()),
                event: "approve".into(),
                body: String::new(),
                comments: vec![],
            },
        ),
    )
    .await
    .unwrap_err();
}

#[tokio::test]
async fn filtered_list_reads_past_page_one() {
    let dir = fixture();
    with_crew_fixture(
        Arc::new(|_, _, args| {
            if arg(args, "--resource") == Some("repositories") {
                return Ok(repository().to_string());
            }
            assert_eq!(arg(args, "--repository"), Some(REPO));
            assert_eq!(arg(args, "--project"), Some(PROJECT));
            assert_eq!(arg(args, "--status"), Some("active"));
            let rows: Vec<Value> = match arg(args, "--skip") {
                Some("0") => (1..=100)
                    .map(|i| {
                        let mut row = pr();
                        row["pullRequestId"] = json!(i);
                        row["title"] = json!("Other");
                        row
                    })
                    .collect(),
                Some("100") => {
                    let mut row = pr();
                    row["pullRequestId"] = json!(101);
                    vec![row]
                }
                _ => panic!("unexpected page"),
            };
            Ok(json!(rows).to_string())
        }),
        async {
            let pulls = list_pulls(
                dir.path(),
                &PullFilter {
                    state: "open".into(),
                    search: Some("invoice".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
            assert_eq!(pulls.len(), 1);
            assert_eq!(pulls[0].number, 101);
        },
    )
    .await;
}

#[test]
fn discussion_keeps_thread_scoped_ids_and_system_activity() {
    let data = [
        json!({"id":3,"status":"fixed","threadContext":{"filePath":"/app.rs","leftFileStart":{"line":10}},
            "comments":[{"id":1,"content":"Question","publishedDate":"2025-01-02","author":{"displayName":"Ada"}},
            {"id":2,"isDeleted":true}]}),
        json!({"id":4,"comments":[{"id":1,"commentType":"system","content":"Pushed","publishedDate":"2025-01-01"}]}),
        json!({"id":5,"comments":[{"id":1,"content":"General","publishedDate":"2025-01-03"}]}),
    ];
    let (conversation, events) = discussion::project(&data).unwrap();
    assert_eq!(events.len(), 3);
    assert_eq!(events[0].kind, "system");
    assert_eq!(conversation.comments[0].id, "5-1");
    let thread = &conversation.threads[0];
    assert!(thread.resolved);
    assert_eq!(thread.comments[0].id, "3-1");
    assert_eq!(thread.line, Some(10));
    assert_eq!(thread.path.as_deref(), Some("app.rs"));
    assert_eq!(writes::comment_ids("3-1").unwrap(), (3, 1));
    for bad in ["3", "0-1", "1-2-3", "../4-1", "3-+1", "1--1"] {
        assert!(writes::comment_ids(bad).is_err());
    }
}

#[tokio::test]
async fn changed_files_follow_iteration_cursor_and_anchor_renames() {
    let dir = fixture();
    with_crew_fixture(Arc::new(|_,_,args|{
        match arg(args,"--resource"){
            Some("repositories")=>Ok(repository().to_string()),
            Some("pullRequestIterations")=>Ok(json!({"value":[{"id":4,"sourceRefCommit":{"commitId":SHA}},{"id":1}]}).to_string()),
            Some("pullRequestIterationChanges")=>{
                assert!(args.contains(&"iterationId=4"));
                assert!(args.contains(&"pullRequestId=10"));
                if args.contains(&"$skip=0"){
                    Ok(json!({"changeEntries":[{"item":{"path":"/new"},"changeType":"edit, rename","originalPath":"/old"}],"nextSkip":1,"nextTop":100}).to_string())
                }else{
                    assert!(args.contains(&"$skip=1"));
                    Ok(json!({"changeEntries":[{"item":{"path":"/gone"},"changeType":"delete"}],"nextSkip":0,"nextTop":0}).to_string())
                }
            }
            _=>panic!("unknown Azure resource")
        }
    }),async{
        let rows=pull_files(dir.path(),10).await.unwrap();
        assert_eq!(rows.len(),2);
        assert_eq!(rows[0].status,"renamed");
        assert_eq!(rows[0].previous_path.as_deref(),Some("old"));
        assert_eq!(rows[1].status,"deleted");
    }).await;
    let entries = [json!({"item":{"path":"/new"},"changeType":"rename","changeTrackingId":20})];
    let payload = writes::anchor("body", "new", 5, 4, &entries).unwrap();
    assert_eq!(payload["pullRequestThreadContext"]["changeTrackingId"], 20);
    assert_eq!(payload["threadContext"]["rightFileStart"]["line"], 5);
    assert!(writes::anchor("body", "old", 5, 4, &entries).is_err());
    assert!(writes::anchor("body", "new", 0, 4, &entries).is_err());
}

#[tokio::test]
async fn commit_cursor_is_used_and_latest_commit_shown_last() {
    let dir = fixture();
    with_crew_fixture(Arc::new(|_,_,args|{
        if arg(args,"--resource")==Some("repositories"){return Ok(repository().to_string());}
        assert_eq!(arg(args,"--resource"),Some("pullRequestCommits"));
        if args.contains(&"continuationToken=a=b"){
            Ok(json!({"value":[{"commitId":OTHER,"comment":"First"}]}).to_string())
        }else{
            Ok(json!({"value":[{"commitId":SHA,"comment":"Last\nbody"}],"continuation_token":"a=b"}).to_string())
        }
    }),async{
        let list=pull_revisions(dir.path(),10).await.unwrap();
        assert_eq!(list.len(),2);assert_eq!(list[0].sha,OTHER);assert_eq!(list[1].message,"Last");
    }).await;
}

#[test]
fn statuses_cannot_inherit_an_earlier_iterations_pass() {
    let checks = checks::statuses(
        &[
            json!({"iterationId":2,"context":{"name":"CI"},"state":"succeeded","id":4}),
            json!({"iterationId":3,"context":{"name":"CI"},"state":"failed","id":6}),
            json!({"iterationId":3,"context":{"name":"CI"},"state":"succeeded","id":5}),
            json!({"context":{"name":"Other"},"state":"new","targetUrl":"javascript:evil"}),
        ],
        3,
    )
    .unwrap();
    assert_eq!(checks.len(), 2);
    assert_eq!(checks[0].state, "fail");
    assert_eq!(checks[1].state, "pending");
    assert!(checks[1].url.is_none());
    let policy=checks::policy(&json!({"configuration":{"isBlocking":true,"type":{"displayName":"Reviewers"}},"status":"rejected"})).unwrap();
    assert_eq!(policy.workflow.as_deref(), Some("Required policy"));
    assert_eq!(policy.state, "fail");
}

#[tokio::test]
async fn comment_body_is_private_and_never_replayed_after_failure() {
    let dir = fixture();
    let request = orbyn_contracts::AddPullComment {
        expected_head: None,
        body: "private comment".into(),
        path: None,
        line: None,
        reply_to: None,
    };
    let captured = Arc::new(Mutex::new(Vec::new()));
    let paths = captured.clone();
    let sent = with_crew_fixture(
        Arc::new(move |_, _, args| {
            if arg(args, "--resource") == Some("repositories") {
                return Ok(repository().to_string());
            }
            assert_eq!(arg(args, "--resource"), Some("pullRequestThreads"));
            assert_eq!(arg(args, "--http-method"), Some("POST"));
            assert!(!args.iter().any(|v| v.contains("private comment")));
            let path = Path::new(arg(args, "--in-file").unwrap());
            let body: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
            assert_eq!(body["comments"][0]["content"], "private comment");
            paths.lock().unwrap().push(path.to_owned());
            Err(CoreError::Git("lost response".into()))
        }),
        add_comment(dir.path(), 10, &request),
    )
    .await;
    assert!(sent.is_err());
    let paths = captured.lock().unwrap();
    assert_eq!(paths.len(), 1);
    assert!(!paths[0].exists());
}

#[tokio::test]
async fn reviewer_checks_the_live_head_before_voting() {
    let dir = fixture();
    let mut review = orbyn_contracts::SubmitReview {
        expected_head: Some(SHA.into()),
        event: "approve".into(),
        body: String::new(),
        comments: vec![],
    };
    let reads = std::sync::atomic::AtomicUsize::new(0);
    let error = with_crew_fixture(
        Arc::new(move |_, _, args| {
            if arg(args, "--resource") == Some("repositories") {
                return Ok(repository().to_string());
            }
            assert!(args.starts_with(&["repos", "pr", "show"]));
            let mut row = pr();
            if reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed) > 0 {
                row["lastMergeSourceCommit"]["commitId"] = json!(OTHER);
            }
            Ok(row.to_string())
        }),
        submit_review(dir.path(), 10, &review),
    )
    .await
    .unwrap_err();
    assert!(matches!(error, CoreError::PullHeadChanged));
    review.event = "request_changes".into();
    with_crew_fixture(
        Arc::new(|_, _, args| {
            if arg(args, "--resource") == Some("repositories") {
                return Ok(repository().to_string());
            }
            if args.starts_with(&["repos", "pr", "show"]) {
                return Ok(pr().to_string());
            }
            assert!(args.starts_with(&["repos", "pr", "set-vote"]));
            assert_eq!(arg(args, "--vote"), Some("wait-for-author"));
            Ok(json!({"vote":-5}).to_string())
        }),
        submit_review(dir.path(), 10, &review),
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn identity_uses_devops_creator_filter_in_the_selected_repository() {
    let dir = fixture();
    with_crew_fixture(
        Arc::new(|_, _, args| {
            if arg(args, "--resource") == Some("repositories") {
                return Ok(repository().to_string());
            }
            assert!(args.starts_with(&["repos", "pr", "list"]));
            assert_eq!(arg(args, "--creator"), Some("me"));
            assert_eq!(arg(args, "--repository"), Some(REPO));
            Ok(json!([pr()]).to_string())
        }),
        async {
            assert_eq!(
                viewer(dir.path()).await.as_deref(),
                Some("ada@example.invalid")
            );
        },
    )
    .await;
}

#[tokio::test]
async fn policy_failures_are_never_returned_as_an_empty_checks_list() {
    let dir = fixture();
    with_crew_fixture(
        Arc::new(|_, _, args| match arg(args, "--resource") {
            Some("repositories") => Ok(repository().to_string()),
            Some("pullRequestIterations") => {
                Ok(json!({"value":[{"id":1,"sourceRefCommit":{"commitId":SHA}}]}).to_string())
            }
            Some("pullRequestStatuses") => Ok(json!({"value":[]}).to_string()),
            Some("evaluations") => {
                assert_eq!(arg(args, "--area"), Some("policy"));
                assert_eq!(arg(args, "--api-version"), Some("7.1-preview"));
                assert!(args.contains(
                    &format!("artifactId=vstfs:///CodeReview/CodeReviewId/{PROJECT}/10").as_str()
                ));
                assert!(!args.iter().any(|a| a.starts_with("repositoryId=")));
                Err(CoreError::Git("Access denied".into()))
            }
            _ => panic!("unexpected command"),
        }),
        pull_checks(dir.path(), 10, None),
    )
    .await
    .unwrap_err();
}

#[tokio::test]
async fn reviews_and_inline_comments_refuse_missing_or_stale_displayed_heads() {
    let dir = fixture();
    for expected_head in [None, Some(OTHER.to_owned())] {
        let fixture = Arc::new(
            |_: Forge, _: &Path, args: &[&str]| match arg(args, "--resource") {
                Some("repositories") => Ok(repository().to_string()),
                Some("pullRequestIterations") => {
                    Ok(json!({"value":[{"id":2,"sourceRefCommit":{"commitId":SHA}}]}).to_string())
                }
                _ if args.starts_with(&["repos", "pr", "show"]) => Ok(pr().to_string()),
                _ => panic!("unexpected call after stale review"),
            },
        );
        let review = orbyn_contracts::SubmitReview {
            expected_head: expected_head.clone(),
            event: "approve".into(),
            body: "ok".into(),
            comments: vec![],
        };
        let comment = orbyn_contracts::AddPullComment {
            expected_head,
            body: "check".into(),
            path: Some("file".into()),
            line: Some(2),
            reply_to: None,
        };
        assert!(matches!(
            with_crew_fixture(fixture.clone(), submit_review(dir.path(), 10, &review)).await,
            Err(CoreError::PullHeadChanged)
        ));
        assert!(matches!(
            with_crew_fixture(fixture, add_comment(dir.path(), 10, &comment)).await,
            Err(CoreError::PullHeadChanged)
        ));
    }
}

#[tokio::test]
async fn failed_vote_after_post_requires_reconciliation_without_replay() {
    let dir = fixture();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let writes = calls.clone();
    let review = orbyn_contracts::SubmitReview {
        expected_head: Some(SHA.into()),
        event: "approve".into(),
        body: "ok".into(),
        comments: vec![],
    };
    let error = with_crew_fixture(
        Arc::new(move |_, _, args| match arg(args, "--resource") {
            Some("repositories") => Ok(repository().to_string()),
            Some("pullRequestThreads") => {
                writes.lock().unwrap().push("post");
                Ok(json!({"id":99}).to_string())
            }
            _ if args.starts_with(&["repos", "pr", "show"]) => Ok(pr().to_string()),
            _ if args.starts_with(&["repos", "pr", "set-vote"]) => {
                writes.lock().unwrap().push("vote");
                Err(CoreError::Git("response lost".into()))
            }
            _ => panic!("unexpected action"),
        }),
        submit_review(dir.path(), 10, &review),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code(), "review_incomplete");
    assert_eq!(error.status(), 409);
    assert_eq!(*calls.lock().unwrap(), vec!["post", "vote"]);
}

#[tokio::test]
async fn local_marks_follow_azure_target_and_iteration_even_with_the_same_source_commit() {
    let dir = fixture();
    let state = Arc::new(Mutex::new(("refs/heads/main", 1, PROJECT)));
    let fixture_state = state.clone();
    with_crew_fixture(
        Arc::new(move |_, _, args| {
            let (branch, iteration, viewer) = *fixture_state.lock().unwrap();
            let value = match arg(args, "--resource") {
                Some("repositories") => repository(),
                Some("pullRequestIterations") => json!({"value":[{
                    "id":iteration, "commonRefCommit":{"commitId":OTHER},
                    "sourceRefCommit":{"commitId":SHA}, "targetRefCommit":{"commitId":OTHER}
                }]}),
                Some("pullRequestIterationChanges") => json!({"changeEntries":[]}),
                _ if args.starts_with(&["repos", "pr", "list"]) => {
                    assert_eq!(arg(args, "--creator"), Some("me"));
                    let mut item = pr();
                    item["createdBy"]["id"] = json!(viewer);
                    json!([item])
                }
                _ => {
                    assert!(args.starts_with(&["repos", "pr", "show"]));
                    let mut item = pr();
                    item["targetRefName"] = json!(branch);
                    item
                }
            };
            Ok(value.to_string())
        }),
        async {
            let read = || scoped_files(dir.path(), 10, Some(SHA));
            let original = read().await.unwrap().1.unwrap();
            state.lock().unwrap().0 = "refs/heads/release";
            assert_ne!(read().await.unwrap().1.unwrap(), original);
            *state.lock().unwrap() = ("refs/heads/main", 2, PROJECT);
            assert_ne!(read().await.unwrap().1.unwrap(), original);
            *state.lock().unwrap() = ("refs/heads/main", 1, REPO);
            assert_ne!(read().await.unwrap().1.unwrap(), original);
            state.lock().unwrap().2 = "ada@example.invalid";
            assert!(read().await.unwrap().1.is_none());
            assert!(matches!(
                scoped_files(dir.path(), 10, Some(OTHER)).await,
                Err(CoreError::PullHeadChanged)
            ));
        },
    )
    .await;
}

fn boards_item() -> Value {
    json!({"id":42,"url":"https://untrusted.invalid/",
        "fields":{"System.TeamProject":"Project","System.Title":"Fix invoice","System.State":"In QA"}})
}

fn work_change() -> orbyn_contracts::SetPullWorkItem {
    orbyn_contracts::SetPullWorkItem {
        id: 42,
        linked: true,
        head_sha: SHA.into(),
        scope: String::new(),
    }
}

#[tokio::test]
async fn boards_refuses_partial_or_foreign_lists_and_uses_only_the_verified_browser_route() {
    let dir = fixture();
    let mut foreign = boards_item();
    foreign["fields"]["System.TeamProject"] = json!("Elsewhere");
    let mut empty_state = boards_item();
    empty_state["fields"]["System.State"] = json!(" ");
    let lists = [
        json!(null),
        json!([boards_item(), boards_item()]),
        json!([{"id":42}]),
        json!([foreign]),
        json!([empty_state]),
        json!([boards_item()]),
    ];
    let rows = Mutex::new(lists.into_iter());
    with_crew_fixture(
        Arc::new(move |forge, _, args| {
            assert_eq!(forge, Forge::Azure);
            assert_eq!(arg(args, "--organization"), Some(ORG));
            assert_eq!(arg(args, "--detect"), Some("false"));
            if arg(args, "--resource") == Some("repositories") {
                return Ok(repository().to_string());
            }
            if arg(args, "--creator") == Some("me") {
                return Ok("[]".into());
            }
            assert_eq!(arg(args, "--id"), Some("10"));
            if args.starts_with(&["repos", "pr", "show"]) {
                let mut row = pr();
                row["status"] = json!("completed");
                return Ok(row.to_string());
            }
            assert!(args.starts_with(&["repos", "pr", "work-item", "list"]));
            Ok(rows.lock().unwrap().next().unwrap().to_string())
        }),
        async {
            for _ in 0..5 {
                assert!(pull_work_items(Forge::Azure, dir.path(), 10).await.is_err());
            }
            let list = pull_work_items(Forge::Azure, dir.path(), 10).await.unwrap();
            assert!(!list.can_edit);
            assert_eq!(list.items[0].state, "In QA");
            assert_eq!(
                list.items[0].url,
                format!("{ORG}/Project/_workitems/edit/42")
            );
        },
    )
    .await;
}

#[tokio::test]
async fn boards_rechecks_the_head_after_show_and_never_replays_unconfirmed_writes() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let dir = fixture();
    for mode in [
        "moved",
        "wrong-item",
        "unconfirmed",
        "already-linked",
        "switched",
        "lost-viewer",
        "switched-before-write",
    ] {
        let viewers = AtomicUsize::new(0);
        let reads = AtomicUsize::new(0);
        let writes = Arc::new(AtomicUsize::new(0));
        let recorded = writes.clone();
        with_crew_fixture(
            Arc::new(move |_, _, args| {
                assert_eq!(arg(args, "--organization"), Some(ORG));
                assert_eq!(arg(args, "--detect"), Some("false"));
                if arg(args, "--resource") == Some("repositories") {
                    return Ok(repository().to_string());
                }
                if arg(args, "--creator") == Some("me") {
                    let count = viewers.fetch_add(1, Ordering::SeqCst);
                    if mode == "lost-viewer" && count > 0 {
                        return Ok("[]".into());
                    }
                    let switched = (mode == "switched" && count > 0)
                        || (mode == "switched-before-write" && count > 1);
                    let mut row = pr();
                    row["createdBy"]["id"] = json!(if switched { REPO } else { PROJECT });
                    return Ok(json!([row]).to_string());
                }
                if args.starts_with(&["boards", "work-item", "show"]) {
                    assert_ne!(mode, "already-linked");
                    assert_eq!(arg(args, "--id"), Some("42"));
                    let mut row = boards_item();
                    if mode == "wrong-item" {
                        row["id"] = json!(43);
                    }
                    return Ok(row.to_string());
                }
                assert_eq!(arg(args, "--id"), Some("10"));
                if args.starts_with(&["repos", "pr", "show"]) {
                    let mut row = pr();
                    if mode == "moved" && reads.fetch_add(1, Ordering::SeqCst) > 1 {
                        row["lastMergeSourceCommit"]["commitId"] = json!(OTHER);
                    }
                    return Ok(row.to_string());
                }
                if args.starts_with(&["repos", "pr", "work-item", "list"]) {
                    return Ok(if mode == "already-linked" {
                        json!([boards_item()]).to_string()
                    } else {
                        "[]".into()
                    });
                }
                assert!(args.starts_with(&["repos", "pr", "work-item", "add"]));
                assert_eq!(arg(args, "--work-items"), Some("42"));
                recorded.fetch_add(1, Ordering::SeqCst);
                Ok(json!([boards_item()]).to_string())
            }),
            async {
                let first = pull_work_items(Forge::Azure, dir.path(), 10).await.unwrap();
                assert!(first.can_edit && !first.scope.contains(PROJECT));
                let mut change = work_change();
                change.scope = first.scope;
                let result = set_pull_work_item(Forge::Azure, dir.path(), 10, &change).await;
                match mode {
                    "moved" => assert!(matches!(result, Err(CoreError::PullHeadChanged))),
                    "already-linked" => assert_eq!(result.unwrap().items.len(), 1),
                    "unconfirmed" => assert!(matches!(
                        result,
                        Err(CoreError::Refused {
                            code: "work_item_unconfirmed",
                            ..
                        })
                    )),
                    "lost-viewer" => {
                        assert!(result.is_err());
                        let read = pull_work_items(Forge::Azure, dir.path(), 10).await.unwrap();
                        assert!(!read.can_edit && read.scope.is_empty());
                    }
                    _ => assert!(result.is_err()),
                }
                assert_eq!(
                    writes.load(Ordering::SeqCst),
                    usize::from(mode == "unconfirmed")
                );
            },
        )
        .await;
    }
}

#[tokio::test]
async fn boards_rejects_unsupported_forges_and_invalid_ids_before_running_any_command() {
    let dir = fixture();
    with_crew_fixture(
        Arc::new(|_, _, _| panic!("no Azure command expected")),
        async {
            for forge in [
                Forge::GitLab,
                Forge::GitHub,
                Forge::Forgejo,
                Forge::Bitbucket,
            ] {
                assert!(pull_work_items(forge, dir.path(), 10).await.is_err());
                assert!(
                    set_pull_work_item(forge, dir.path(), 10, &work_change())
                        .await
                        .is_err()
                );
            }
            for id in [0, u32::MAX] {
                let mut change = work_change();
                change.id = id;
                assert!(
                    set_pull_work_item(Forge::Azure, dir.path(), 10, &change)
                        .await
                        .is_err()
                );
                assert!(
                    pull_work_items(Forge::Azure, dir.path(), id.into())
                        .await
                        .is_err()
                );
            }
        },
    )
    .await;
}
