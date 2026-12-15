//! `GET /api/issues/find` at the HTTP edge: the plain answer is the list of issues, `detail=1` answers the same issues plus the
//! trackers that could not be read, and both are behind the Issues flag. The per-tracker failures are core-tested with fake
//! sources; here no tracker is connected, so nothing fails and nothing is found.

use crate::support;

use serde_json::Value;
use support::{Options, Service, TempDir};

fn options(issues: bool) -> Options {
    Options {
        args: Vec::new(),
        env: vec![("ORBYN_ISSUES".into(), if issues { "1" } else { "0" }.into())],
    }
}

#[tokio::test]
async fn the_plain_answer_is_a_list_and_detail_is_the_list_with_its_failures() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), options(true));
    for q in ["999999", "something%20broken"] {
        let plain = service.json(&format!("/api/issues/find?q={q}")).await;
        assert!(plain.is_array(), "{plain}");
        let detail = service
            .json(&format!("/api/issues/find?q={q}&detail=1"))
            .await;
        assert_eq!(detail["issues"], plain, "{q}: the same issues");
        assert!(detail["failed"].is_array(), "{detail}");
        // Any other value is the plain answer.
        let other = service
            .json(&format!("/api/issues/find?q={q}&detail=0"))
            .await;
        assert!(other.is_array());
    }
    service.stop().await;
}

#[tokio::test]
async fn both_answers_are_hidden_with_the_issues_flag_off() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), options(false));
    for path in ["/api/issues/find?q=1", "/api/issues/find?q=1&detail=1"] {
        let response = service
            .client
            .get(format!("{}{path}", service.url))
            .bearer_auth(&service.token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 404, "{path}");
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["code"], "not_found");
    }
    service.stop().await;
}
