use super::*;

fn react(body: &str) -> Result<ReactIssue, serde_json::Error> {
    serde_json::from_str(body)
}

#[test]
fn an_unknown_reaction_is_refused_when_the_body_is_parsed() {
    let error = react(
        r#"{"tracker":"github","scope":"acme/app","key":"7","reaction":"facepalm","on":true}"#,
    )
    .unwrap_err();
    assert!(error.to_string().contains("unknown variant"), "{error}");
    let accepted = react(
        r#"{"tracker":"github","scope":"acme/app","key":"7","reaction":"thumbs_up","on":true}"#,
    )
    .unwrap();
    assert_eq!(accepted.reaction, IssueReaction::ThumbsUp);
    assert_eq!(accepted.comment_id, None);
    let removed = react(
            r#"{"tracker":"github","scope":"acme/app","key":"7","comment_id":"IC_1","reaction":"heart","on":false}"#,
        )
        .unwrap();
    assert_eq!(removed.comment_id.as_deref(), Some("IC_1"));
    assert!(!removed.on);
}

#[test]
fn a_project_tracker_body_must_name_the_tracker_to_unbind_explicitly() {
    let explicit: SetProjectIssueTracker = serde_json::from_str(r#"{"tracker":null}"#).unwrap();
    assert_eq!(explicit.tracker, None);
    assert_eq!(explicit.scope, None);
    let missing = serde_json::from_str::<SetProjectIssueTracker>(r#"{"scope":"o/r"}"#);
    assert!(
        missing.is_err(),
        "a body that does not name the tracker is refused, not read as an unbind"
    );
    let bound: SetProjectIssueTracker =
        serde_json::from_str(r#"{"tracker":"github","scope":"o/r"}"#).unwrap();
    assert_eq!(bound.tracker, Some(TrackerKind::Github));
    assert_eq!(bound.scope.as_deref(), Some("o/r"));
}

#[test]
fn a_template_may_leave_its_description_out_and_round_trips() {
    let template: IssueTemplate = serde_json::from_str(
        r#"{"id":"bug","name":"Bug report","body":"Steps:","labels":["bug"]}"#,
    )
    .unwrap();
    assert_eq!(template.description, None);
    assert_eq!(template.id, "bug");
    let described: IssueTemplate = serde_json::from_str(
        r#"{"id":"bug","name":"Bug report","description":"A crash","body":"Steps:","labels":[]}"#,
    )
    .unwrap();
    assert_eq!(described.description.as_deref(), Some("A crash"));
}

#[test]
fn a_connect_request_never_prints_its_token() {
    let connect = ConnectTracker {
        host: Some("https://dev.azure.com".into()),
        scope: Some("org/project".into()),
        token: Some("SECRET-tracker-token".into()),
    };
    let printed = format!("{connect:?}");
    assert!(!printed.contains("SECRET"), "{printed}");
    assert!(!printed.to_ascii_lowercase().contains("token"), "{printed}");
    // The non-secret fields stay visible, so a failure that names what was refused is readable.
    assert!(
        printed.contains("dev.azure.com") && printed.contains("org/project"),
        "{printed}"
    );
    let parsed: ConnectTracker = serde_json::from_str(
        r#"{"host":"https://dev.azure.com","scope":"org","token":"SECRET-2"}"#,
    )
    .unwrap();
    assert!(!format!("{parsed:?}").contains("SECRET-2"));
}

#[test]
fn a_create_body_may_leave_the_optional_fields_out() {
    let input: CreateIssue = serde_json::from_str(
        r#"{"tracker":"gitlab","scope":"group/app","title":"Crash on start"}"#,
    )
    .unwrap();
    assert_eq!(input.title, "Crash on start");
    assert_eq!(input.body, None);
    assert!(input.labels.is_empty() && input.assignees.is_empty());
    assert_eq!(input.template, None);
    assert_eq!(input.project_id, None);
}

#[test]
fn an_issue_detail_reactions_are_absent_unless_they_are_reported() {
    let plain: IssueDetail = serde_json::from_str(
        r##"{"tracker":"github","scope":"acme/app","key":"7","display_key":"#7","title":"T",
                "url":"u","author":null,"state":{"category":"open","name":"Open"},
                "created_at":"c","updated_at":"u","assignees":[],"labels":[],"comment_count":0,
                "body":"b","comments":[],"linked_pull_requests":[],"linked_threads":[]}"##,
    )
    .unwrap();
    assert_eq!(plain.reactions, None);
    let reported: IssueDetail = serde_json::from_str(
        r##"{"tracker":"github","scope":"acme/app","key":"7","display_key":"#7","title":"T",
                "url":"u","author":null,"state":{"category":"open","name":"Open"},
                "created_at":"c","updated_at":"u","assignees":[],"labels":[],"comment_count":0,
                "body":"b","comments":[],"linked_pull_requests":[],"linked_threads":[],
                "reactions":[{"content":"HEART","count":2}]}"##,
    )
    .unwrap();
    assert_eq!(
        reported.reactions,
        Some(vec![IssueReactionCount {
            content: "HEART".into(),
            count: 2,
        }])
    );
}

#[test]
fn an_issue_detail_carries_the_events_that_closed_and_reopened_it() {
    // A detail read before any event carries none, and one from a service that does not report a timeline still
    // parses: absent is no event known, never an error.
    assert!(plain_detail().activity.is_empty());
    let detail: IssueDetail = serde_json::from_str(
        r##"{"tracker":"github","scope":"acme/app","key":"7","display_key":"#7","title":"T",
                "url":"u","author":null,"state":{"category":"closed","name":"Closed",
                "close_reason":"not_planned"},
                "created_at":"c","updated_at":"u","assignees":[],"labels":[],"comment_count":0,
                "body":"b","comments":[],"linked_pull_requests":[],"linked_threads":[],
                "activity":[
                  {"kind":"closed","actor":{"login":"ann"},"at":"2026-11-02T00:00:00Z",
                   "close_reason":"not_planned"},
                  {"kind":"reopened","actor":null,"at":"2026-11-03T00:00:00Z"}]}"##,
    )
    .unwrap();
    assert_eq!(
        detail.activity,
        vec![
            IssueActivity {
                kind: IssueActivityKind::Closed,
                actor: Some(IssueActor {
                    login: "ann".into()
                }),
                at: "2026-11-02T00:00:00Z".into(),
                close_reason: Some(IssueCloseReason::NotPlanned),
            },
            IssueActivity {
                kind: IssueActivityKind::Reopened,
                actor: None,
                at: "2026-11-03T00:00:00Z".into(),
                close_reason: None,
            },
        ],
        "a closed event keeps how it closed; a reopen after it carries no reason"
    );
}

/// The one detail read an empty activity is asserted against: the shape an older service answers.
fn plain_detail() -> IssueDetail {
    serde_json::from_str(
        r##"{"tracker":"github","scope":"acme/app","key":"7","display_key":"#7","title":"T",
                "url":"u","author":null,"state":{"category":"open","name":"Open"},
                "created_at":"c","updated_at":"u","assignees":[],"labels":[],"comment_count":0,
                "body":"b","comments":[],"linked_pull_requests":[],"linked_threads":[]}"##,
    )
    .unwrap()
}

#[test]
fn issue_match_types_round_trip_with_snake_case_enums() {
    let result: IssueMatchResult = serde_json::from_str(
        r##"{
            "source":{"tracker":"github","scope":"acme/app","key":"10"},
            "source_updated_at":"2026-12-01T00:00:00Z",
            "checked_at":"2026-12-02T00:00:00Z",
            "candidates":[{
                "issue":{
                    "tracker":"github","scope":"acme/app","key":"7","display_key":"#7","title":"T",
                    "url":"u","author":null,"state":{"category":"open","name":"Open"},
                    "created_at":"c","updated_at":"u","assignees":[],"labels":[],"comment_count":0
                },
                "confidence":"high",
                "score":85,
                "reasons":[{"kind":"error_identifier","label":"Error code","evidence":"SQLITE_BUSY"}],
                "conflicts":[],
                "linked_threads":["thread-1"]
            }],
            "dismissed_count":1,
            "missing_details":[],
            "coverage":{"status":"partial","candidates_examined":12,"failed":[{"tracker":"github","message":"rate limited"}],"note":"Some details failed."}
        }"##,
    )
    .unwrap();
    assert_eq!(result.candidates[0].confidence, IssueMatchConfidence::High);
    assert_eq!(
        result.candidates[0].reasons[0].kind,
        IssueMatchSignalKind::ErrorIdentifier
    );
    assert_eq!(result.coverage.status, IssueMatchCoverageStatus::Partial);

    let dismiss: DismissIssueMatch = serde_json::from_str(
        r#"{"source":{"tracker":"github","scope":"acme/app","key":"10"},"candidate":{"tracker":"github","scope":"acme/app","key":"7"}}"#,
    )
    .unwrap();
    assert_eq!(dismiss.source.key, "10");
    assert_eq!(dismiss.candidate.key, "7");
}
