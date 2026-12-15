use super::*;
use serde_json::json;

#[tokio::test]
async fn candidates_are_the_projects_labels_and_members_with_the_ids_a_write_takes() {
    let server = Server::start(|req| match req.path() {
        "/api/v4/projects/grp%2Fproj/labels" => {
            assert_eq!(req.param("per_page").as_deref(), Some("100"));
            Reply::json(&json!([
                { "id": 1, "name": "bug", "color": "#d9534f" },
                { "id": 2, "name": "ui", "color": "#5bc0de" },
            ]))
        }
        "/api/v4/projects/grp%2Fproj/members/all" => {
            assert_eq!(req.param("per_page").as_deref(), Some("100"));
            Reply::json(&json!([
                { "id": 12, "username": "bo", "name": "Bo D" },
                { "id": 13, "username": "cy" },
            ]))
        }
        other => panic!("a candidates read asked for {other}"),
    })
    .await;
    let candidates = reader(&server).candidates("grp/proj").await.unwrap();
    assert_eq!(
        candidates
            .labels
            .iter()
            .map(|label| label.name.as_str())
            .collect::<Vec<_>>(),
        ["bug", "ui"]
    );
    assert_eq!(candidates.labels[0].color.as_deref(), Some("#d9534f"));
    assert_eq!(candidates.assignees[0].login, "bo");
    assert_eq!(candidates.assignees[0].name.as_deref(), Some("Bo D"));
    assert_eq!(
        candidates.assignees[0].id, "12",
        "a write takes the member id, not the login"
    );
    assert_eq!(
        candidates.assignees[1].name, None,
        "a name it lacks is absent"
    );
    assert!(!candidates.truncated, "two of each is the whole answer");
}

/// GitLab allows label names longer than the 200 characters a write may carry, and the read cuts at that same
/// 200. Offering either form would let an edit create a different label or refuse a name the picker offered, so a
/// name of 200 characters or more is left out, and the answer says it is partial.
#[tokio::test]
async fn a_label_a_write_cannot_name_in_full_is_left_out_rather_than_cut() {
    let at_cap = "c".repeat(MAX_LABEL);
    let too_long = "l".repeat(MAX_LABEL + 1);
    let server = Server::start(move |req| match req.path() {
        "/api/v4/projects/grp%2Fproj/labels" => Reply::json(&json!([
            { "id": 1, "name": "bug", "color": "#d9534f" },
            { "id": 2, "name": &at_cap },
            { "id": 3, "name": &too_long },
        ])),
        "/api/v4/projects/grp%2Fproj/members/all" => Reply::json(&json!([])),
        other => panic!("a candidates read asked for {other}"),
    })
    .await;
    let candidates = reader(&server).candidates("grp/proj").await.unwrap();
    assert_eq!(
        candidates
            .labels
            .iter()
            .map(|label| label.name.as_str())
            .collect::<Vec<_>>(),
        ["bug"],
        "a name at the read's cut, or past it, is not offered: update refuses a name at that length"
    );
    assert!(
        candidates.truncated,
        "a label left out makes the answer partial"
    );
}

/// A label travels by name, so the name the picker shows is the name a write must send. A name longer than the 80
/// characters a login is kept to is offered whole and written whole: a cut prefix is a different label, and GitLab
/// would create or assign that one instead. The picker keeps label names to `LABEL_NAME_MAX`
/// (`web/src/features/issues/edit.ts`), the same 200 this reader's `MAX_LABEL` is, so neither side cuts below what
/// the other offers.
#[tokio::test]
async fn a_long_label_name_is_offered_and_written_whole() {
    // Longer than the 80 the app keeps a login to, and the longest name this reader offers whole.
    let long = "n".repeat(100);
    let longest = "m".repeat(MAX_LABEL - 1);
    let listed = json!([
        { "id": 1, "name": "bug", "color": "#d9534f" },
        { "id": 2, "name": &long },
        { "id": 3, "name": &longest },
    ]);
    let server = Server::start(move |req| {
        let base = base_of(req);
        if req.path() == "/api/v4/projects/grp%2Fproj/labels" {
            return Reply::json(&listed);
        }
        if req.path() == "/api/v4/projects/grp%2Fproj/members/all" {
            return Reply::json(&json!([]));
        }
        if req.path().ends_with("/notes") {
            return Reply::json(&json!([]));
        }
        Reply::json(&issue(&base, 21))
    })
    .await;
    let gitlab = reader(&server);
    let candidates = gitlab.candidates("grp/proj").await.unwrap();
    assert_eq!(
        candidates
            .labels
            .iter()
            .map(|label| label.name.clone())
            .collect::<Vec<_>>(),
        ["bug".to_owned(), long.clone(), longest.clone()],
        "a name the picker can show in full is offered in full, however long it is"
    );
    let picked = vec![long.clone()];
    gitlab
        .update(
            "grp/proj",
            "21",
            &IssueEdit {
                title: None,
                body: None,
                labels: Some(&picked),
                assignees: None,
            },
        )
        .await
        .unwrap();
    let write = server
        .seen()
        .into_iter()
        .find(|req| req.line.starts_with("PUT"))
        .expect("the edit wrote");
    assert_eq!(
        write.json().and_then(|body| body.get("labels").cloned()),
        Some(json!(&long)),
        "the write names the whole label, not the 80-character prefix that would be a different label"
    );
}

/// GitLab allows logins longer than the 80 characters a read keeps, so two members can reach the picker as one login,
/// and the picker sends the id it looks up by that login: offering both would make Apply reassign the issue to
/// whichever id was kept last. Neither is offered, and the answer says it is partial.
#[tokio::test]
async fn assignee_candidates_whose_kept_logins_match_are_left_out_rather_than_merged() {
    let prefix = "u".repeat(MAX_LOGIN);
    let first = format!("{prefix}alpha");
    let second = format!("{prefix}beta");
    let server = Server::start(move |req| match req.path() {
        "/api/v4/projects/grp%2Fproj/labels" => Reply::json(&json!([])),
        "/api/v4/projects/grp%2Fproj/members/all" => Reply::json(&json!([
            { "id": 12, "username": &first, "name": "A" },
            { "id": 13, "username": &second, "name": "B" },
            { "id": 14, "username": "cy" },
        ])),
        other => panic!("a candidates read asked for {other}"),
    })
    .await;
    let candidates = reader(&server).candidates("grp/proj").await.unwrap();
    assert_eq!(
        candidates
            .assignees
            .iter()
            .map(|who| who.login.as_str())
            .collect::<Vec<_>>(),
        ["cy"],
        "the two members the read cannot tell apart are not offered, and the other one is"
    );
    assert!(
        candidates.truncated,
        "a member left out makes the answer partial"
    );
}

#[tokio::test]
async fn more_than_two_hundred_candidates_are_cut_and_said_to_be_truncated() {
    let server = Server::start(|req| {
        let page = req
            .param("page")
            .and_then(|page| page.parse::<u32>().ok())
            .unwrap_or(1);
        let labels = req.path().ends_with("/labels");
        let rows: Vec<Value> = (0..100u32)
            .map(|n| {
                if labels {
                    json!({ "name": format!("label-{page}-{n}") })
                } else {
                    json!({ "id": n + 1, "username": format!("user-{page}-{n}") })
                }
            })
            .collect();
        Reply::json(&Value::Array(rows))
    })
    .await;
    let candidates = reader(&server).candidates("grp/proj").await.unwrap();
    assert_eq!(candidates.labels.len(), 200);
    assert_eq!(candidates.assignees.len(), 200);
    assert!(
        candidates.truncated,
        "a full second page may have more behind it"
    );
    let pages: Vec<String> = server
        .seen()
        .into_iter()
        .filter(|r| r.path().ends_with("/labels"))
        .filter_map(|r| r.param("page"))
        .collect();
    assert_eq!(pages, ["1", "2"], "two pages, then the 200 cap");
}
