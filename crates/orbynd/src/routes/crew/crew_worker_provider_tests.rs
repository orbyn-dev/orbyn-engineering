//! The per-project Worker provider over HTTP: a bad value is a 400 that stores nothing, a person-key write is read back, and
//! the default is read when nothing is stored. The 403 without the key is covered for every Person route by
//! `tests/person_key.rs`; the routing rules are tested in `orbyn-core`.

use std::ops::Deref;

use orbyn_core::crew::fixtures;
use serde_json::{Value, json};

use super::fixture;

struct Served {
    inner: fixture::Served,
}

impl Deref for Served {
    type Target = fixture::Served;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

async fn serve() -> Served {
    let inner = fixture::serve_crew_with(
        "orbynd-worker-provider",
        true,
        false,
        fixture::person_access("person-key"),
    );
    Served { inner }
}

impl Served {
    async fn call(&self, method: &str, path: &str, body: Option<Value>, key: bool) -> (u16, Value) {
        self.inner
            .call_as(
                method,
                path,
                body,
                Some("token"),
                key.then_some("person-key"),
            )
            .await
    }
}

#[tokio::test]
async fn a_bad_value_is_refused_and_a_person_write_is_read_back() {
    let served = serve().await;
    let project = fixtures::add_project(&served.core, "/project");
    let read = format!("/api/crew/projects/{project}/worker-provider");
    let write = format!("{read}/set");

    let (status, body) = served.call("GET", &read, None, false).await;
    assert_eq!(status, 200);
    assert_eq!(body["worker_provider"], "same_as_lead");

    let (status, _) = served
        .call(
            "POST",
            &write,
            Some(json!({ "worker_provider": "any" })),
            false,
        )
        .await;
    assert_eq!(status, 403, "no person key, no write");

    let (status, body) = served
        .call(
            "POST",
            &write,
            Some(json!({ "worker_provider": "everyone" })),
            true,
        )
        .await;
    assert_eq!(status, 400);
    assert_eq!(body["code"], "invalid_input");
    let (_, body) = served.call("GET", &read, None, false).await;
    assert_eq!(
        body["worker_provider"], "same_as_lead",
        "nothing was stored"
    );

    let (status, body) = served
        .call(
            "POST",
            &write,
            Some(json!({ "worker_provider": "any" })),
            true,
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(body["worker_provider"], "any");
    let (_, body) = served.call("GET", &read, None, false).await;
    assert_eq!(body["worker_provider"], "any");

    let (status, _) = served
        .call(
            "POST",
            &write,
            Some(json!({ "worker_provider": "same_as_lead" })),
            true,
        )
        .await;
    assert_eq!(status, 200);
    let (_, body) = served.call("GET", &read, None, false).await;
    assert_eq!(body["worker_provider"], "same_as_lead");
}
