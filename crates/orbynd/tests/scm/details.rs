use super::*;

#[tokio::test]
async fn details_come_from_one_batched_query_and_merge_per_pull_request() {
    let f = fixture().await;
    f.hosted();
    let project = f.project().await;
    let asked = |log: &str| {
        log.lines()
            .filter(|line| line.contains("reviewRequests"))
            .count()
    };
    let body = |fresh: bool| {
        json!({ "fresh": fresh, "pulls": [
            { "project_id": project, "number": 3, "updated_at": "t1" },
            { "project_id": project, "number": 4, "updated_at": "t1" },
        ] })
    };
    let (code, response) = f.service.send("/api/pulls/details", body(false)).await;
    assert_eq!(code, 200, "{response}");
    let first = &response["details"][0];
    assert_eq!(first["number"], 3);
    assert_eq!(first["comment_count"], 5);
    assert_eq!(first["requested_reviewers"][1]["kind"], "team");
    assert_eq!(first["viewer_review_state"], "changes_requested");
    assert_eq!(response["details"][1]["comment_count"], 1);
    assert_eq!(response["paused"].as_array().unwrap().len(), 0);
    assert_eq!(asked(&f.log()), 1);
    // Known details are reused, a changed pull request is asked again, fresh recounts.
    f.service.send("/api/pulls/details", body(false)).await;
    assert_eq!(asked(&f.log()), 1, "an unchanged row reuses its details");
    let changed = json!({ "pulls": [{ "project_id": project, "number": 3, "updated_at": "t2" }] });
    f.service.send("/api/pulls/details", changed).await;
    assert_eq!(asked(&f.log()), 2, "a changed updated_at asks again");
    f.service.send("/api/pulls/details", body(true)).await;
    assert_eq!(asked(&f.log()), 3, "fresh bypasses the cache");
}

#[tokio::test]
async fn details_repeats_count_once_extras_are_ignored_and_queries_are_batched() {
    let f = fixture().await;
    f.hosted();
    let project = f.project().await;
    // 3 twice, then 4..=121: 119 distinct rows asked, the first 100 kept.
    let mut numbers = vec![3, 3];
    numbers.extend(4..=121);
    let pulls: Vec<Value> = numbers
        .iter()
        .map(|n| json!({ "project_id": project, "number": n }))
        .collect();
    let (code, response) = f
        .service
        .send("/api/pulls/details", json!({ "pulls": pulls }))
        .await;
    assert_eq!(code, 200, "{response}");
    assert_eq!(response["details"].as_array().unwrap().len(), 2);
    let log = f.log();
    let queries: Vec<&str> = log
        .lines()
        .filter(|l| l.contains("reviewRequests"))
        .collect();
    assert_eq!(queries.len(), 4, "100 rows make four batches of 25");
    assert!(
        queries
            .iter()
            .all(|q| q.matches("pullRequest(").count() == 25)
    );
    assert!(log.contains("p102:") && !log.contains("p103:"));
}

#[tokio::test]
async fn a_failed_query_keeps_the_cached_rows_and_leaves_out_the_rest() {
    let f = fixture().await;
    f.hosted();
    let project = f.project().await;
    let row = |n: u64| json!({ "project_id": project, "number": n, "updated_at": "t1" });
    f.service
        .send("/api/pulls/details", json!({ "pulls": [row(3)] }))
        .await;
    std::fs::write(f._dir.path().join("gh-fail"), "").unwrap();
    let (code, response) = f
        .service
        .send("/api/pulls/details", json!({ "pulls": [row(3), row(4)] }))
        .await;
    assert_eq!(code, 200, "{response}");
    let numbers: Vec<u64> = response["details"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["number"].as_u64().unwrap())
        .collect();
    assert_eq!(
        numbers,
        vec![3],
        "the cached row stays, the asked one is absent"
    );
    assert_eq!(response["paused"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn a_spent_rate_limit_withholds_every_detail_and_names_them() {
    let f = fixture().await;
    f.hosted();
    let project = f.project().await;
    let body = json!({ "pulls": [{ "project_id": project, "number": 3 }] });
    std::fs::write(f._dir.path().join("gh-rate"), "").unwrap();
    let (_, limited) = f.service.send("/api/pulls/details", body.clone()).await;
    assert_eq!(
        limited["details"].as_array().unwrap().len(),
        0,
        "never partial"
    );
    let paused: Vec<&str> = limited["paused"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_str().unwrap())
        .collect();
    assert!(paused.contains(&"comment_count") && paused.contains(&"requested_reviewers"));
    assert!(
        limited["resume_at"]
            .as_str()
            .is_some_and(|at| at.ends_with('Z')),
        "{limited}"
    );
    // The pause holds without asking GitHub again.
    std::fs::remove_file(f._dir.path().join("gh-rate")).unwrap();
    let before = f.log();
    let (_, again) = f.service.send("/api/pulls/details", body).await;
    assert_eq!(again["paused"], limited["paused"]);
    assert_eq!(f.log(), before);
}
