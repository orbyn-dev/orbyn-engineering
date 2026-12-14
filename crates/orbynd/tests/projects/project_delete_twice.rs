//! Removing a project that is already removed is a missing project, not a conflict.
use crate::support;

use serde_json::json;
use support::{Options, Service, TempDir};

#[tokio::test]
async fn deleting_a_removed_project_again_answers_not_found() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    service.ensure_workspace(dir.path()).await;
    let (status, project) = service
        .send("/api/projects/create", json!({ "name": "twice" }))
        .await;
    assert_eq!(status, 201, "{project}");
    let id = project["id"].as_str().unwrap();
    let url = format!("{}/api/projects/{id}?delete_files=false", service.url);
    let delete = || async {
        service
            .client
            .delete(&url)
            .bearer_auth(&service.token)
            .send()
            .await
            .unwrap()
    };
    assert_eq!(delete().await.status().as_u16(), 200);
    let again = delete().await;
    assert_eq!(
        again.status().as_u16(),
        404,
        "{}",
        again.text().await.unwrap()
    );
    // An id that never existed answers the same.
    let never = service
        .client
        .delete(format!("{}/api/projects/no-such-project", service.url))
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    assert_eq!(never.status().as_u16(), 404);
    service.stop().await;
}
