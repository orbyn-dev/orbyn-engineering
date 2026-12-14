use super::write_create::*;
use super::*;
use crate::source_control::forge::{Forge, with_crew_input_fixture};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::{Arc, Mutex};

/// The answer to a react: the node query, the mutation, the detail's three reads and the counts' optional read.
fn react_fixture(
    calls: Calls,
    on: bool,
    content: &'static str,
    subject: &'static str,
    reactions: Value,
) -> GhAnswer {
    let record = calls;
    Arc::new(
        move |_forge: Forge, _cwd: &Path, args: &[&str], input: Option<&str>| -> Result<String> {
            let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
            record
                .lock()
                .unwrap()
                .push((args.clone(), input.map(str::to_owned)));
            if args.first().is_some_and(|arg| arg == "api") {
                let query = args
                    .iter()
                    .find(|arg| arg.starts_with("query="))
                    .map(String::as_str)
                    .unwrap_or_default();
                if query.contains("OrbynIssueNode") {
                    assert!(query.contains("query OrbynIssueNode"), "{query}");
                    return Ok(
                        json!({ "data": { "repository": { "issue": { "id": "I_issue_7" } } } })
                            .to_string(),
                    );
                }
                if query.contains("OrbynCommentScope") {
                    assert!(query.contains("node(id:$id)"), "{query}");
                    assert!(
                        args.iter().any(|arg| arg == &format!("id={subject}")),
                        "the comment id is resolved as a value: {args:?}"
                    );
                    return Ok(json!({ "data": { "node": {
                        "__typename": "IssueComment",
                        "issue": { "number": 7, "repository": { "nameWithOwner": "acme/app" } },
                    } } })
                    .to_string());
                }
                let wanted = if on {
                    "OrbynAddReaction"
                } else {
                    "OrbynRemoveReaction"
                };
                if query.contains("OrbynIssueActivity") {
                    // The state changes the detail read carries beside the issue: this fixture's issue had none.
                    return Ok(empty_timeline());
                }
                assert!(query.contains(wanted), "a {wanted} mutation, got {query}");
                assert!(
                    args.iter().any(|arg| arg == &format!("subject={subject}")),
                    "the subject is the node id: {args:?}"
                );
                assert!(
                    args.iter().any(|arg| arg == &format!("content={content}")),
                    "the tracker's own word is sent: {args:?}"
                );
                return Ok(
                    json!({ "data": { if on { "addReaction" } else { "removeReaction" }: { "reaction": { "content": content } } } })
                        .to_string(),
                );
            }
            if args
                .iter()
                .any(|arg| arg == "closedByPullRequestsReferences")
            {
                return Ok(json!({ "closedByPullRequestsReferences": [] }).to_string());
            }
            if names_field(&args, "reactionGroups") {
                return Ok(json!({ "reactionGroups": reactions.clone() }).to_string());
            }
            assert_eq!(args[0], "issue", "{args:?}");
            Ok(detail_json().to_string())
        },
    )
}

/// Whether a `gh --json` argument names one field, alone or in the detail's comma-separated list.
pub(super) fn names_field<S: AsRef<str>>(args: &[S], field: &str) -> bool {
    args.iter()
        .any(|arg| arg.as_ref().split(',').any(|name| name.trim() == field))
}

#[tokio::test]
async fn an_issue_reaction_is_added_by_node_id_and_answers_the_trackers_counts() {
    let calls = calls();
    let fixture = react_fixture(
        calls.clone(),
        true,
        "HEART",
        "I_issue_7",
        json!([{ "content": "HEART", "users": { "totalCount": 2 } }]),
    );
    let detail = with_crew_input_fixture(fixture, async {
        github()
            .react("acme/app", "7", None, IssueReaction::Heart, true)
            .await
    })
    .await
    .unwrap();
    assert_eq!(
        detail.reactions,
        Some(vec![IssueReactionCount {
            content: "HEART".into(),
            count: 2,
        }]),
        "the answer is the issue with the tracker's counts, in its own word"
    );
    assert_eq!(
        seen(&calls).len(),
        6,
        "the issue's node id, one mutation, the detail's three reads (itself, its links, its timeline) and the counts read"
    );
}

#[tokio::test]
async fn a_comment_reaction_uses_the_comments_node_id_and_removes_the_same_content() {
    let calls = calls();
    let fixture = react_fixture(
        calls.clone(),
        false,
        "THUMBS_UP",
        "IC_comment_1",
        json!([{ "content": "THUMBS_UP", "users": { "totalCount": 1 } }]),
    );
    let detail = with_crew_input_fixture(fixture, async {
        github()
            .react(
                "acme/app",
                "7",
                Some("IC_comment_1"),
                IssueReaction::ThumbsUp,
                false,
            )
            .await
    })
    .await
    .unwrap();
    assert_eq!(detail.reactions.unwrap()[0].content, "THUMBS_UP");
    let calls = seen(&calls);
    assert_eq!(
        calls.len(),
        6,
        "the comment's ownership read, the mutation, the detail's three reads and the counts read"
    );
    let scope_read = &calls[0].0;
    assert!(
        scope_read
            .iter()
            .any(|arg| arg.contains("OrbynCommentScope")),
        "a comment react proves the comment belongs to the issue first: {scope_read:?}"
    );
    assert!(
        calls
            .iter()
            .all(|(args, _)| !args.iter().any(|arg| arg.contains("OrbynIssueNode"))),
        "a comment react never looks the issue's node id up"
    );
}

/// A `gh` whose comment-ownership read says the comment is on another repository or issue. Its node id is global,
/// so without that read a Person-authorized caller could write a reaction outside the scope the route checked.
fn foreign_comment_fixture(calls: Calls, number: u64, repository: &'static str) -> GhAnswer {
    let record = calls;
    Arc::new(
        move |_forge: Forge, _cwd: &Path, args: &[&str], _input: Option<&str>| -> Result<String> {
            let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
            record.lock().unwrap().push((args.clone(), None));
            let query = args
                .iter()
                .find(|arg| arg.starts_with("query="))
                .map(String::as_str)
                .unwrap_or_default();
            assert!(
                query.contains("OrbynCommentScope"),
                "only the ownership read runs: {args:?}"
            );
            Ok(json!({ "data": { "node": {
                "__typename": "IssueComment",
                "issue": { "number": number, "repository": { "nameWithOwner": repository } },
            } } })
            .to_string())
        },
    )
}

#[tokio::test]
async fn a_comment_reaction_outside_the_issue_is_refused_before_the_mutation() {
    for (what, number, repository) in [
        ("another repository", 7, "other/repo"),
        ("another issue", 8, "acme/app"),
    ] {
        let calls = calls();
        let fixture = foreign_comment_fixture(calls.clone(), number, repository);
        let error = with_crew_input_fixture(fixture, async {
            github()
                .react(
                    "acme/app",
                    "7",
                    Some("IC_elsewhere"),
                    IssueReaction::Heart,
                    true,
                )
                .await
                .map(|_| ())
        })
        .await
        .unwrap_err();
        assert!(
            matches!(error, CoreError::NotFound(_)),
            "{what} is refused as not_found: {error:?}"
        );
        let calls = seen(&calls);
        assert_eq!(calls.len(), 1, "{what}: only the ownership read ran");
        assert!(
            calls.iter().all(|(args, _)| {
                !args.iter().any(|arg| {
                    arg.contains("OrbynAddReaction") || arg.contains("OrbynRemoveReaction")
                })
            }),
            "{what}: no reaction mutation is sent: {calls:?}"
        );
    }
}

#[tokio::test]
async fn a_reaction_can_be_added_and_taken_back_twice() {
    let mutations: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
    let record = mutations.clone();
    let fixture = Arc::new(
        move |_forge: Forge, _cwd: &Path, args: &[&str], _input: Option<&str>| -> Result<String> {
            if args.first().is_some_and(|arg| *arg == "api") {
                let query = args
                    .iter()
                    .find(|arg| arg.starts_with("query="))
                    .map(|arg| (*arg).to_owned())
                    .unwrap_or_default();
                if query.contains("OrbynIssueNode") {
                    return Ok(
                        json!({ "data": { "repository": { "issue": { "id": "I_issue_7" } } } })
                            .to_string(),
                    );
                }
                if query.contains("OrbynIssueActivity") {
                    return Ok(empty_timeline());
                }
                let added = query.contains("OrbynAddReaction");
                assert!(added || query.contains("OrbynRemoveReaction"), "{query}");
                record
                    .lock()
                    .unwrap()
                    .push(if added { "add" } else { "remove" });
                return Ok(if added {
                    json!({ "data": { "addReaction": { "reaction": { "content": "HEART" } } } })
                } else {
                    json!({ "data": { "removeReaction": { "reaction": { "content": "HEART" } } } })
                }
                .to_string());
            }
            if args.contains(&"closedByPullRequestsReferences") {
                return Ok(json!({ "closedByPullRequestsReferences": [] }).to_string());
            }
            if names_field(args, "reactionGroups") {
                return Ok(json!({ "reactionGroups": [{ "content": "HEART", "users": { "totalCount": 1 } }] })
                    .to_string());
            }
            Ok(detail_json().to_string())
        },
    );
    for on in [true, true, false, false] {
        let detail = with_crew_input_fixture(fixture.clone(), async {
            github()
                .react("acme/app", "7", None, IssueReaction::Heart, on)
                .await
        })
        .await
        .unwrap();
        assert_eq!(detail.reactions.as_ref().unwrap()[0].content, "HEART");
    }
    assert_eq!(
        *mutations.lock().unwrap(),
        ["add", "add", "remove", "remove"],
        "a duplicate add and an absent remove are both answered without an error, as GitHub does"
    );
}

/// A `gh` older than the `reactionGroups` field: the read that names it fails, as the real one answers "Unknown
/// JSON field". Everything else answers, so the test proves that field is not in the mandatory detail read.
fn older_gh_fixture() -> GhAnswer {
    Arc::new(
        |_forge: Forge, _cwd: &Path, args: &[&str], _input: Option<&str>| -> Result<String> {
            if names_field(args, "reactionGroups") {
                return Err(CoreError::Git(
                    "Unknown JSON field: \"reactionGroups\"".into(),
                ));
            }
            if args.contains(&"closedByPullRequestsReferences") {
                return Ok(json!({ "closedByPullRequestsReferences": [] }).to_string());
            }
            Ok(detail_json().to_string())
        },
    )
}

#[tokio::test]
async fn a_gh_without_the_reactions_field_still_answers_the_issue() {
    let detail = with_crew_input_fixture(older_gh_fixture(), async {
        github().get("acme/app", "7").await
    })
    .await
    .unwrap();
    assert_eq!(detail.summary.key, "7");
    assert_eq!(
        detail.reactions, None,
        "a detail read does not ask for counts, so an old gh answers the issue"
    );
}

#[tokio::test]
async fn a_react_on_a_gh_without_the_reactions_field_answers_without_counts() {
    let calls = calls();
    let record = calls.clone();
    let older = older_gh_fixture();
    let fixture = Arc::new(
        move |forge: Forge, cwd: &Path, args: &[&str], input: Option<&str>| -> Result<String> {
            let args_vec: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
            record
                .lock()
                .unwrap()
                .push((args_vec.clone(), input.map(str::to_owned)));
            if args.first().is_some_and(|arg| *arg == "api") {
                let query = args
                    .iter()
                    .find(|arg| arg.starts_with("query="))
                    .map(|arg| (*arg).to_owned())
                    .unwrap_or_default();
                if query.contains("OrbynIssueNode") {
                    return Ok(
                        json!({ "data": { "repository": { "issue": { "id": "I_issue_7" } } } })
                            .to_string(),
                    );
                }
                return Ok(
                    json!({ "data": { "addReaction": { "reaction": { "content": "HEART" } } } })
                        .to_string(),
                );
            }
            older(forge, cwd, args, input)
        },
    );
    let detail = with_crew_input_fixture(fixture, async {
        github()
            .react("acme/app", "7", None, IssueReaction::Heart, true)
            .await
    })
    .await
    .expect("a gh without the counts field still answers the issue it changed");
    assert_eq!(detail.summary.key, "7");
    assert_eq!(
        detail.reactions, None,
        "the optional counts read failed, so the answer says unknown, not zero"
    );
    assert_eq!(
        seen(&calls).len(),
        6,
        "the counts read ran and answered nothing: node, mutation, detail, links, timeline, counts"
    );
}

#[tokio::test]
async fn a_graphql_error_in_a_zero_exit_answer_is_not_a_success() {
    let fixture = Arc::new(
        |_forge: Forge, _cwd: &Path, args: &[&str], _input: Option<&str>| -> Result<String> {
            let query = args
                .iter()
                .find(|arg| arg.starts_with("query="))
                .map(|arg| (*arg).to_owned())
                .unwrap_or_default();
            if query.contains("OrbynIssueNode") {
                return Ok(
                    json!({ "data": { "repository": { "issue": { "id": "I_issue_7" } } } })
                        .to_string(),
                );
            }
            Ok(json!({
                "data": null,
                "errors": [{ "message": "Could not resolve to a node with the global id of 'nope'." }],
            })
            .to_string())
        },
    );
    let error = with_crew_input_fixture(fixture, async {
        github()
            .react("acme/app", "7", None, IssueReaction::Heart, true)
            .await
            .map(|_| ())
    })
    .await
    .unwrap_err();
    assert!(
        matches!(error, CoreError::NotFound(_)),
        "a refused subject is not_found, never a success: {error:?}"
    );
}

#[test]
fn a_reaction_counts_answer_keeps_the_trackers_own_word_and_drops_empty_groups() {
    let value = json!({
        "reactionGroups": [
            { "content": "THUMBS_UP", "users": { "totalCount": 3 } },
            { "content": "HEART", "users": { "totalCount": 0 } },
            { "content": "  ", "users": { "totalCount": 1 } },
            { "content": "EYES", "users": { "nodes": [{ "login": "ann" }, { "login": "bo" }] } },
        ]
    });
    assert_eq!(
        reaction_counts(&value),
        Some(vec![
            IssueReactionCount {
                content: "THUMBS_UP".into(),
                count: 3,
            },
            IssueReactionCount {
                content: "EYES".into(),
                count: 2,
            },
        ])
    );
    assert_eq!(
        reaction_counts(&json!({ "number": 7 })),
        None,
        "an answer without groups says the tracker does not report reactions"
    );
    assert_eq!(
        reaction_counts(&json!({ "reactionGroups": [] })),
        Some(vec![]),
        "what shares no reaction is an empty list, not an unknown one"
    );
    assert_eq!(
        reaction_counts(&json!({ "reactionGroups": [
            { "content": "HEART", "users": { "totalCount": 0 } },
        ] })),
        Some(vec![]),
        "a group nobody used is dropped: the answer is the counts the person can see"
    );
}

#[test]
fn every_contract_reaction_has_one_tracker_word() {
    for (reaction, word) in [
        (IssueReaction::ThumbsUp, "THUMBS_UP"),
        (IssueReaction::ThumbsDown, "THUMBS_DOWN"),
        (IssueReaction::Laugh, "LAUGH"),
        (IssueReaction::Hooray, "HOORAY"),
        (IssueReaction::Confused, "CONFUSED"),
        (IssueReaction::Heart, "HEART"),
        (IssueReaction::Rocket, "ROCKET"),
        (IssueReaction::Eyes, "EYES"),
    ] {
        assert_eq!(reaction_content(reaction), word);
    }
}
