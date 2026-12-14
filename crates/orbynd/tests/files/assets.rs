//! Asset URL creation through the real service: `POST /api/assets/url` names the
//! existing attachment content route or render page route, under that owner's own
//! auth, deletion and thread rules. No asset store or second URL identity exists.

use crate::support;

use serde_json::{Value, json};
use support::{Options, Service, TempDir, setup};

async fn upload(service: &Service, thread: &str, name: &str, mime: &str, bytes: &[u8]) -> Value {
    let response = service
        .post(&format!("/api/threads/{thread}/attachments"))
        .query(&[("name", name)])
        .header("Content-Type", mime)
        .body(bytes.to_vec())
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 201);
    response.json().await.unwrap()
}

async fn create_url(service: &Service, body: Value) -> (u16, Value) {
    service.send("/api/assets/url", body).await
}

async fn publish(service: &Service, thread: &str, html: &str) -> Value {
    let (status, body) = service
        .send(
            &format!("/api/threads/{thread}/renders"),
            json!({ "html": html }),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    body
}

async fn second_thread(service: &Service, dir: &TempDir) -> String {
    let folder = dir.path().join("other-project");
    let project = service.project(&folder, true).await;
    service.thread(&project, "codex").await
}

#[tokio::test]
async fn an_asset_url_is_the_attachment_content_route_and_dies_with_the_attachment() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let attachment = upload(&service, &thread, "notes.txt", "text/plain", b"hi").await;
    let id = attachment["id"].as_str().unwrap().to_owned();

    let (status, body) = create_url(&service, json!({ "kind": "attachment", "id": id })).await;
    assert_eq!(status, 200, "{body}");
    let url = body["url"].as_str().unwrap().to_owned();
    assert_eq!(url, format!("/api/attachments/{id}/content"));

    // The answer is the owner's own route, so it serves the same bytes.
    let response = service.get(&url).send().await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "text/plain");
    assert_eq!(response.bytes().await.unwrap().as_ref(), b"hi");

    // The owner's deletion is the only one: once the record is gone, both the URL
    // creation and the route it named answer 404.
    let response = service
        .client
        .delete(format!("{}/api/attachments/{id}", service.url))
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 204);
    let (status, _) = create_url(&service, json!({ "kind": "attachment", "id": id })).await;
    assert_eq!(status, 404);
    assert_eq!(service.get(&url).send().await.unwrap().status(), 404);

    let (status, _) = create_url(&service, json!({ "kind": "attachment", "id": "missing" })).await;
    assert_eq!(status, 404);
    let (status, _) = create_url(&service, json!({ "kind": "folder", "id": "missing" })).await;
    assert_eq!(status, 400);
}

#[tokio::test]
async fn an_attachment_asset_url_keeps_the_content_route_rule_across_projects() {
    let dir = TempDir::new();
    let (service, _) = setup(&dir, Options::default(), "codex").await;
    let other = second_thread(&service, &dir).await;
    let attachment = upload(&service, &other, "other.txt", "text/plain", b"elsewhere").await;
    let id = attachment["id"].as_str().unwrap().to_owned();

    // `GET /api/attachments/{id}/content` is not scoped to a thread or project, so
    // the asset URL for the same id is not either: the owner's rule decides.
    let (status, body) = create_url(&service, json!({ "kind": "attachment", "id": id })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body["url"].as_str().unwrap(),
        format!("/api/attachments/{id}/content")
    );
    let response = service
        .get(body["url"].as_str().unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.bytes().await.unwrap().as_ref(), b"elsewhere");
}

#[tokio::test]
async fn the_render_asset_url_is_the_published_route_and_another_threads_render_is_not_found() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let render = publish(&service, &thread, "<!doctype html><p>report</p>").await;
    let id = render["id"].as_str().unwrap().to_owned();
    let published = render["url"].as_str().unwrap().to_owned();

    let (status, body) = create_url(
        &service,
        json!({ "kind": "render", "thread_id": thread, "id": id }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["url"].as_str().unwrap(), published);
    assert!(!published.contains("render="), "{published}");
    assert!(!published.contains("token="), "{published}");

    // The route names the page but mints no capability: without a credential or that
    // render's frame token it is refused, and with the service credential it serves
    // the page the publish stored.
    let response = service
        .client
        .get(format!("{}{published}", service.url))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
    let response = service.get(&published).send().await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.headers()["content-type"],
        "text/html; charset=utf-8"
    );
    assert_eq!(
        response.bytes().await.unwrap().as_ref(),
        b"<!doctype html><p>report</p>"
    );

    // A render id belongs to one thread's folder, so another thread's id is not
    // found even though this service published it.
    let other = second_thread(&service, &dir).await;
    let (status, _) = create_url(
        &service,
        json!({ "kind": "render", "thread_id": other, "id": id }),
    )
    .await;
    assert_eq!(status, 404);
    let (status, _) = create_url(
        &service,
        json!({ "kind": "render", "thread_id": thread, "id": "missing" }),
    )
    .await;
    assert_eq!(status, 404);
    let (status, _) = create_url(
        &service,
        json!({ "kind": "render", "thread_id": thread, "id": "../index.html" }),
    )
    .await;
    assert_eq!(status, 404);

    // Deleting the thread removes its render folder, so the URL owner answers 404.
    let response = service
        .client
        .delete(format!("{}/api/threads/{thread}", service.url))
        .bearer_auth(&service.token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 204);
    let (status, _) = create_url(
        &service,
        json!({ "kind": "render", "thread_id": thread, "id": id }),
    )
    .await;
    assert_eq!(status, 404);
}
