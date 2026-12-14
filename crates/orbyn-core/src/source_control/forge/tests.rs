use super::parse::{check_state, github_checks, github_rollup, parse_pull};
use super::process::{no_such_pull, run_owned};
use std::process::Stdio;
use std::time::Duration;

use orbyn_contracts::{MergePull, PullChecks, ReviewLineComment};
use serde_json::{Value, json};
use tokio::process::Command;

use super::create::number_from_url;
use super::details::{
    DETAILS_PAGE_ROUNDS, DETAILS_PAGE_SIZE, DetailsOutcome, PageKind, PendingPage,
    classify_details, details_batch, details_query, graphql_reset, page_query, parse_details,
};
use super::github::{github_threads, parse_github_event};
use super::gitlab::gitlab_conversation;
use super::merge::{
    check_head, head_changed, head_in, head_moved, head_precheck_needed, merge_args,
    strip_agent_credits,
};
use super::review::review_payload;
use super::status::auth_accounts;
use super::*;
use crate::error::CoreError;

#[tokio::test]
async fn codeql_14_pull_creation_validates_branch_operands_before_spawning() {
    let dir = crate::testing::TempDir::new();
    // An absent cwd prevents even the unchanged implementation from starting a CLI.
    let absent = dir.path().join("absent");
    for forge in [Forge::GitHub, Forge::GitLab] {
        for (branch, base) in [
            ("--help", Some("main")),
            ("feature/safe", Some("--help")),
            ("feature/safe", Some("")),
            ("feature/safe", Some("main\nother")),
        ] {
            let error = create_pull(forge, &absent, branch, "Title", "Body", base)
                .await
                .unwrap_err();
            assert!(matches!(error, CoreError::Invalid(_)), "{forge:?}: {error}");
        }
    }
    // A valid operand reaches the forge dispatch, rather than the invalid-input guard.
    let error = create_pull(
        Forge::Bitbucket,
        &absent,
        "feature/safe",
        "--help; title",
        "$(literal) body",
        Some("main"),
    )
    .await
    .unwrap_err();
    assert!(matches!(error, CoreError::Unsupported(_)), "{error}");
}

#[tokio::test]
async fn codeql_14_pull_updates_use_the_same_base_operand_boundary() {
    let dir = crate::testing::TempDir::new();
    let absent = dir.path().join("absent");
    for forge in [Forge::GitHub, Forge::GitLab] {
        for base in ["--help", "", "main\nother", "main\0other"] {
            let update: orbyn_contracts::UpdatePull =
                serde_json::from_value(json!({ "base": base })).unwrap();
            let error = update_pull(forge, &absent, 1, &update).await.unwrap_err();
            assert!(matches!(error, CoreError::Invalid(_)), "{forge:?}: {error}");
        }
    }
}

#[test]
fn a_committed_timeline_event_takes_its_author_date_message_and_sha() {
    let commit = serde_json::json!({
        "event": "committed",
        "sha": "abc123",
        "author": { "name": "Ada", "email": "ada@example.com", "date": "2026-11-05T01:02:03Z" },
        "committer": { "name": "GitHub", "date": "2026-11-05T01:05:00Z" },
        "message": "Fix the redirect\n\nLong body."
    });
    let parsed = parse_github_event(&commit);
    assert_eq!(parsed.id, "abc123");
    assert_eq!(parsed.actor.as_deref(), Some("Ada"));
    assert_eq!(parsed.created_at.as_deref(), Some("2026-11-05T01:05:00Z"));
    assert_eq!(parsed.text.as_deref(), Some("Fix the redirect"));
    // Other events keep their own fields.
    let other = serde_json::json!({ "event": "commented", "id": 7, "actor": { "login": "sam" }, "created_at": "2026-11-05T02:00:00Z", "body": "Looks good" });
    let parsed = parse_github_event(&other);
    assert_eq!(parsed.id, "7");
    assert_eq!(parsed.actor.as_deref(), Some("sam"));
    assert_eq!(parsed.text.as_deref(), Some("Looks good"));
}

#[test]
fn the_graphql_reset_is_read_from_the_rate_limit_answer() {
    assert_eq!(
        graphql_reset(r#"{"resources":{"core":{"reset":1},"graphql":{"reset":1762600000}}}"#),
        Some(1_762_600_000)
    );
    assert_eq!(graphql_reset("not json"), None);
    assert_eq!(graphql_reset(r#"{"resources":{}}"#), None);
}

#[test]
fn the_head_the_person_saw_goes_to_the_forge() {
    let options = MergePull {
        method: "squash".into(),
        auto: false,
        delete_branch: false,
        subject: None,
        body: None,
        strip_credits: false,
        remove_agent_credits: None,
        expected_head: Some("abc123".into()),
    };
    let github = merge_args(Forge::GitHub, "7", &options, None);
    assert_eq!(
        github,
        [
            "pr",
            "merge",
            "7",
            "--squash",
            "--match-head-commit",
            "abc123"
        ]
    );
    let gitlab = merge_args(Forge::GitLab, "7", &options, None);
    assert_eq!(
        gitlab,
        ["mr", "merge", "7", "--yes", "--squash", "--sha", "abc123"]
    );
    let rebase = MergePull {
        method: "rebase".into(),
        ..options.clone()
    };
    assert!(
        !merge_args(Forge::GitLab, "7", &rebase, None)
            .iter()
            .any(|arg| arg == "--sha")
    );
    assert!(
        merge_args(Forge::GitHub, "7", &rebase, None)
            .iter()
            .any(|arg| arg == "--match-head-commit")
    );
    let none = MergePull {
        expected_head: None,
        ..options
    };
    assert!(
        !merge_args(Forge::GitHub, "7", &none, None)
            .iter()
            .any(|arg| arg.contains("head"))
    );
}

#[test]
fn only_forges_without_a_head_flag_and_a_gitlab_rebase_read_the_head_first() {
    assert!(!head_precheck_needed(Forge::GitHub, "squash"));
    assert!(!head_precheck_needed(Forge::GitHub, "rebase"));
    assert!(!head_precheck_needed(Forge::GitLab, "squash"));
    assert!(!head_precheck_needed(Forge::GitLab, "merge"));
    assert!(head_precheck_needed(Forge::GitLab, "rebase"));
    for forge in [Forge::Azure, Forge::Forgejo, Forge::Bitbucket] {
        assert!(head_precheck_needed(forge, "squash"));
    }
}

#[test]
fn each_forge_names_its_head_in_its_own_record() {
    assert_eq!(
        head_in(Forge::GitLab, &json!({ "sha": "g1" })).as_deref(),
        Some("g1")
    );
    assert_eq!(
        head_in(
            Forge::Azure,
            &json!({ "lastMergeSourceCommit": { "commitId": "a1" } })
        )
        .as_deref(),
        Some("a1")
    );
    assert_eq!(
        head_in(Forge::Forgejo, &json!({ "head": { "sha": "f1" } })).as_deref(),
        Some("f1")
    );
    assert_eq!(head_in(Forge::GitLab, &json!({ "sha": "" })), None);
    assert_eq!(head_in(Forge::Azure, &json!({})), None);
    assert_eq!(head_in(Forge::Bitbucket, &json!({ "sha": "x" })), None);
}

#[test]
fn the_head_check_merges_on_a_match_refuses_a_mismatch_and_fails_closed() {
    assert!(check_head("abc", Ok("abc".into())).is_ok());
    assert!(matches!(
        check_head("abc", Ok("def".into())),
        Err(CoreError::PullHeadChanged)
    ));
    let unreadable = check_head("abc", Err(CoreError::Git("boom".into())));
    assert!(matches!(&unreadable, Err(CoreError::Git(message)) if message.contains("not merged")));
    assert!(matches!(
        check_head("abc", Err(CoreError::Unsupported("no".into()))),
        Err(CoreError::Unsupported(_))
    ));
}

#[test]
fn a_refusal_for_a_moved_head_is_its_own_error() {
    let github = Forge::GitHub;
    assert!(head_changed(
        github,
        "X Pull request #4 is not mergeable: Head branch was modified. Review and try the merge again."
    ));
    assert!(matches!(
        head_moved(
            github,
            CoreError::Git(
                "GraphQL: Head branch was modified. Review and try the merge again.".into()
            )
        ),
        CoreError::PullHeadChanged
    ));
    // Other failures keep their own words.
    assert!(matches!(
        head_moved(github, CoreError::Git("merge conflict".into())),
        CoreError::Git(_)
    ));
    assert!(head_changed(
        Forge::GitLab,
        "405: SHA does not match HEAD of source branch"
    ));
    // A message that only mentions a head commit is not a moved head.
    assert!(!head_changed(
        Forge::GitHub,
        "could not find the head commit"
    ));
    assert!(!head_changed(Forge::Forgejo, "Head branch was modified"));
    assert_eq!(CoreError::PullHeadChanged.code(), "pull_head_changed");
    assert_eq!(CoreError::PullHeadChanged.status(), 409);
}

#[test]
fn only_a_forges_no_such_pull_request_answer_is_matched() {
    let github = Forge::GitHub;
    assert!(no_such_pull(
        github,
        "GraphQL: Could not resolve to a PullRequest with the number of 5. (repository.pullRequest)"
    ));
    // The branch form is not a numbered answer, and a proxy's bare 404 page is not GitLab's.
    assert!(!no_such_pull(
        github,
        "no pull requests found for branch \"x\""
    ));
    assert!(!no_such_pull(
        Forge::GitLab,
        "<html>404 Not Found</html> from a proxy"
    ));
    assert!(no_such_pull(
        Forge::GitLab,
        "GET https://x/api/v4/projects/1/merge_requests/9: 404 Not Found"
    ));
    assert!(no_such_pull(
        Forge::Azure,
        "TF401180: The requested pull request was not found."
    ));
    // Auth, rate limit and server failures keep their own wording.
    assert!(!no_such_pull(
        github,
        "HTTP 401: Bad credentials (https://api.github.com/graphql)"
    ));
    assert!(!no_such_pull(github, "API rate limit exceeded"));
    assert!(!no_such_pull(github, "HTTP 502: Bad Gateway"));
    assert!(!no_such_pull(Forge::GitLab, "401 Unauthorized"));
    assert!(!no_such_pull(
        Forge::Azure,
        "Please run 'az login' to setup account."
    ));
    assert!(!no_such_pull(Forge::Forgejo, "404 Not Found"));
}

#[tokio::test]
async fn a_finished_forge_cli_does_not_leave_helpers_running() {
    let dir = crate::testing::TempDir::new();
    let pid_file = dir.path().join("pid");
    let mut builder = Command::new("git");
    #[cfg(unix)]
    let alias = format!(
        "alias.detach=!perl -e 'open(F, \">{p}.tmp\"); print F $$; close F; rename(\"{p}.tmp\", \"{p}\"); sleep 600' & while [ ! -f '{p}' ]; do :; done",
        p = pid_file.display()
    );
    #[cfg(windows)]
    let alias = {
        builder.env("ORBYN_FORGE_PID_FILE", &pid_file);
        "alias.detach=!powershell -NoProfile -NonInteractive -Command '$p = Start-Process -FilePath $env:ComSpec -ArgumentList \"/d\",\"/c\",\"ping -n 60 127.0.0.1 >nul\" -PassThru -WindowStyle Hidden; Set-Content -LiteralPath $env:ORBYN_FORGE_PID_FILE -Value $p.Id'"
            .to_owned()
    };
    builder
        .args(["-c", &alias, "detach"])
        .current_dir(dir.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = tokio::time::timeout(Duration::from_secs(5), run_owned(builder, None)).await;
    assert!(out.unwrap().unwrap().status.success());
    let pid = crate::testing::sleeper_pid(&pid_file).await;
    crate::testing::assert_process_reaped(pid, "the forge CLI").await;
}

#[test]
fn forge_comes_from_the_host_alone() {
    assert_eq!(Forge::of_remote("git@github.com:a/b.git"), Forge::GitHub);
    assert_eq!(Forge::of_remote("git@gitlab.com:a/b.git"), Forge::GitLab);
    assert_eq!(
        Forge::of_remote("https://gitlab.acme.dev/a/b"),
        Forge::GitLab
    );
    assert_eq!(
        Forge::of_remote("https://github.com/gitlab/b"),
        Forge::GitHub
    );
    assert_eq!(
        Forge::of_remote("ssh://git@gitlab.x.io:2222/a/b"),
        Forge::GitLab
    );
    assert_eq!(
        Forge::of_remote("https://dev.azure.com/o/p/_git/r"),
        Forge::Azure
    );
    assert_eq!(
        Forge::of_remote("https://o.visualstudio.com/p/_git/r"),
        Forge::Azure
    );
    assert_eq!(
        Forge::of_remote("git@bitbucket.org:a/b.git"),
        Forge::Bitbucket
    );
    assert_eq!(Forge::of_remote("https://codeberg.org/a/b"), Forge::Forgejo);
    assert_eq!(
        Forge::of_remote("https://git.corp.example/a/b"),
        Forge::GitHub
    );
}

#[test]
fn a_github_row_carries_check_counts_from_its_own_rollup() {
    let row = json!({
        "number": 7, "title": "T", "url": "u", "state": "OPEN",
        "headRefName": "a", "baseRefName": "b",
        "statusCheckRollup": [
            { "name": "ci", "status": "COMPLETED", "conclusion": "SUCCESS" },
            { "name": "lint", "status": "COMPLETED", "conclusion": "FAILURE" },
            { "name": "e2e", "status": "IN_PROGRESS", "conclusion": "" },
            { "context": "ci/legacy", "state": "ERROR" },
        ],
    });
    let pull = parse_pull(&row).unwrap();
    let checks = pull.checks.unwrap();
    assert_eq!(
        (checks.total, checks.passing, checks.failing, checks.running),
        (4, 1, 2, 1)
    );
    assert_eq!(checks.failing_names, ["lint", "ci/legacy"]);
    assert_eq!(pull.checks_state.as_deref(), Some("fail"));
    let bare = json!({ "number": 1, "title": "T", "url": "u", "state": "OPEN" });
    assert!(parse_pull(&bare).unwrap().checks.is_none());
}

#[test]
fn every_forge_reads_into_one_shape() {
    let hub = json!({
        "number": 7, "title": "T", "url": "https://x/7", "state": "MERGED",
        "headRefName": "feat", "baseRefName": "main", "author": { "login": "a" },
        "isDraft": true, "reviewDecision": "APPROVED", "labels": [{ "name": "bug" }],
        "statusCheckRollup": [{ "status": "COMPLETED", "conclusion": "FAILURE" }],
    });
    let pull = parse_pull(&hub).unwrap();
    assert_eq!(pull.state, "merged");
    assert_eq!(pull.author.as_deref(), Some("a"));
    assert!(pull.draft);
    assert_eq!(pull.labels, ["bug"]);
    assert_eq!(pull.review_state.as_deref(), Some("approved"));
    assert_eq!(pull.checks_state.as_deref(), Some("fail"));
    let lab = json!({
        "iid": 9, "title": "T", "web_url": "https://x/9", "state": "opened",
        "source_branch": "feat", "target_branch": "main", "author": { "username": "b" },
        "labels": ["ui"],
    });
    let pull = parse_pull(&lab).unwrap();
    assert_eq!((pull.number, pull.state.as_str()), (9, "open"));
    assert_eq!(pull.head, "feat");
    assert_eq!(pull.labels, ["ui"]);
    let azure = json!({
        "pullRequestId": 4, "title": "T", "status": "completed",
        "sourceRefName": "refs/heads/feat", "targetRefName": "refs/heads/main",
        "createdBy": { "displayName": "C" },
    });
    let pull = parse_pull(&azure).unwrap();
    assert_eq!(
        (pull.state.as_str(), pull.head.as_str(), pull.base.as_str()),
        ("merged", "feat", "main")
    );
    assert_eq!(pull.author.as_deref(), Some("C"));
    let forgejo = json!({ "index": 5, "title": "T", "state": "open", "head": "h", "base": "b", "poster": "d" });
    assert_eq!(parse_pull(&forgejo).unwrap().number, 5);
    assert!(parse_pull(&json!({ "title": "no number" })).is_none());
}

#[test]
fn pull_numbers_come_from_the_url() {
    assert_eq!(
        number_from_url("https://github.com/a/b/pull/12\n".trim()),
        Some(12)
    );
    assert_eq!(number_from_url("https://x/a/-/merge_requests/3/"), Some(3));
    assert_eq!(number_from_url("azure:44"), Some(44));
    assert_eq!(number_from_url("not a url"), None);
}

#[test]
fn a_check_url_names_at_most_a_fifteen_digit_run() {
    for (url, run) in [
        ("https://github.com/o/r/actions/runs/123/job/456", Some(123)),
        ("https://github.com/o/r/actions/runs/123", Some(123)),
        ("https://github.com/o/r/actions/runs/123/", Some(123)),
        ("https://github.com/o/r/actions/runs/123?check=1", Some(123)),
        (
            "https://github.com/o/r/actions/runs/123456789012345",
            Some(123_456_789_012_345),
        ),
        ("https://github.com/o/r/actions/runs/", None),
        ("https://github.com/o/r/actions/runs/abc", None),
        ("https://github.com/o/r/actions/runs/12a/job/3", None),
        ("https://github.com/o/r/actions/runs/1234567890123456", None),
        ("https://github.com/o/r/actions/runs", None),
        ("https://github.com/o/r/pull/1", None),
        ("", None),
    ] {
        assert_eq!(run_id_of(url), run, "{url}");
    }
}

#[test]
fn credit_lines_leave_the_message_and_other_lines_stay() {
    let message = "Fix the thing\n\nCo-Authored-By: Claude Opus <noreply@anthropic.com>\n\
                   Co-authored-by: Sam <sam@example.com>\n\n🤖 Generated with [Claude Code](x)\n";
    assert_eq!(
        strip_agent_credits(message),
        "Fix the thing\n\nCo-authored-by: Sam <sam@example.com>"
    );
}

#[test]
fn check_words_come_from_status_and_conclusion() {
    assert_eq!(check_state("COMPLETED", "SUCCESS"), "pass");
    assert_eq!(check_state("COMPLETED", "TIMED_OUT"), "fail");
    assert_eq!(check_state("IN_PROGRESS", ""), "pending");
    assert_eq!(check_state("SUCCESS", ""), "pass");
    assert_eq!(check_state("failed", ""), "fail");
}

fn rolled(entries: Value) -> (PullChecks, String) {
    let row = json!({ "statusCheckRollup": entries });
    (github_checks(&row).unwrap(), github_rollup(&row).unwrap())
}

#[test]
fn rollup_entries_count_by_completion_then_conclusion() {
    let run = |status: &str, conclusion: &str| json!({ "name": "c", "status": status, "conclusion": conclusion });
    let context = |state: &str| json!({ "context": "c", "state": state });
    // (entry, passing, failing, running) with a total of one each.
    let table = [
        (run("COMPLETED", "SUCCESS"), 1, 0, 0),
        (run("COMPLETED", "FAILURE"), 0, 1, 0),
        (run("COMPLETED", "TIMED_OUT"), 0, 1, 0),
        (run("COMPLETED", "CANCELLED"), 0, 1, 0),
        (run("COMPLETED", "ACTION_REQUIRED"), 0, 1, 0),
        (run("COMPLETED", "STARTUP_FAILURE"), 0, 1, 0),
        (run("COMPLETED", "STALE"), 0, 0, 0),
        (run("COMPLETED", "NEUTRAL"), 0, 0, 0),
        (run("COMPLETED", "SKIPPED"), 0, 0, 0),
        (run("IN_PROGRESS", ""), 0, 0, 1),
        (run("QUEUED", ""), 0, 0, 1),
        (run("WAITING", ""), 0, 0, 1),
        // Not completed, so a stale conclusion does not count.
        (run("IN_PROGRESS", "FAILURE"), 0, 0, 1),
        (context("SUCCESS"), 1, 0, 0),
        (context("FAILURE"), 0, 1, 0),
        (context("ERROR"), 0, 1, 0),
        (context("PENDING"), 0, 0, 1),
        (context("EXPECTED"), 0, 0, 1),
    ];
    for (entry, passing, failing, running) in table {
        let (checks, _) = rolled(json!([entry.clone()]));
        assert_eq!(
            (checks.total, checks.passing, checks.failing, checks.running),
            (1, passing, failing, running),
            "{entry}"
        );
    }
}

#[test]
fn the_rollup_word_follows_the_counts() {
    let run = |status: &str, conclusion: &str| json!({ "name": "c", "status": status, "conclusion": conclusion });
    assert_eq!(rolled(json!([])).1, "none");
    assert_eq!(rolled(json!([run("COMPLETED", "SKIPPED")])).1, "pass");
    assert_eq!(
        rolled(json!([run("COMPLETED", "SUCCESS"), run("QUEUED", "")])).1,
        "pending"
    );
    assert_eq!(
        rolled(json!([
            run("COMPLETED", "ACTION_REQUIRED"),
            run("QUEUED", "")
        ]))
        .1,
        "fail"
    );
}

#[test]
fn failing_names_are_capped() {
    let many: Vec<Value> = (0..30)
        .map(|n| json!({ "name": format!("c{n}"), "status": "COMPLETED", "conclusion": "FAILURE" }))
        .collect();
    let (checks, _) = rolled(json!(many));
    assert_eq!((checks.failing, checks.failing_names.len()), (30, 20));
}

#[test]
fn review_head_is_optional_for_old_clients_and_pins_plain_approvals() {
    let legacy: orbyn_contracts::SubmitReview =
        serde_json::from_value(json!({"event": "approve"})).unwrap();
    assert!(legacy.expected_head.is_none());
    let review: orbyn_contracts::SubmitReview =
        serde_json::from_value(json!({"event": "approve", "expected_head": "abcd"})).unwrap();
    let payload = review_payload(
        &review.event,
        &review.body,
        &review.comments,
        review.expected_head.as_deref(),
    );
    assert_eq!(payload["commit_id"], "abcd");
    assert_eq!(payload["event"], "APPROVE");
}

#[test]
fn a_review_with_lines_keeps_every_line() {
    let payload = review_payload(
        "request_changes",
        "See notes",
        &[ReviewLineComment {
            path: "a.rs".into(),
            line: 3,
            body: "Hm".into(),
        }],
        Some("reviewed"),
    );
    assert_eq!(payload["commit_id"], "reviewed");
    assert!(
        review_payload("comment", "legacy", &[], None)
            .get("commit_id")
            .is_none()
    );
    assert_eq!(payload["event"], "REQUEST_CHANGES");
    assert_eq!(payload["comments"][0]["side"], "RIGHT");
}

#[tokio::test]
async fn gitlab_review_preserves_first_error_but_blocks_replay_after_a_discussion() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let dir = crate::testing::TempDir::new();
    for (event, lines, fail_at) in [
        ("comment", 2, 1),
        ("comment", 2, 2),
        ("comment", 1, 2),
        ("approve", 1, 2),
    ] {
        let review = orbyn_contracts::SubmitReview {
            expected_head: Some("seen".into()),
            event: event.into(),
            body: if event == "approve" {
                String::new()
            } else {
                "Summary".into()
            },
            comments: (1..=lines)
                .map(|line| ReviewLineComment {
                    path: "a.rs".into(),
                    line,
                    body: "Check this.".into(),
                })
                .collect(),
        };
        let writes = Arc::new(AtomicUsize::new(0));
        let attempts = writes.clone();
        let error = super::process::with_crew_fixture(
            Arc::new(move |forge, _, args| {
                assert_eq!(forge, Forge::GitLab);
                if args.starts_with(&["mr", "view"]) {
                    return Ok(
                        json!({"iid":7,"sha":"seen","diff_refs":{"base_sha":"base"}}).to_string(),
                    );
                }
                let attempt = attempts.fetch_add(1, Ordering::SeqCst) + 1;
                if attempt <= lines as usize {
                    assert!(args.contains(&"projects/:id/merge_requests/7/discussions"));
                } else if event == "approve" {
                    assert!(args.contains(&"projects/:id/merge_requests/7/approve"));
                    assert!(args.contains(&"sha=seen"));
                } else {
                    assert!(args.starts_with(&["mr", "note"]));
                }
                if attempt == fail_at {
                    Err(CoreError::Git("refused".into()))
                } else {
                    Ok("{}".into())
                }
            }),
            submit_review(Forge::GitLab, dir.path(), 7, &review),
        )
        .await
        .unwrap_err();
        assert_eq!(writes.load(Ordering::SeqCst), fail_at);
        if fail_at == 1 {
            assert!(matches!(error, CoreError::Git(message) if message == "refused"));
        } else {
            assert!(matches!(error, CoreError::ReviewIncomplete));
        }
    }
}

#[tokio::test]
async fn gitlab_approval_posts_only_explicit_notes_and_rechecks_before_voting() {
    use std::sync::{Arc, Mutex};

    let dir = crate::testing::TempDir::new();
    for (body, failure) in [
        ("", ""),
        ("   ", ""),
        ("Ship it.", ""),
        ("Ship it.", "note"),
        ("Ship it.", "moved"),
        ("Ship it.", "vote"),
    ] {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let trace = calls.clone();
        let review = orbyn_contracts::SubmitReview {
            expected_head: Some("seen".into()),
            event: "approve".into(),
            body: body.into(),
            comments: vec![],
        };
        let result = super::process::with_crew_fixture(
            Arc::new(move |forge, _, args| {
                assert_eq!(forge, Forge::GitLab);
                let mut log = trace.lock().unwrap();
                if args.starts_with(&["mr", "view"]) {
                    let moved = failure == "moved" && log.last() == Some(&"note");
                    log.push("head");
                    return Ok(json!({"sha": if moved { "new" } else { "seen" }}).to_string());
                }
                if args.starts_with(&["mr", "note"]) {
                    assert_eq!(args, &["mr", "note", "7", "--message", "Ship it."]);
                    log.push("note");
                } else {
                    assert!(args.contains(&"projects/:id/merge_requests/7/approve"));
                    assert!(args.contains(&"sha=seen"));
                    log.push("vote");
                }
                if log.last() == Some(&failure) {
                    return Err(CoreError::Git("refused".into()));
                }
                Ok("{}".into())
            }),
            submit_review(Forge::GitLab, dir.path(), 7, &review),
        )
        .await;
        let expected = match failure {
            "note" => {
                assert!(matches!(result, Err(CoreError::Git(_))));
                vec!["head", "note"]
            }
            "moved" | "vote" => {
                assert!(matches!(result, Err(CoreError::ReviewIncomplete)));
                let mut sequence = vec!["head", "note", "head"];
                if failure == "vote" {
                    sequence.push("vote");
                }
                sequence
            }
            _ => {
                result.unwrap();
                if body.trim().is_empty() {
                    vec!["head", "vote"]
                } else {
                    vec!["head", "note", "head", "vote"]
                }
            }
        };
        assert_eq!(*calls.lock().unwrap(), expected);
    }
}

#[test]
fn gitlab_discussions_split_into_comments_and_threads() {
    let discussions = vec![
        json!({ "id": "d1", "notes": [{
            "id": 1, "body": "fix", "resolvable": true, "resolved": false,
            "author": { "username": "a" },
            "position": { "new_path": "x.rs", "new_line": 4 },
        }]}),
        json!({ "id": "d2", "notes": [{ "id": 2, "body": "hello", "resolvable": false }]}),
        json!({ "id": "d3", "notes": [{ "id": 3, "body": "merged", "system": true }]}),
    ];
    let conversation = gitlab_conversation(&discussions);
    assert_eq!(conversation.threads.len(), 1);
    assert_eq!(conversation.threads[0].line, Some(4));
    assert_eq!(conversation.comments.len(), 1);
}

#[test]
fn github_threads_are_read_from_graphql() {
    let reply = json!({ "data": { "repository": { "pullRequest": { "reviewThreads": { "nodes": [{
        "id": "T1", "isResolved": true, "path": "a.rs", "line": 2,
        "comments": { "nodes": [{ "databaseId": 11, "body": "b", "author": { "login": "z" } }] },
    }]}}}}});
    let threads = github_threads(&reply);
    assert!(threads[0].resolved);
    assert_eq!(threads[0].comments[0].id, "11");
    assert_eq!(threads[0].comments[0].author.as_deref(), Some("z"));
}

#[test]
fn accounts_are_read_without_any_token() {
    let output =
        "github.com\n  ✓ Logged in to github.com account octo (keyring)\n  - Token: gho_****\n";
    assert_eq!(auth_accounts(output), ["octo"]);
}

fn details_response() -> Value {
    json!({ "data": {
        "viewer": { "login": "Me" },
        "repository": {
            "p3": {
                "createdAt": "2026-01-02T03:04:05Z",
                "mergeable": "CONFLICTING",
                "reviewRequests": { "pageInfo": {"hasNextPage": false}, "nodes": [
                    { "requestedReviewer": { "__typename": "User", "login": "sam" } },
                    { "requestedReviewer": { "__typename": "Team", "slug": "core" } },
                    { "requestedReviewer": { "__typename": "Bot" } },
                ] },
                "latestReviews": { "pageInfo": {"hasNextPage": false}, "nodes": [
                    { "author": null, "state": "APPROVED" },
                    { "author": { "login": "me" }, "state": "CHANGES_REQUESTED" },
                ] },
                "comments": { "totalCount": 2 },
                "reviews": { "totalCount": 2, "pageInfo": {"hasNextPage": false}, "nodes": [
                    { "comments": { "totalCount": 3 } },
                    { "comments": { "totalCount": 0 } },
                ] },
            },
            "p4": {
                "createdAt": "2026-02-02T00:00:00Z",
                "mergeable": "MERGEABLE",
                "reviewRequests": { "pageInfo": {"hasNextPage": false}, "nodes": [] },
                "latestReviews": { "pageInfo": {"hasNextPage": false}, "nodes": [] },
                "comments": { "totalCount": 0 },
                "reviews": { "totalCount": 0, "pageInfo": {"hasNextPage": false}, "nodes": [] },
            },
            "p5": null,
            "p6": { "comments": { "totalCount": 1 } },
        },
    } })
}

#[test]
fn the_details_response_merges_per_pull_request() {
    let details = parse_details(&details_response(), "proj", &[3, 4, 5, 6, 7]);
    // A pull request that is missing, null or incomplete has no entry at all.
    assert_eq!(
        details
            .keys()
            .copied()
            .collect::<std::collections::BTreeSet<_>>(),
        [3, 4].into()
    );
    let three = &details[&3];
    assert_eq!(three.project_id, "proj");
    assert_eq!(three.created_at.as_deref(), Some("2026-01-02T03:04:05Z"));
    // Conversation comments plus every review's comments.
    assert_eq!(three.comment_count, Some(5));
    let reviewers = three.requested_reviewers.as_ref().unwrap();
    assert_eq!(
        reviewers
            .iter()
            .map(|r| (r.name.as_str(), r.kind.as_str()))
            .collect::<Vec<_>>(),
        [("sam", "user"), ("core", "team")]
    );
    // The viewer is matched ignoring case, and a null author is skipped.
    assert_eq!(
        three.viewer_review_state.as_deref(),
        Some("changes_requested")
    );
    // The forge's MERGEABLE/CONFLICTING/UNKNOWN words, in the contract's own spelling.
    assert_eq!(three.mergeable.as_deref(), Some("conflicting"));
    let four = &details[&4];
    assert_eq!(four.requested_reviewers.as_deref(), Some(&[][..]));
    assert_eq!(four.viewer_review_state.as_deref(), Some("none"));
    assert_eq!(four.comment_count, Some(0));
    assert_eq!(four.mergeable.as_deref(), Some("mergeable"));
}

#[test]
fn without_a_viewer_the_review_state_is_absent_not_none() {
    let mut response = details_response();
    response["data"]["viewer"] = Value::Null;
    let details = parse_details(&response, "proj", &[3]);
    assert_eq!(details[&3].viewer_review_state, None);
    assert_eq!(details[&3].comment_count, Some(5));
}

#[test]
fn details_are_absent_when_the_batch_fails_or_the_limit_is_spent() {
    let ok = details_response().to_string();
    assert!(matches!(
        classify_details(true, &ok, "", "p", &[3]),
        DetailsOutcome::Details(found) if found.len() == 1
    ));
    for (success, stdout, stderr) in [
        (false, "", "GraphQL: API rate limit already exceeded"),
        (false, r#"{"errors":[{"type":"RATE_LIMITED"}]}"#, ""),
    ] {
        assert_eq!(
            classify_details(success, stdout, stderr, "p", &[3]),
            DetailsOutcome::RateLimited
        );
    }
    for (success, stdout) in [
        (false, ""),
        (true, "not json"),
        (
            true,
            r#"{"data":{},"errors":[{"message":"Could not resolve"}]}"#,
        ),
    ] {
        assert_eq!(
            classify_details(success, stdout, "", "p", &[3]),
            DetailsOutcome::Unavailable
        );
    }
}

#[test]
fn errors_beside_data_keep_every_row_that_came_back() {
    let mut response = details_response();
    // p5 is null, and an error inside p4 nulled a node of an otherwise whole row.
    response["errors"] = json!([
        { "type": "NOT_FOUND", "path": ["repository", "p5"] },
        { "type": "FORBIDDEN", "path": ["repository", "p4", "reviewRequests", "nodes", 0, "requestedReviewer"] },
    ]);
    let outcome = classify_details(false, &response.to_string(), "", "p", &[3, 4, 5]);
    let DetailsOutcome::Details(found) = outcome else {
        panic!("rows with data are kept: {outcome:?}");
    };
    assert_eq!(found.keys().copied().collect::<Vec<_>>(), [3]);
}

#[test]
fn the_details_query_names_one_alias_per_pull_request() {
    let query = details_query(&[3, 40]);
    assert!(query.contains("viewer{login}"));
    assert!(
        query.contains("p3:pullRequest(number:3)") && query.contains("p40:pullRequest(number:40)")
    );
    assert_eq!(query.matches("pullRequest(").count(), 2);
    assert_eq!(
        query
            .matches(
                "latestOpinionatedReviews(first:100,writersOnly:true){totalCount pageInfo{hasNextPage} nodes{state}}"
            )
            .count(),
        2
    );
    assert!(query.contains("reviews(first:100){totalCount pageInfo{hasNextPage} nodes"));
    // Both review connections name the page after them, so a read can continue instead of
    // stopping at fifty.
    assert!(query.contains("latestReviews(first:50){pageInfo{hasNextPage endCursor} nodes"));
    assert!(query.contains("reviewRequests(first:50){pageInfo{hasNextPage endCursor} nodes"));
    assert_eq!(query.matches("mergeable").count(), 2);
    assert_eq!(super::details::DETAILS_BATCH, 25);
    assert_eq!(super::details::DETAILS_ROW_LIMIT, 100);
    assert_eq!(super::details::DETAILS_TIMEOUT, Duration::from_secs(20));
    assert_eq!(DETAILS_PAGE_SIZE, 50);
    assert_eq!(DETAILS_PAGE_ROUNDS, 3);
    // The read is bounded: first page plus three follow-ups of fifty each.
    assert_eq!((1 + DETAILS_PAGE_ROUNDS) * DETAILS_PAGE_SIZE, 200);
}

#[test]
fn a_page_query_reads_each_pending_connection_after_its_own_cursor() {
    let pending = vec![
        PendingPage {
            number: 3,
            kind: PageKind::Requests,
            cursor: "r1".into(),
        },
        PendingPage {
            number: 3,
            kind: PageKind::Reviews,
            cursor: "v1".into(),
        },
        PendingPage {
            number: 4,
            kind: PageKind::Reviews,
            cursor: "v4".into(),
        },
    ];
    let query = page_query(&pending);
    assert_eq!(query.matches("pullRequest(").count(), 2);
    assert!(query.contains(
        r#"p3:pullRequest(number:3){reviewRequests(first:50,after:"r1"){pageInfo{hasNextPage endCursor} nodes"#
    ));
    assert!(query.contains(r#"latestReviews(first:50,after:"v1"){pageInfo"#));
    assert!(query.contains(r#"p4:pullRequest(number:4){latestReviews(first:50,after:"v4")"#));
    // An opaque cursor is escaped into the query, never pasted in raw.
    let escaped = page_query(&[PendingPage {
        number: 7,
        kind: PageKind::Requests,
        cursor: "a\"b\\c".into(),
    }]);
    assert!(escaped.contains(r#"after:"a\"b\\c""#));
}

#[test]
fn details_carry_whether_the_forge_can_merge() {
    let details = parse_details(&details_response(), "proj", &[3, 4]);
    assert_eq!(details[&3].mergeable.as_deref(), Some("conflicting"));
    assert_eq!(details[&4].mergeable.as_deref(), Some("mergeable"));
    // A forge that does not say leaves it absent, never a guessed word.
    let mut quiet = details_response();
    for number in [3, 4] {
        quiet["data"]["repository"][format!("p{number}")]
            .as_object_mut()
            .unwrap()
            .remove("mergeable");
    }
    let details = parse_details(&quiet, "proj", &[3, 4]);
    assert_eq!(details[&3].mergeable, None);
    assert_eq!(details[&4].mergeable, None);
    // The list reads it beside the other facts, so a row that only carries it still shows.
    let mut only = details_response();
    only["data"]["repository"]["p3"] = json!({ "mergeable": "UNKNOWN" });
    assert_eq!(
        parse_details(&only, "proj", &[3])[&3].mergeable.as_deref(),
        Some("unknown")
    );
}

#[test]
fn a_truncated_reviewer_connection_withholds_what_it_could_not_name() {
    let mut response = details_response();
    // Both connections report a page after this one, so neither can name everyone.
    response["data"]["repository"]["p3"]["reviewRequests"]["pageInfo"]["hasNextPage"] = true.into();
    response["data"]["repository"]["p3"]["latestReviews"]["pageInfo"]["hasNextPage"] = true.into();
    let details = parse_details(&response, "p", &[3]);
    assert_eq!(details[&3].requested_reviewers, None);
    assert_eq!(details[&3].viewer_review_state, None);
    // The facts that came back whole are still served.
    assert_eq!(details[&3].comment_count, Some(5));
    assert_eq!(
        details[&3].created_at.as_deref(),
        Some("2026-01-02T03:04:05Z")
    );
    assert_eq!(details[&3].mergeable.as_deref(), Some("conflicting"));
    // A connection that does not say whether it continues cannot be read as whole either.
    for bad in [
        Value::Null,
        json!({}),
        json!({"hasNextPage": null}),
        json!({"hasNextPage": "false"}),
    ] {
        let mut response = details_response();
        response["data"]["repository"]["p3"]["reviewRequests"]["pageInfo"] = bad.clone();
        response["data"]["repository"]["p3"]["latestReviews"]["pageInfo"] = bad;
        let details = parse_details(&response, "p", &[3]);
        assert_eq!(details[&3].requested_reviewers, None);
        assert_eq!(details[&3].viewer_review_state, None);
        assert_eq!(details[&3].comment_count, Some(5));
    }
}

/// A batched answer whose p3 review connections name a page after their first.
fn paged_details_response() -> Value {
    let mut response = details_response();
    response["data"]["repository"]["p3"]["reviewRequests"] = json!({
        "pageInfo": { "hasNextPage": true, "endCursor": "requests-1" },
        "nodes": [
            { "requestedReviewer": { "__typename": "User", "login": "sam" } },
        ],
    });
    response["data"]["repository"]["p3"]["latestReviews"] = json!({
        "pageInfo": { "hasNextPage": true, "endCursor": "reviews-1" },
        "nodes": [
            { "author": { "login": "them" }, "state": "COMMENTED" },
        ],
    });
    response
}

#[tokio::test]
async fn the_next_reviewer_and_review_pages_are_read_and_merged() {
    use std::sync::{Arc, Mutex};
    let first = paged_details_response();
    // The team page repeats sam: a page boundary must not list anyone twice.
    let second = json!({ "data": { "repository": { "p3": {
        "reviewRequests": { "pageInfo": { "hasNextPage": false }, "nodes": [
            { "requestedReviewer": { "__typename": "Team", "slug": "core" } },
            { "requestedReviewer": { "__typename": "User", "login": "sam" } },
        ] },
        "latestReviews": { "pageInfo": { "hasNextPage": false }, "nodes": [
            { "author": { "login": "me" }, "state": "APPROVED" },
        ] },
    } } } });
    let queries = Arc::new(Mutex::new(Vec::<String>::new()));
    let asked = queries.clone();
    let fixture = Arc::new(move |forge, _cwd: &Path, args: &[&str]| {
        assert_eq!(forge, Forge::GitHub);
        assert_eq!(&args[..2], &["api", "graphql"]);
        let query = args.last().unwrap().to_string();
        asked.lock().unwrap().push(query.clone());
        if query.contains("after:") {
            Ok(second.to_string())
        } else {
            Ok(first.to_string())
        }
    });
    let outcome = super::process::with_crew_fixture(fixture, async {
        details_batch(Forge::GitHub, Path::new("."), "proj", &[3]).await
    })
    .await;
    let DetailsOutcome::Details(found) = outcome else {
        panic!("both pages were read: {outcome:?}");
    };
    let row = &found[&3];
    assert_eq!(
        row.requested_reviewers
            .as_ref()
            .unwrap()
            .iter()
            .map(|reviewer| (reviewer.name.as_str(), reviewer.kind.as_str()))
            .collect::<Vec<_>>(),
        [("sam", "user"), ("core", "team")]
    );
    assert_eq!(row.viewer_review_state.as_deref(), Some("approved"));
    let seen = queries.lock().unwrap();
    assert_eq!(seen.len(), 2, "{seen:?}");
    let follow = &seen[1];
    assert_eq!(follow.matches("pullRequest(").count(), 1);
    assert!(follow.contains(r#"reviewRequests(first:50,after:"requests-1")"#));
    assert!(follow.contains(r#"latestReviews(first:50,after:"reviews-1")"#));
}

#[tokio::test]
async fn every_later_review_page_is_read_in_cursor_order() {
    use std::sync::{Arc, Mutex};
    let first = paged_details_response();
    let second = json!({ "data": { "repository": { "p3": {
        "reviewRequests": {
            "pageInfo": { "hasNextPage": true, "endCursor": "requests-2" },
            "nodes": [{ "requestedReviewer": { "__typename": "User", "login": "bea" } }],
        },
        "latestReviews": {
            "pageInfo": { "hasNextPage": true, "endCursor": "reviews-2" },
            "nodes": [{ "author": { "login": "them2" }, "state": "COMMENTED" }],
        },
    } } } });
    let third = json!({ "data": { "repository": { "p3": {
        "reviewRequests": { "pageInfo": { "hasNextPage": false }, "nodes": [
            { "requestedReviewer": { "__typename": "Team", "slug": "core" } },
        ] },
        "latestReviews": { "pageInfo": { "hasNextPage": false }, "nodes": [
            { "author": { "login": "me" }, "state": "DISMISSED" },
        ] },
    } } } });
    let queries = Arc::new(Mutex::new(Vec::<String>::new()));
    let asked = queries.clone();
    let fixture = Arc::new(move |_forge, _cwd: &Path, args: &[&str]| {
        let query = args.last().unwrap().to_string();
        asked.lock().unwrap().push(query.clone());
        if query.contains("requests-2") {
            Ok(third.to_string())
        } else if query.contains("after:") {
            Ok(second.to_string())
        } else {
            Ok(first.to_string())
        }
    });
    let outcome = super::process::with_crew_fixture(fixture, async {
        details_batch(Forge::GitHub, Path::new("."), "proj", &[3]).await
    })
    .await;
    let DetailsOutcome::Details(found) = outcome else {
        panic!("three pages were read: {outcome:?}");
    };
    let row = &found[&3];
    assert_eq!(
        row.requested_reviewers
            .as_ref()
            .unwrap()
            .iter()
            .map(|reviewer| reviewer.name.as_str())
            .collect::<Vec<_>>(),
        ["sam", "bea", "core"]
    );
    assert_eq!(row.viewer_review_state.as_deref(), Some("dismissed"));
    assert_eq!(queries.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn a_connection_past_the_page_cap_is_withheld_not_presented_as_complete() {
    use std::sync::{Arc, Mutex};
    let first = paged_details_response();
    let more = json!({ "data": { "repository": { "p3": {
        "reviewRequests": {
            "pageInfo": { "hasNextPage": true, "endCursor": "requests-more" },
            "nodes": [{ "requestedReviewer": { "__typename": "User", "login": "late" } }],
        },
        "latestReviews": {
            "pageInfo": { "hasNextPage": true, "endCursor": "reviews-more" },
            "nodes": [{ "author": { "login": "late" }, "state": "APPROVED" }],
        },
    } } } });
    let queries = Arc::new(Mutex::new(Vec::<String>::new()));
    let asked = queries.clone();
    let fixture = Arc::new(move |_forge, _cwd: &Path, args: &[&str]| {
        let query = args.last().unwrap().to_string();
        asked.lock().unwrap().push(query.clone());
        if query.contains("after:") {
            Ok(more.to_string())
        } else {
            Ok(first.to_string())
        }
    });
    let outcome = super::process::with_crew_fixture(fixture, async {
        details_batch(Forge::GitHub, Path::new("."), "proj", &[3]).await
    })
    .await;
    let DetailsOutcome::Details(found) = outcome else {
        panic!("the first page is still served: {outcome:?}");
    };
    let row = &found[&3];
    // A page past the cap is unknown, never a short list or a guessed state.
    assert_eq!(row.requested_reviewers, None);
    assert_eq!(row.viewer_review_state, None);
    // The facts the cap did not touch are still served.
    assert_eq!(row.comment_count, Some(5));
    assert_eq!(row.created_at.as_deref(), Some("2026-01-02T03:04:05Z"));
    assert_eq!(row.mergeable.as_deref(), Some("conflicting"));
    assert_eq!(
        queries.lock().unwrap().len(),
        1 + DETAILS_PAGE_ROUNDS,
        "the read stops at the cap"
    );
}

#[tokio::test]
async fn a_continuation_without_a_cursor_is_not_followed_and_stays_unknown() {
    use std::sync::{Arc, Mutex};
    let mut first = paged_details_response();
    for field in ["reviewRequests", "latestReviews"] {
        first["data"]["repository"]["p3"][field]["pageInfo"]
            .as_object_mut()
            .unwrap()
            .remove("endCursor");
    }
    let queries = Arc::new(Mutex::new(Vec::<String>::new()));
    let asked = queries.clone();
    let fixture = Arc::new(move |_forge, _cwd: &Path, args: &[&str]| {
        let query = args.last().unwrap().to_string();
        asked.lock().unwrap().push(query.clone());
        Ok(first.to_string())
    });
    let outcome = super::process::with_crew_fixture(fixture, async {
        details_batch(Forge::GitHub, Path::new("."), "proj", &[3]).await
    })
    .await;
    let DetailsOutcome::Details(found) = outcome else {
        panic!("the first page is still served: {outcome:?}");
    };
    let row = &found[&3];
    assert_eq!(row.requested_reviewers, None);
    assert_eq!(row.viewer_review_state, None);
    assert_eq!(row.comment_count, Some(5));
    assert_eq!(
        queries.lock().unwrap().len(),
        1,
        "no cursor, no page to ask"
    );
}

#[tokio::test]
async fn a_follow_up_page_with_an_unreadable_node_withholds_the_connection() {
    use std::sync::Arc;
    let first = paged_details_response();
    let second = json!({ "data": { "repository": { "p3": {
        "reviewRequests": { "pageInfo": { "hasNextPage": false }, "nodes": [null] },
        "latestReviews": { "pageInfo": { "hasNextPage": false }, "nodes": [
            { "author": { "login": "me" }, "state": "APPROVED" },
        ] },
    } } } });
    let fixture = Arc::new(move |_forge, _cwd: &Path, args: &[&str]| {
        let query = args.last().unwrap();
        if query.contains("after:") {
            Ok(second.to_string())
        } else {
            Ok(first.to_string())
        }
    });
    let outcome = super::process::with_crew_fixture(fixture, async {
        details_batch(Forge::GitHub, Path::new("."), "proj", &[3]).await
    })
    .await;
    let DetailsOutcome::Details(found) = outcome else {
        panic!("the first page is still served: {outcome:?}");
    };
    let row = &found[&3];
    // A nulled node is an unread reviewer, so the whole connection stays unknown.
    assert_eq!(row.requested_reviewers, None);
    assert_eq!(row.viewer_review_state.as_deref(), Some("approved"));
}

#[tokio::test]
async fn a_follow_up_error_withholds_only_the_connection_it_named() {
    use std::sync::Arc;
    let first = paged_details_response();
    let second = json!({
        "data": { "repository": { "p3": {
            "reviewRequests": { "pageInfo": { "hasNextPage": false }, "nodes": [] },
            "latestReviews": { "pageInfo": { "hasNextPage": false }, "nodes": [
                { "author": { "login": "me" }, "state": "APPROVED" },
            ] },
        } } },
        "errors": [
            { "type": "FORBIDDEN",
              "path": ["repository", "p3", "reviewRequests", "nodes", 0, "requestedReviewer"] },
        ],
    });
    let fixture = Arc::new(move |_forge, _cwd: &Path, args: &[&str]| {
        let query = args.last().unwrap();
        if query.contains("after:") {
            Ok(second.to_string())
        } else {
            Ok(first.to_string())
        }
    });
    let outcome = super::process::with_crew_fixture(fixture, async {
        details_batch(Forge::GitHub, Path::new("."), "proj", &[3]).await
    })
    .await;
    let DetailsOutcome::Details(found) = outcome else {
        panic!("the answered connection is served: {outcome:?}");
    };
    let row = &found[&3];
    assert_eq!(row.requested_reviewers, None);
    assert_eq!(row.viewer_review_state.as_deref(), Some("approved"));
    assert_eq!(row.comment_count, Some(5));
}

#[tokio::test]
async fn a_failed_follow_up_keeps_the_first_page_facts_and_withholds_the_rest() {
    use std::sync::{Arc, Mutex};
    let first = paged_details_response();
    let queries = Arc::new(Mutex::new(Vec::<String>::new()));
    let asked = queries.clone();
    let fixture = Arc::new(move |_forge, _cwd: &Path, args: &[&str]| {
        let query = args.last().unwrap().to_string();
        asked.lock().unwrap().push(query.clone());
        if query.contains("after:") {
            Err(CoreError::Git("boom".into()))
        } else {
            Ok(first.to_string())
        }
    });
    let outcome = super::process::with_crew_fixture(fixture, async {
        details_batch(Forge::GitHub, Path::new("."), "proj", &[3]).await
    })
    .await;
    let DetailsOutcome::Details(found) = outcome else {
        panic!("the first page is still served: {outcome:?}");
    };
    let row = &found[&3];
    assert_eq!(row.requested_reviewers, None);
    assert_eq!(row.viewer_review_state, None);
    assert_eq!(row.comment_count, Some(5));
    assert_eq!(row.created_at.as_deref(), Some("2026-01-02T03:04:05Z"));
    assert_eq!(queries.lock().unwrap().len(), 2, "one follow-up was tried");
}

#[tokio::test]
async fn a_rate_limited_follow_up_pauses_the_whole_read() {
    use std::sync::{Arc, Mutex};
    // The first page names a page after it, so the read has to ask for more.
    let first = paged_details_response();
    let queries = Arc::new(Mutex::new(Vec::<String>::new()));
    let asked = queries.clone();
    let fixture = Arc::new(move |_forge, _cwd: &Path, args: &[&str]| {
        let query = args.last().unwrap().to_string();
        asked.lock().unwrap().push(query.clone());
        if query.contains("after:") {
            // The words a spent limit comes back with, on the follow-up request.
            Ok("GraphQL: API rate limit already exceeded".to_string())
        } else {
            Ok(first.to_string())
        }
    });
    let outcome = super::process::with_crew_fixture(fixture, async {
        details_batch(Forge::GitHub, Path::new("."), "proj", &[3]).await
    })
    .await;
    // A pause is not a details answer, so the row's first-page facts are never shown as
    // complete.
    assert!(
        matches!(outcome, DetailsOutcome::RateLimited),
        "a spent limit on a follow-up pauses the read: {outcome:?}"
    );
    assert_eq!(queries.lock().unwrap().len(), 2, "one follow-up was tried");
}

#[test]
fn a_paused_details_request_withholds_the_approval_count_too() {
    assert_eq!(
        super::details::DETAIL_FIELDS,
        [
            "created_at",
            "requested_reviewers",
            "viewer_review_state",
            "comment_count",
            "approval_count",
            "mergeable"
        ]
    );
}

#[test]
fn approvals_require_a_complete_latest_opinionated_connection() {
    let mut response = details_response();
    let connection = json!({"totalCount": 3, "pageInfo": {"hasNextPage": false}, "nodes": [
        {"state": "APPROVED"}, {"state": "CHANGES_REQUESTED"}, {"state": "APPROVED"}
    ]});
    response["data"]["repository"]["p3"]["latestOpinionatedReviews"] = connection.clone();
    let read = |response: &Value| {
        let found = parse_details(response, "proj", &[3]);
        let row = serde_json::to_value(&found[&3]).unwrap();
        assert_eq!(row["comment_count"], 5);
        row.get("approval_count").cloned()
    };
    assert_eq!(read(&response), Some(json!(2)));
    for nodes in [
        json!([]),
        json!([{"state":"COMMENTED"}, {"state":"DISMISSED"}, {"state":"PENDING"}]),
    ] {
        response["data"]["repository"]["p3"]["latestOpinionatedReviews"] = json!({
            "totalCount": nodes.as_array().unwrap().len(), "pageInfo": {"hasNextPage":false}, "nodes":nodes
        });
        assert_eq!(read(&response), Some(json!(0)));
    }
    for invalid in [
        Value::Null,
        json!({}),
        json!({"totalCount":0,"nodes":[],"pageInfo":{}}),
        json!({"totalCount":0,"nodes":[],"pageInfo":{"hasNextPage":true}}),
        json!({"totalCount":1,"nodes":[],"pageInfo":{"hasNextPage":false}}),
        json!({"totalCount":-1,"nodes":[],"pageInfo":{"hasNextPage":false}}),
        json!({"totalCount":0.0,"nodes":[],"pageInfo":{"hasNextPage":false}}),
        json!({"totalCount":"0","nodes":[],"pageInfo":{"hasNextPage":false}}),
        json!({"totalCount":1,"nodes":[null],"pageInfo":{"hasNextPage":false}}),
        json!({"totalCount":1,"nodes":[{}],"pageInfo":{"hasNextPage":false}}),
        json!({"totalCount":1,"nodes":[{"state":"FUTURE"}],"pageInfo":{"hasNextPage":false}}),
        json!({"totalCount":1,"nodes":[{"state":5}],"pageInfo":{"hasNextPage":false}}),
    ] {
        response["data"]["repository"]["p3"]["latestOpinionatedReviews"] = invalid;
        assert_eq!(read(&response), None);
    }
    response["data"]["repository"]["p3"]
        .as_object_mut()
        .unwrap()
        .remove("latestOpinionatedReviews");
    assert_eq!(read(&response), None);
    response["data"]["repository"]["p3"]["latestOpinionatedReviews"] = connection;
    response["errors"] = json!([{"path":["repository","p3","latestOpinionatedReviews","nodes",0]}]);
    assert_eq!(
        classify_details(false, &response.to_string(), "", "proj", &[3]),
        DetailsOutcome::Unavailable
    );
}

#[test]
fn details_comment_count_is_unknown_when_reviews_are_paginated() {
    let mut response = details_response();
    response["data"]["repository"]["p3"]["reviews"] = json!({
        "totalCount": 101, "pageInfo": {"hasNextPage": true},
        "nodes": vec![json!({"comments": {"totalCount": 1}}); 100]
    });
    let details = parse_details(&response, "p", &[3]);
    assert_eq!(details[&3].comment_count, None);
    assert_eq!(
        details[&3].viewer_review_state.as_deref(),
        Some("changes_requested")
    );
    assert_eq!(details[&3].requested_reviewers.as_ref().unwrap().len(), 2);
    // The flag is independently required, even when a stale total matches the page.
    response["data"]["repository"]["p3"]["reviews"]["totalCount"] = 100.into();
    assert_eq!(parse_details(&response, "p", &[3])[&3].comment_count, None);
}

#[test]
fn details_comment_count_requires_consistent_complete_connection_metadata() {
    for bad in [
        Value::Null,
        json!(-1),
        json!(1.5),
        json!("2"),
        json!(1),
        json!(3),
    ] {
        let mut response = details_response();
        response["data"]["repository"]["p3"]["reviews"]["totalCount"] = bad;
        assert_eq!(parse_details(&response, "p", &[3])[&3].comment_count, None);
    }
    for bad in [
        Value::Null,
        json!({}),
        json!({"hasNextPage": null}),
        json!({"hasNextPage": "false"}),
    ] {
        let mut response = details_response();
        response["data"]["repository"]["p3"]["reviews"]["pageInfo"] = bad;
        assert_eq!(parse_details(&response, "p", &[3])[&3].comment_count, None);
    }
    let mut missing = details_response();
    missing["data"]["repository"]["p3"]["reviews"]
        .as_object_mut()
        .unwrap()
        .remove("totalCount");
    assert_eq!(parse_details(&missing, "p", &[3])[&3].comment_count, None);
}

#[test]
fn details_malformed_review_arrays_leave_other_known_fields_available() {
    for bad in [
        Value::Null,
        json!([]),
        json!({}),
        json!({"nodes": null}),
        json!({"nodes": {}}),
    ] {
        let mut response = details_response();
        response["data"]["repository"]["p3"]["reviews"] = bad;
        let details = parse_details(&response, "p", &[3]);
        assert_eq!(details[&3].comment_count, None);
        assert!(details[&3].created_at.is_some());
        assert_eq!(
            details[&3].viewer_review_state.as_deref(),
            Some("changes_requested")
        );
    }
}

#[test]
fn details_missing_or_invalid_comment_counts_are_never_summed_as_zero() {
    for bad in [
        Value::Null,
        json!({}),
        json!({"comments": {}}),
        json!({"comments": {"totalCount": -1}}),
        json!({"comments": {"totalCount": 1.5}}),
        json!({"comments": {"totalCount": "3"}}),
    ] {
        let mut response = details_response();
        response["data"]["repository"]["p3"]["reviews"]["nodes"][0] = bad;
        assert_eq!(parse_details(&response, "p", &[3])[&3].comment_count, None);
    }
    for bad in [Value::Null, json!(-1), json!(1.5), json!("2")] {
        let mut response = details_response();
        response["data"]["repository"]["p3"]["comments"]["totalCount"] = bad;
        let details = parse_details(&response, "p", &[3]);
        assert_eq!(details[&3].comment_count, None);
        assert!(details[&3].created_at.is_some());
    }
}

#[test]
fn details_comment_count_overflow_is_unknown_instead_of_saturated_or_wrapped() {
    for count in [u64::from(u32::MAX), u64::MAX] {
        let mut response = details_response();
        response["data"]["repository"]["p3"]["reviews"]["nodes"][0]["comments"]["totalCount"] =
            count.into();
        assert_eq!(parse_details(&response, "p", &[3])[&3].comment_count, None);
    }
}

#[test]
fn details_complete_hundred_review_boundary_and_known_zero_are_preserved() {
    let mut response = details_response();
    for count in [100, 101] {
        response["data"]["repository"]["p3"]["reviews"] = json!({
            "totalCount": count, "pageInfo": {"hasNextPage": false},
            "nodes": vec![json!({"comments": {"totalCount": 1}}); count]
        });
        assert_eq!(
            parse_details(&response, "p", &[3])[&3].comment_count,
            if count == 100 { Some(102) } else { None }
        );
    }
    assert_eq!(
        parse_details(&response, "p", &[4])[&4].comment_count,
        Some(0)
    );
}

#[tokio::test]
async fn details_core_cache_and_wire_keep_unknown_distinct_from_zero() {
    use orbyn_contracts::{PullDetailsRef, PullDetailsRequest};
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    };
    let dir = crate::testing::TempDir::new();
    let folder = dir.path().join("repo");
    std::fs::create_dir(&folder).unwrap();
    crate::testing::run_git(&folder, &["init", "-q", "-b", "main"]);
    crate::testing::run_git(
        &folder,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/example/fixture.git",
        ],
    );
    let mut config = crate::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.known_engine_ids = Some(Vec::new());
    let core = crate::Core::open(config).unwrap();
    let project = core
        .store
        .add_project(crate::store::NewProject {
            path: folder.to_str().unwrap(),
            name: "fixture",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "fixture").unwrap();
    let answer = Arc::new(Mutex::new(details_response()));
    answer.lock().unwrap()["data"]["repository"]["p3"]["reviews"]["pageInfo"]["hasNextPage"] =
        true.into();
    let calls = Arc::new(AtomicUsize::new(0));
    let (read_answer, read_calls) = (answer.clone(), calls.clone());
    let fixture = Arc::new(move |forge, _cwd: &Path, args: &[&str]| {
        assert_eq!(forge, Forge::GitHub);
        assert_eq!(&args[..2], &["api", "graphql"]);
        assert!(args.last().unwrap().contains("pageInfo{hasNextPage}"));
        read_calls.fetch_add(1, Ordering::SeqCst);
        Ok(read_answer.lock().unwrap().to_string())
    });
    super::process::with_crew_fixture(fixture, async {
        let mut request = PullDetailsRequest {
            pulls: [3, 4, 3]
                .into_iter()
                .map(|number| PullDetailsRef {
                    project_id: project.id.clone(),
                    repo_id: None,
                    number,
                    updated_at: Some("unchanged".into()),
                })
                .collect(),
            fresh: false,
        };
        let first = core.pull_details(&request).await.unwrap();
        assert_eq!(first.details.len(), 2);
        let wire = serde_json::to_value(&first).unwrap();
        let rows = wire["details"].as_array().unwrap();
        assert!(
            rows.iter()
                .find(|r| r["number"] == 3)
                .unwrap()
                .get("comment_count")
                .is_none()
        );
        assert_eq!(
            rows.iter().find(|r| r["number"] == 4).unwrap()["comment_count"],
            0
        );
        assert_eq!(
            core.pull_details(&request).await.unwrap().details,
            first.details
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        *answer.lock().unwrap() = details_response();
        request.fresh = true;
        let complete = core.pull_details(&request).await.unwrap();
        assert_eq!(
            complete
                .details
                .iter()
                .find(|r| r.number == 3)
                .unwrap()
                .comment_count,
            Some(5)
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    })
    .await;
}
