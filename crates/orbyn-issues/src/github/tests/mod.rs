pub(in crate::github::tests) use super::*;
use serde_json::json;

#[test]
fn a_gh_issue_becomes_a_summary_with_its_close_reason() {
    let open = summary("o/r", &json!({ "number": 7, "title": "T", "url": "u", "author": { "login": "ann" }, "state": "OPEN",
        "createdAt": "c", "updatedAt": "u", "closedAt": "", "assignees": [{ "login": "bo" }], "labels": [{ "name": "bug" }], "comments": [1, 2] })).unwrap();
    assert_eq!(
        (
            open.key.as_str(),
            open.display_key.as_str(),
            open.comment_count
        ),
        ("7", "#7", 2)
    );
    assert_eq!(open.state.category, IssueStateCategory::Open);
    assert_eq!(open.closed_at, None);
    assert_eq!(open.labels[0].name, "bug");
    let closed = summary(
        "o/r",
        &json!({ "number": 8, "state": "CLOSED", "stateReason": "NOT_PLANNED" }),
    )
    .unwrap();
    assert_eq!(
        closed.state.close_reason,
        Some(IssueCloseReason::NotPlanned)
    );
    assert_eq!(closed.state.name, "Closed as not planned");
    let done = summary(
        "o/r",
        &json!({ "number": 9, "state": "CLOSED", "stateReason": "COMPLETED" }),
    )
    .unwrap();
    assert_eq!(done.state.close_reason, Some(IssueCloseReason::Completed));
    let plain = summary("o/r", &json!({ "number": 10, "state": "CLOSED" })).unwrap();
    assert_eq!(
        plain.state.close_reason, None,
        "a tracker that does not say reports none"
    );
}

#[test]
fn wrong_types_become_empty_and_a_row_without_a_number_is_dropped() {
    assert!(summary("o/r", &json!({ "title": "no number" })).is_none());
    let odd = summary(
        "o/r",
        &json!({ "number": 1, "title": 5, "labels": "x", "assignees": 3, "author": "ann" }),
    )
    .unwrap();
    assert_eq!(
        (
            odd.title.as_str(),
            odd.labels.len(),
            odd.assignees.len(),
            odd.author
        ),
        ("", 0, 0, None)
    );
}

#[test]
fn list_arguments_carry_only_the_four_filters() {
    let q = IssueQuery {
        state: StateFilter::All,
        labels: vec!["bug".into()],
        assignee: AssigneeFilter::Me,
        text: "crash".into(),
        ..IssueQuery::default()
    };
    let args = list_args("o/r", &q);
    assert_eq!(&args[..4], ["issue", "list", "--repo", "o/r"]);
    let at = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .map(|i| args[i + 1].as_str())
    };
    assert_eq!(
        (
            at("--state"),
            at("--label"),
            at("--assignee"),
            at("--search")
        ),
        (
            Some("all"),
            Some("bug"),
            Some("@me"),
            Some("sort:updated-desc crash")
        ),
        "the order is a search qualifier, and the person's text follows it"
    );
    let created = list_args(
        "o/r",
        &IssueQuery {
            sort: IssueSort::Created,
            ..IssueQuery::default()
        },
    );
    let i = created.iter().position(|a| a == "--search").unwrap();
    assert_eq!(created[i + 1], "sort:created-desc");
    let none = list_args(
        "o/r",
        &IssueQuery {
            assignee: AssigneeFilter::NoOne,
            text: "x".into(),
            ..IssueQuery::default()
        },
    );
    assert!(none.contains(&"sort:updated-desc x no:assignee".to_owned()));
    // A text that looks like an option is a value of --search, never an option.
    let odd = list_args(
        "o/r",
        &IssueQuery {
            text: "--web".into(),
            ..IssueQuery::default()
        },
    );
    let i = odd.iter().position(|a| a == "--search").unwrap();
    assert_eq!(odd[i + 1], "sort:updated-desc --web");
}

#[test]
fn linked_pulls_read_state_and_repository() {
    let pulls = linked_pulls(&json!({ "closedByPullRequestsReferences": [
        { "number": 3, "title": "Fix", "url": "u", "state": "MERGED", "isDraft": false, "repository": { "nameWithOwner": "o/r" } },
        { "number": 4, "state": "OPEN", "isDraft": true, "repository": { "owner": { "login": "o" }, "name": "r2" } },
        { "title": "no number" }] }));
    assert_eq!(pulls.len(), 2);
    assert_eq!(
        (pulls[0].state, pulls[0].repository.as_str()),
        (LinkedPullState::Merged, "o/r")
    );
    assert_eq!(
        (pulls[1].is_draft, pulls[1].repository.as_str()),
        (true, "o/r2")
    );
}

#[test]
fn a_link_carries_no_checks_until_its_own_read_answers() {
    let mut pulls = linked_pulls(&json!({ "closedByPullRequestsReferences": [
        { "number": 7, "state": "OPEN", "repository": { "nameWithOwner": "o/r" } },
        { "number": 7, "state": "OPEN", "repository": { "nameWithOwner": "o/other" } }] }));
    assert_eq!(
        pulls.len(),
        2,
        "one number in two repositories is two links"
    );
    assert!(
        pulls.iter().all(|pull| pull.checks.is_none()),
        "the tracker's link list reports no CI"
    );
    // A read is one repository and one number, so one repository's counts never land on another's link.
    pulls[0].checks = github_checks(&json!({ "statusCheckRollup": [
        { "name": "ci", "status": "COMPLETED", "conclusion": "FAILURE" }] }));
    assert_eq!(pulls[0].checks.as_ref().map(|c| c.failing), Some(1));
    assert_eq!(pulls[0].repository, "o/r");
    assert_eq!(pulls[1].checks, None, "o/other's link was not read");
}

#[test]
fn a_linked_pull_reads_its_check_counts_and_one_without_them_still_reads() {
    let with = json!({ "repository": "o/r", "number": 12, "title": "T", "url": "u", "state": "open",
        "is_draft": false, "closes_issue": true,
        "checks": { "total": 3, "passing": 1, "failing": 1, "running": 1, "failing_names": ["ci"] } });
    let read: IssueLinkedPull = serde_json::from_value(with.clone()).expect("a link with CI");
    let checks = read.checks.as_ref().expect("the counts");
    assert_eq!(
        (checks.total, checks.passing, checks.failing, checks.running),
        (3, 1, 1, 1)
    );
    assert_eq!(checks.failing_names, ["ci"]);
    assert_eq!(
        serde_json::to_value(&read).unwrap(),
        with,
        "the counts travel back out"
    );
    // A tracker that reports no CI for a link, and a link read before this field existed: both still read.
    let mut without = with;
    without.as_object_mut().unwrap().remove("checks");
    let read: IssueLinkedPull = serde_json::from_value(without).expect("a link without CI");
    assert_eq!(read.checks, None, "absent is unknown, never zero checks");
}

#[test]
fn a_gh_failure_is_named_without_its_raw_text() {
    let git = |m: &str| classify(CoreError::Git(m.into()));
    assert!(matches!(
        git("To get started with GitHub CLI, please run: gh auth login"),
        CoreError::TrackerNotConnected(_)
    ));
    assert!(matches!(
        git("HTTP 403: API rate limit exceeded for user"),
        CoreError::TrackerRateLimited(_)
    ));
    assert!(matches!(
        git("GraphQL: Could not resolve to an Issue with the number of 99."),
        CoreError::NotFound(_)
    ));
    assert!(matches!(
        git("HTTP 403: Resource not accessible by integration"),
        CoreError::TrackerForbidden(_)
    ));
    let other = git("secret-token-ghp_abc leaked in this line");
    assert!(matches!(&other, CoreError::TrackerUnavailable(m) if !m.contains("ghp_")));
    assert!(matches!(
        classify(CoreError::Unsupported("Install gh".into())),
        CoreError::TrackerNotConnected(_)
    ));
}

#[tokio::test]
async fn a_page_cursor_is_refused_because_github_issues_none() {
    let github = GitHub {
        cwd: std::env::temp_dir(),
    };
    let query = IssueQuery {
        cursors: [("github o/r".to_owned(), "2.abc".to_owned())].into(),
        ..IssueQuery::default()
    };
    let refused = github.list("o/r", &query).await.map(|_| ());
    assert!(matches!(refused, Err(CoreError::Invalid(_))));
}

#[tokio::test]
async fn list_without_counts_skips_github_search_count_queries() {
    use orbyn_scm::forge::with_crew_input_fixture;
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    type GhAnswer =
        Arc<dyn Fn(Forge, &Path, &[&str], Option<&str>) -> Result<String> + Send + Sync>;

    let github = GitHub {
        cwd: std::env::temp_dir(),
    };
    let calls = Arc::new(Mutex::new(Vec::<Vec<String>>::new()));
    let seen = calls.clone();
    let fixture: GhAnswer = Arc::new(move |_forge, _cwd, args, _input| {
        seen.lock()
            .unwrap()
            .push(args.iter().map(|a| (*a).to_owned()).collect());
        if args.first() == Some(&"issue") {
            return Ok(json!([
                {
                    "number": 7,
                    "title": "Fast list",
                    "state": "OPEN",
                    "stateReason": null,
                    "labels": [],
                    "assignees": [],
                    "author": { "login": "alice" },
                    "url": "https://github.com/o/r/issues/7",
                    "createdAt": "2026-12-01T00:00:00Z",
                    "updatedAt": "2026-12-02T00:00:00Z"
                }
            ])
            .to_string());
        }
        if args.contains(&"search/issues") {
            return Ok("12\n".to_owned());
        }
        Err(CoreError::Invalid(format!("unexpected gh call: {args:?}")))
    });

    let without = with_crew_input_fixture(fixture.clone(), async {
        github
            .list_without_counts("o/r", &IssueQuery::default())
            .await
    })
    .await
    .unwrap();
    assert_eq!(without.issues.len(), 1);
    assert_eq!(without.counts, None);
    {
        let recorded = calls.lock().unwrap();
        assert_eq!(recorded.len(), 1, "only `gh issue list` runs: {recorded:?}");
        assert!(
            !recorded
                .iter()
                .any(|args| args.iter().any(|a| a == "search/issues")),
            "no search/issues count queries run"
        );
    }

    calls.lock().unwrap().clear();
    let with = with_crew_input_fixture(fixture, async {
        github.list("o/r", &IssueQuery::default()).await
    })
    .await
    .unwrap();
    assert_eq!(with.issues.len(), 1);
    assert_eq!(
        with.counts,
        Some(IssueCounts {
            open: 12,
            closed: 12
        })
    );
    let recorded = calls.lock().unwrap();
    assert_eq!(
        recorded.len(),
        3,
        "counted list runs issue list + 2 search/issues count calls: {recorded:?}"
    );
}

#[test]
fn a_scope_and_a_key_are_checked_before_gh_runs() {
    assert!(scope_ok("o/r").is_ok() && scope_ok("a-b/c.d_e").is_ok());
    for bad in [
        "o", "o/r/x", "o/ r", "--repo/x", "o/-r", "o/r;rm", "../x", "",
    ] {
        assert!(scope_ok(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn dependabot_alerts_become_updates_with_only_their_number_and_ecosystem() {
    let alerts = json!([
        {
            "number": 12,
            "dependency": { "package": { "ecosystem": "npm", "name": "left-pad" } },
            "security_advisory": { "summary": "never read" }
        },
        {
            "number": 13,
            "dependency": { "package": { "ecosystem": "Rust", "name": "serde" } }
        },
        { "title": "no number" },
        { "number": 14 }
    ]);
    assert_eq!(
        dependabot_updates(&alerts),
        vec![
            DependencyUpdate {
                key: "12".into(),
                ecosystem: Some("npm".into()),
            },
            DependencyUpdate {
                key: "13".into(),
                ecosystem: Some("cargo".into()),
            },
            DependencyUpdate {
                key: "14".into(),
                ecosystem: None,
            },
        ]
    );
    assert!(
        dependabot_updates(&json!({ "not": "an array" })).is_empty(),
        "a non-array answer reports no updates"
    );
}

#[test]
fn labeled_issue_events_keep_only_the_id_and_issue_of_the_stored_label() {
    let events = json!([
        {
            "id": 101,
            "event": "labeled",
            "label": { "name": "bug" },
            "issue": { "number": 7, "title": "never read" },
            "actor": { "login": "never read" }
        },
        {
            "id": 102,
            "event": "labeled",
            "label": { "name": "ui" },
            "issue": { "number": 8 }
        },
        {
            "id": 103,
            "event": "unlabeled",
            "label": { "name": "bug" },
            "issue": { "number": 9 }
        },
        {
            "event": "labeled",
            "label": { "name": "bug" },
            "issue": { "number": 10 }
        },
        {
            "id": 105,
            "event": "labeled",
            "label": { "name": "BUG" },
            "issue": { "number": 11, "state": "open" }
        },
        {
            "id": 106,
            "event": "labeled",
            "label": { "name": "bug" },
            "issue": { "number": 12, "pull_request": { "url": "never read" } }
        },
        {
            "id": 107,
            "event": "labeled",
            "label": { "name": "bug" },
            "issue": { "number": 13, "state": "closed" }
        }
    ]);
    assert_eq!(
        label_events_of(&events, "bug"),
        vec![
            LabelEvent {
                id: "101".into(),
                issue: "7".into(),
            },
            LabelEvent {
                id: "105".into(),
                issue: "11".into(),
            },
        ],
        "only a labeled event of the stored label on an open issue (not a pull request), with an id and a number, is kept"
    );
}

#[test]
fn a_contents_endpoint_escapes_one_segments_url_syntax_and_keeps_its_separators() {
    assert_eq!(
        contents_endpoint("acme/app", ".github/ISSUE_TEMPLATE/bug_report.md"),
        "repos/acme/app/contents/.github/ISSUE_TEMPLATE/bug_report.md",
        "an ordinary path is unchanged"
    );
    assert_eq!(
        contents_endpoint("acme/app", "a b/100% #?.md"),
        "repos/acme/app/contents/a%20b/100%25%20%23%3F.md",
        "a space, a `%`, a `#` and a `?` are escaped and the `/` separators are not"
    );
    assert_eq!(
        contents_endpoint("acme/app", "é/x"),
        "repos/acme/app/contents/%C3%A9/x",
        "a character outside ASCII is escaped by its bytes"
    );
}

#[tokio::test]
async fn list_rejects_non_array_top_level_json_response() {
    let fixture = std::sync::Arc::new(|_, _: &std::path::Path, _: &[&str]| {
        Ok(r#"{"not":"an array"}"#.to_owned())
    });
    let dir = orbyn_util::testing::TempDir::new();
    let reader = GitHub {
        cwd: dir.path().to_path_buf(),
    };
    let err = orbyn_scm::forge::with_crew_fixture(
        fixture,
        reader.list_without_counts("acme/app", &IssueQuery::default()),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(err, CoreError::TrackerUnavailable(_)),
        "expected TrackerUnavailable on non-array JSON, got {err:?}"
    );
}

mod activity;
mod dependency;
mod linked_checks;
mod write_create;
mod write_edit;
mod write_react;
mod write_templates;
