use super::*;
use crate::issues::fake_http::{Reply, Server};
use serde_json::json;
use std::collections::BTreeMap;
use std::time::Duration;

#[tokio::test]
async fn the_offset_stops_at_one_thousand() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.path().ends_with("/wiql") {
            let top: u64 = req.param("$top").unwrap().parse().unwrap();
            return wiql_ids(&(1..=top).collect::<Vec<_>>());
        }
        let items = req
            .param("ids")
            .unwrap_or_default()
            .split(',')
            .map(|id| item(&base, id.parse().unwrap(), "New"))
            .collect();
        work_items(items)
    })
    .await;
    let azure = reader(&server);
    let mut query = IssueQuery::default();
    let mut pages = 0;
    loop {
        let page = azure.list("org/proj", &query).await.unwrap();
        pages += 1;
        match page.next {
            Some(cursor) => {
                query.cursors = BTreeMap::from([("azure_devops org/proj".to_owned(), cursor)]);
            }
            None => break,
        }
        assert!(pages < 30, "the offset cap must stop the listing");
    }
    assert_eq!(pages, 21, "offsets 0 through 1000, then no next page");
    let tops: Vec<u32> = posts(&server)
        .iter()
        .map(|r| r.param("$top").unwrap().parse().unwrap())
        .collect();
    assert_eq!(tops.last(), Some(&1050));
    assert!(tops.iter().all(|top| *top <= 1050), "{tops:?}");
}

#[test]
fn ids_are_fetched_in_batches_of_fifty() {
    let ids: Vec<u64> = (1..=120).collect();
    let sizes: Vec<usize> = id_batches(&ids).iter().map(|batch| batch.len()).collect();
    assert_eq!(sizes, [50, 50, 20]);
    assert_eq!(id_batches(&ids)[0].first(), Some(&1));
    assert_eq!(id_batches(&ids)[2].last(), Some(&120));
    assert!(id_batches(&[]).is_empty());
}

#[tokio::test]
async fn a_scope_or_key_that_is_not_plain_is_refused_before_a_request() {
    let server = Server::start(|_| Reply::json(&json!({ "workItems": [] }))).await;
    let azure = reader(&server);
    for scope in [
        "",
        "org",
        "org/proj/extra",
        "org//proj",
        "../x/y",
        "/org/proj",
        "org/proj/",
        "-org/proj",
        "org/.proj",
        "org/pro\tj",
        "org/pro%2Fj",
        "org\\proj",
        "org/proj?x=1",
        "org/proj#f",
    ] {
        let listed = azure.list(scope, &IssueQuery::default()).await.map(|_| ());
        assert!(matches!(listed, Err(CoreError::Invalid(_))), "{scope:?}");
        let got = azure.get(scope, "1").await.map(|_| ());
        assert!(matches!(got, Err(CoreError::Invalid(_))), "{scope:?}");
    }
    for key in ["", "abc", "1/2", "1?x", "-1", "1 ", "12345678901"] {
        let got = azure.get("org/proj", key).await.map(|_| ());
        assert!(matches!(got, Err(CoreError::Invalid(_))), "{key:?}");
    }
    assert!(server.seen().is_empty());
}

#[tokio::test]
async fn a_project_with_a_space_is_percent_encoded_in_every_path() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.path().ends_with("/wiql") {
            return wiql_ids(&[1]);
        }
        if req.path().ends_with("/comments") {
            return Reply::json(&json!({ "count": 0, "comments": [] }));
        }
        if req.path().ends_with("/workitems") {
            return work_items(vec![item(&base, 1, "New")]);
        }
        Reply::json(&item(&base, 1, "New"))
    })
    .await;
    let azure = reader(&server);
    let page = azure
        .list("org/My Project", &IssueQuery::default())
        .await
        .unwrap();
    assert_eq!(page.issues[0].scope, "org/My Project");
    azure.get("org/My Project", "1").await.unwrap();
    let paths: Vec<String> = server.seen().iter().map(|r| r.path().to_owned()).collect();
    assert!(
        paths
            .iter()
            .all(|p| p.contains("/org/My%20Project/") && !p.contains("My Project")),
        "{paths:?}"
    );
    assert!(paths.contains(&"/org/My%20Project/_apis/wit/workitems/1".to_owned()));
    assert!(paths.contains(&"/org/My%20Project/_apis/wit/workItems/1/comments".to_owned()));
}

#[test]
fn a_host_that_is_not_https_is_refused_before_anything_is_sent() {
    for bad in [
        "http://dev.azure.com",
        "https://user:pw@dev.azure.com",
        "dev.azure.com",
        "https://dev.azure.com?x=1",
        "",
    ] {
        assert!(
            Azure::new(bad, Zeroizing::new(TOKEN.to_owned())).is_err(),
            "{bad:?}"
        );
    }
    assert!(Azure::new("https://dev.azure.com", Zeroizing::new(TOKEN.to_owned())).is_ok());
    assert!(
        Azure::new(
            "https://acme.visualstudio.com/",
            Zeroizing::new(TOKEN.to_owned())
        )
        .is_ok()
    );
}

#[tokio::test]
async fn a_port_on_a_cloud_host_is_refused_before_anything_is_sent() {
    // A server that would record any request; the refused readers never exist, so none can reach it.
    let server = Server::start(|_| Reply::json(&json!({ "workItems": [] }))).await;
    for bad in [
        "https://dev.azure.com:8443",
        "https://dev.azure.com:8443/org",
        "https://acme.visualstudio.com:8443",
        "https://acme.visualstudio.com:443",
    ] {
        assert!(
            matches!(
                Azure::new(bad, Zeroizing::new(TOKEN.to_owned())),
                Err(CoreError::Invalid(_))
            ),
            "{bad:?} was accepted"
        );
        assert!(check_connect_host(bad).unwrap_err().code() == "invalid_input");
    }
    assert!(check_connect_host("https://dev.azure.com").is_ok());
    assert!(check_connect_host("https://dev.azure.com/org").is_ok());
    assert!(check_connect_host("https://acme.visualstudio.com").is_ok());
    assert!(server.seen().is_empty(), "nothing reached any server");
}

#[test]
fn another_https_host_is_not_an_azure_devops_host() {
    assert!(matches!(
        Azure::new(
            "https://azure.example.com",
            Zeroizing::new(TOKEN.to_owned())
        ),
        Err(CoreError::Invalid(_))
    ));
}

#[tokio::test]
async fn the_real_client_will_not_speak_plain_http() {
    let server = Server::start(|_| Reply::json(&json!({ "workItems": [] }))).await;
    let client = build_client(true).unwrap();
    assert!(matches!(client.get(&server.base).send().await, Err(e) if e.is_builder()));
    assert!(server.seen().is_empty(), "nothing reached the server");
}

#[tokio::test]
async fn the_token_travels_only_in_its_basic_header_and_never_in_a_log_or_an_error() {
    let server = Server::start(|req| {
        let base = base_of(req);
        if req.path().ends_with("/wiql") {
            return wiql_ids(&[1]);
        }
        if req.path().ends_with("/comments") {
            return Reply::json(&json!({ "count": 0, "comments": [] }));
        }
        if req.path().ends_with("/workitems") {
            return work_items(vec![item(&base, 1, "New")]);
        }
        Reply::json(&item(&base, 1, "New"))
    })
    .await;
    let azure = reader(&server);
    azure
        .list("org/proj", &IssueQuery::default())
        .await
        .unwrap();
    azure.get("org/proj", "1").await.unwrap();
    assert!(!server.seen().is_empty());
    let expected = basic(TOKEN);
    for seen in server.seen() {
        assert_eq!(
            seen.header("authorization"),
            Some(expected.as_str()),
            "{seen:?}"
        );
        assert!(seen.header("private-token").is_none(), "{seen:?}");
        assert!(!seen.line.contains(TOKEN), "not in the address");
        for (name, value) in &seen.headers {
            assert!(name == "authorization" || !value.contains(TOKEN), "{name}");
        }
        assert!(!seen.body.contains(TOKEN), "not in a body: {:?}", seen.body);
    }
    for post in posts(&server) {
        assert!(
            !post.body.contains(TOKEN),
            "not in the WIQL body: {:?}",
            post.body
        );
    }
    assert!(!format!("{azure:?}").contains("SECRET"));
    for code in [400, 401, 403, 404, 429, 500, 502] {
        let error = list_error(move || {
            Reply::raw(
                code,
                format!(r#"{{"message":"bad token {TOKEN}"}}"#).into_bytes(),
            )
        })
        .await;
        for text in [
            error.to_string(),
            error.public_message(),
            format!("{error:?}"),
        ] {
            assert!(
                !text.contains("SECRET") && !text.contains("bad token"),
                "{code}: {text}"
            );
        }
    }
}

async fn list_error(reply: impl Fn() -> Reply + Send + Sync + 'static) -> CoreError {
    let server = Server::start(move |_| reply()).await;
    reader(&server)
        .list("org/proj", &IssueQuery::default())
        .await
        .map(|_| ())
        .unwrap_err()
}

#[tokio::test]
async fn each_failure_maps_to_the_contracts_code_with_fixed_copy() {
    assert!(matches!(
        list_error(|| Reply::status(401)).await,
        CoreError::TrackerNotConnected(m) if m == "Azure DevOps did not accept the saved token. Connect again with a new one."
    ));
    assert!(matches!(
        list_error(|| Reply::status(403)).await,
        CoreError::TrackerForbidden(m) if m == "Azure DevOps refused access to this project."
    ));
    assert!(matches!(
        list_error(|| Reply::status(404)).await,
        CoreError::NotFound(what) if what == "project"
    ));
    for code in [400, 500, 502, 503] {
        assert!(
            matches!(
                list_error(move || Reply::status(code)).await,
                CoreError::TrackerUnavailable(m) if m == "Azure DevOps did not answer."
            ),
            "{code}"
        );
    }
    let server = Server::start(|_| Reply::status(404)).await;
    let missing = reader(&server).get("org/proj", "9").await.map(|_| ());
    assert!(matches!(
        missing,
        Err(CoreError::NotFound(what)) if what == "work item"
    ));
    let unreadable = Server::start(|_| Reply::raw(200, b"not json".to_vec())).await;
    assert!(matches!(
        reader(&unreadable).get("org/proj", "9").await.map(|_| ()),
        Err(CoreError::TrackerUnavailable(m)) if m == "Azure DevOps answered something unreadable."
    ));
}

#[tokio::test]
async fn a_rate_limit_says_when_to_try_again_when_the_tracker_said_so() {
    let wait = list_error(|| Reply::status(429).header("retry-after", "42")).await;
    assert!(
        matches!(&wait, CoreError::TrackerRateLimited(m) if m.contains("42 seconds") && !m.contains("raw-tracker-text")),
        "{wait:?}"
    );
    let unknown = list_error(|| Reply::status(429)).await;
    assert!(matches!(&unknown, CoreError::TrackerRateLimited(m) if m.contains("in a minute")));
    let junk = list_error(|| Reply::status(429).header("retry-after", "soon")).await;
    assert!(matches!(&junk, CoreError::TrackerRateLimited(m) if m.contains("in a minute")));
    let date =
        list_error(|| Reply::status(429).header("retry-after", "Wed, 21 Oct 2015 07:28:00 GMT"))
            .await;
    assert!(
        matches!(&date, CoreError::TrackerRateLimited(m) if m.contains("in a minute")),
        "only integer seconds are read: {date:?}"
    );
}

#[tokio::test]
async fn a_tracker_that_never_answers_times_out_with_fixed_copy() {
    let server = Server::start(|_| Reply::hang()).await;
    let azure = Azure::for_test(&server.base, TOKEN, Duration::from_millis(200));
    let started = std::time::Instant::now();
    let error = azure
        .list("org/proj", &IssueQuery::default())
        .await
        .map(|_| ())
        .unwrap_err();
    assert!(
        matches!(error, CoreError::TrackerUnavailable(m) if m == "Azure DevOps did not answer.")
    );
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn an_answer_over_the_size_cap_is_refused_on_every_endpoint() {
    let big = vec![b'a'; MAX_RESPONSE + 1];
    let sized = list_error({
        let big = big.clone();
        move || Reply::raw(200, big.clone())
    })
    .await;
    assert!(
        matches!(&sized, CoreError::TrackerUnavailable(m) if m == "Azure DevOps answered more than we read."),
        "{sized:?}"
    );
    let unsized_body = list_error(move || Reply::raw(200, big.clone()).unsized_body()).await;
    assert!(
        matches!(&unsized_body, CoreError::TrackerUnavailable(m) if m == "Azure DevOps answered more than we read."),
        "{unsized_body:?}"
    );

    let big = vec![b'a'; MAX_RESPONSE + 1];
    let server = Server::start(move |req| {
        if req.path().ends_with("/wiql") {
            wiql_ids(&[1])
        } else {
            Reply::raw(200, big.clone())
        }
    })
    .await;
    let work_items_big = reader(&server)
        .list("org/proj", &IssueQuery::default())
        .await
        .map(|_| ())
        .unwrap_err();
    assert!(
        matches!(&work_items_big, CoreError::TrackerUnavailable(m) if m == "Azure DevOps answered more than we read."),
        "the work items answer is capped: {work_items_big:?}"
    );

    let big = vec![b'a'; MAX_RESPONSE + 1];
    let server = Server::start(move |req| {
        if req.path().ends_with("/comments") {
            Reply::raw(200, big.clone())
        } else {
            Reply::json(&item(&base_of(req), 1, "New"))
        }
    })
    .await;
    let comments_big = reader(&server)
        .get("org/proj", "1")
        .await
        .map(|_| ())
        .unwrap_err();
    assert!(
        matches!(&comments_big, CoreError::TrackerUnavailable(m) if m == "Azure DevOps answered more than we read."),
        "an oversized comments answer fails the whole detail: {comments_big:?}"
    );
}

#[tokio::test]
async fn a_redirect_to_another_host_is_refused_and_never_followed() {
    let elsewhere = Server::start(|_| Reply::json(&json!({ "workItems": [] }))).await;
    let target = format!("{}/org/proj/_apis/wit/wiql", elsewhere.base);
    let server =
        Server::start(move |_| Reply::raw(302, Vec::new()).header("location", &target)).await;
    let error = reader(&server)
        .list("org/proj", &IssueQuery::default())
        .await
        .map(|_| ())
        .unwrap_err();
    assert!(
        matches!(error, CoreError::TrackerUnavailable(_)),
        "{error:?}"
    );
    assert!(elsewhere.seen().is_empty(), "the other host saw nothing");
}

#[tokio::test]
async fn a_same_host_redirect_is_followed_with_the_header_and_keeps_the_wiql_post() {
    let server = Server::start(|req| {
        if req.path().ends_with("/wiql") && req.param("moved").is_none() {
            let sep = if req.target.contains('?') { '&' } else { '?' };
            let location = format!("{}{}{sep}moved=1", base_of(req), req.target);
            return Reply::raw(307, Vec::new()).header("location", &location);
        }
        wiql_ids(&[])
    })
    .await;
    reader(&server)
        .list("org/proj", &IssueQuery::default())
        .await
        .unwrap();
    let posts = posts(&server);
    assert_eq!(posts.len(), 2);
    assert!(posts[1].target.contains("moved=1"), "{:?}", posts[1].target);
    assert_eq!(posts[1].body, posts[0].body, "the WIQL body is resent");
    assert_eq!(
        posts[1].header("authorization"),
        Some(basic(TOKEN).as_str())
    );
}
