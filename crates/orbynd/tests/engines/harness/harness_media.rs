//! A saved connection, a restarted service and the actual provider request.
use std::io::Cursor;

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

use super::harness_coding::init_repo_with;
use super::routing_mock::{LoopbackProviderServer, openai_text_step};
use crate::support::{Options, Service, TempDir};

async fn setup(dir: &TempDir) -> (Service, LoopbackProviderServer, String, Value) {
    let server = LoopbackProviderServer::start(|_, _| {
        openai_text_step(
            "marked",
            "received",
            json!({"prompt_tokens":30,"completion_tokens":2,"total_tokens":32}),
        )
    })
    .await;
    let repo = dir.path().join("repo");
    init_repo_with(&repo, "media fixture");
    let svc = Service::start(
        &dir.path().join("data"),
        Options {
            env: vec![("ORBYN_HARNESS_BETA".into(), "1".into())],
            args: Vec::new(),
        },
    );
    let project = svc.project(&repo, true).await;
    let profile = json!({
        "profile_id":"media","name":"Test connection","protocol":"open_ai_chat_completions",
        "endpoint_url":server.url(""),"auth_mode":"none_local_trusted","explicit_local_trust":true,
        "model_id":"plain","allowed_models":["plain","visual"],
        "model_settings":{
            "plain":{"overrides":{"id":"plain","input_modalities":["text"],"max_output_tokens":128}},
            "visual":{"overrides":{"id":"visual","input_modalities":["text","image"],"effort_levels":["low","high"],"max_output_tokens":512},"preferred_effort":"low"}
        }
    });
    let (status, saved) = svc.send("/api/harness/profiles", profile.clone()).await;
    assert_eq!(status, 200, "{saved}");
    (svc.restart(), server, project, profile)
}

async fn upload(svc: &Service, thread: &str, bytes: &[u8]) -> Value {
    let res = svc
        .post(&format!("/api/threads/{thread}/attachments"))
        .query(&[("name", "private-marker-5642.png")])
        .header("Content-Type", "image/png")
        .body(bytes.to_vec())
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 201);
    let body: Value = res.json().await.unwrap();
    assert!(body["id"].is_string());
    body["id"].clone()
}

#[tokio::test]
async fn restarted_harness_delivers_marked_image_only_to_selected_visual_model() {
    let dir = TempDir::new();
    let (svc, server, project, _) = setup(&dir).await;
    let profiles = svc.json("/api/harness/profiles").await;
    let settings = &profiles["profiles"][0]["model_settings"];
    assert_eq!(settings["visual"]["preferred_effort"], "low");
    assert_eq!(settings["plain"]["overrides"]["max_output_tokens"], 128);
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(3, 2, image::Rgb([56, 42, 137])))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let bytes = png.into_inner();
    let thread = svc.thread(&project, "orbyn-harness").await;
    let id = upload(&svc, &thread, &bytes).await;
    let (status,run)=svc.send(&format!("/api/threads/{thread}/runs"),json!({
        "prompt":"Read this marker","model":"media:visual","effort":"high","attachment_ids":[id]
    })).await;
    assert_eq!(status, 202, "{run}");
    assert_eq!(svc.finished(&thread).await, "completed");
    let requests = server.post_requests();
    assert_eq!(requests.len(), 1);
    let body = &requests[0].body;
    assert_eq!(body["model"], "visual");
    assert_eq!(body["reasoning_effort"], "high");
    assert_eq!(body["max_completion_tokens"], 512);
    let marker = format!("data:image/png;base64,{}", STANDARD.encode(&bytes));
    let user = body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["role"] == "user")
        .unwrap();
    assert_eq!(
        user["content"],
        json!([{"type":"text","text":"Read this marker"},{"type":"image_url","image_url":{"url":marker}}])
    );
    let wire = body.to_string();
    assert_eq!(wire.matches(&marker).count(), 1);
    assert!(!wire.contains("private-marker-5642"));
    let plain = svc.thread(&project, "orbyn-harness").await;
    let other = upload(&svc, &plain, &bytes).await;
    let (status, run) = svc
        .send(
            &format!("/api/threads/{plain}/runs"),
            json!({
                "prompt":"Must not send","model":"media:plain","attachment_ids":[other]
            }),
        )
        .await;
    assert_eq!(status, 400, "{run}");
    let (status, error) = svc
        .send(
            &format!("/api/threads/{plain}/queue"),
            json!({"prompt":"Keep this draft","model":"media:plain","attachment_ids":[other]}),
        )
        .await;
    assert_eq!(status, 400, "{error}");
    let mut corrupt = bytes.clone();
    corrupt.truncate(corrupt.len() / 2);
    let broken = upload(&svc, &plain, &corrupt).await;
    let mut wide_png = Cursor::new(Vec::new());
    image::DynamicImage::new_luma8(8193, 1)
        .write_to(&mut wide_png, image::ImageFormat::Png)
        .unwrap();
    let wide = upload(&svc, &plain, wide_png.get_ref()).await;
    for path in ["runs", "queue"] {
        for attachment in [&broken, &id, &wide] {
            let (status, error) = svc.send(
                &format!("/api/threads/{plain}/{path}"),
                json!({"prompt":"Keep this draft","model":"media:visual","attachment_ids":[attachment]}),
            ).await;
            assert_eq!(status, 400, "{error}");
            assert!(!error.to_string().contains("private-marker-5642"));
        }
    }
    assert_eq!(server.post_requests().len(), 1);
    let (status, run) = svc
        .send(
            &format!("/api/threads/{plain}/runs"),
            json!({
                "prompt":"Text only","model":"media:plain"
            }),
        )
        .await;
    assert_eq!(status, 202, "{run}");
    assert_eq!(svc.finished(&plain).await, "completed");
    let requests = server.post_requests();
    assert_eq!(requests.len(), 2);
    let body = &requests[1].body;
    assert_eq!(body["model"], "plain");
    assert_eq!(body["max_completion_tokens"], 128);
    assert!(body.get("reasoning_effort").is_none());
    assert!(!body.to_string().contains(&marker));
    svc.stop().await;
}

#[tokio::test]
async fn removed_harness_model_cannot_dispatch_to_the_global_fallback() {
    let dir = TempDir::new();
    let (svc, server, project, mut profile) = setup(&dir).await;
    let thread = svc.thread(&project, "orbyn-harness").await;
    let (status, body) = svc.patch(&thread, json!({"model":"media:visual"})).await;
    assert_eq!(status, 200, "{body}");
    let response = svc
        .client
        .put(format!("{}/api/preferences", svc.url))
        .bearer_auth(&svc.token)
        .json(&json!({"values":{"fallback_model":"media:plain"}}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    profile["allowed_models"] = json!(["plain"]);
    profile["model_settings"]
        .as_object_mut()
        .unwrap()
        .remove("visual");
    let (status, body) = svc.send("/api/harness/profiles", profile).await;
    assert_eq!(status, 200, "{body}");
    let svc = svc.restart();
    let models = svc
        .json("/api/engines/orbyn-harness/models?refresh=true")
        .await;
    let listed = models["models"].as_array().unwrap();
    assert!(listed.iter().any(|m| m["id"] == "media:plain"));
    assert!(!listed.iter().any(|m| m["id"] == "media:visual"));
    svc.admit(&thread, "Do not change destination").await;
    assert_eq!(svc.finished(&thread).await, "failed");
    assert!(server.post_requests().is_empty());
    let kept = svc.json(&format!("/api/threads/{thread}")).await;
    assert_eq!(kept["model"], "media:visual");
    svc.stop().await;
}

#[tokio::test]
async fn scheduled_harness_jobs_use_the_task_profile_unless_a_model_was_saved() {
    let dir = TempDir::new();
    let (svc, server, project, mut profile) = setup(&dir).await;
    let mut inherited = String::new();
    for (index, saved) in [None, Some("media:plain")].into_iter().enumerate() {
        let (status, task) = svc
            .send(
                "/api/tasks",
                json!({
                    "project_id":project,"name":format!("Job {index}"),"prompt":"Summarize",
                    "engine":"orbyn-harness","model":saved,"schedule":{"kind":"webhook"}
                }),
            )
            .await;
        assert_eq!(status, 200, "{task}");
        let id = task["id"].as_str().unwrap();
        let response = svc.client.put(format!("{}/api/harness/effective-model", svc.url))
            .bearer_auth(&svc.token)
            .json(&json!({"project_id":project,"schedule_id":id,"profile_id":"media","model_override":"visual"}))
            .send().await.unwrap();
        assert_eq!(response.status(), 200);
        let (status, started) = svc.send(&format!("/api/tasks/{id}/run"), json!({})).await;
        assert_eq!(status, 202, "{started}");
        let thread = started["thread_id"].as_str().unwrap();
        let expected = saved.unwrap_or("media:visual");
        // Wait for actual admission, not merely an empty queue before the drain starts.
        crate::support::poll_until(std::time::Duration::from_secs(120), || async {
            (server.post_requests().len() > index).then_some(())
        })
        .await
        .expect("manual task never reached the model");
        assert_eq!(svc.finished(thread).await, "completed");
        let stored = svc.json(&format!("/api/threads/{thread}")).await;
        assert_eq!(stored["model"], expected);
        let calls = server.post_requests();
        assert_eq!(calls.len(), index + 1);
        let wire = &calls[index].body;
        assert_eq!(wire["model"], expected.strip_prefix("media:").unwrap());
        if saved.is_none() {
            inherited = id.to_owned();
            assert_eq!(wire["reasoning_effort"], "low");
            assert_eq!(wire["max_completion_tokens"], 512);
        } else {
            assert!(wire.get("reasoning_effort").is_none());
            assert_eq!(wire["max_completion_tokens"], 128);
        }
    }

    // An automatic trigger after a different model ran must still use its own scope.
    let (status, hook) = svc
        .send(&format!("/api/tasks/{inherited}/webhook"), json!({}))
        .await;
    assert_eq!(status, 200);
    let url = format!("{}{}", svc.url, hook["path"].as_str().unwrap());
    let response = reqwest::Client::new()
        .post(url)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 202);
    crate::support::poll_until(std::time::Duration::from_secs(120), || async {
        (server.post_requests().len() >= 3).then_some(())
    })
    .await
    .expect("webhook never reached the model");
    let deliveries = svc
        .json(&format!("/api/tasks/{inherited}/deliveries"))
        .await;
    assert_eq!(
        svc.finished(deliveries[0]["thread_id"].as_str().unwrap())
            .await,
        "completed"
    );
    assert_eq!(server.post_requests()[2].body["model"], "visual");

    let mut alternate = profile.clone();
    // Removing the scoped override from the allowlist must not reroute to plain.
    profile["allowed_models"] = json!(["plain"]);
    profile["model_settings"]
        .as_object_mut()
        .unwrap()
        .remove("visual");
    let (status, result) = svc.send("/api/harness/profiles", profile).await;
    assert_eq!(status, 200, "{result}");
    let (status, result) = svc
        .send(&format!("/api/tasks/{inherited}/run"), json!({}))
        .await;
    assert_eq!(status, 400, "{result}");
    assert_eq!(server.post_requests().len(), 3);

    // A deleted task connection must never send an unattended prompt to a valid fallback.
    let deleted = svc
        .client
        .delete(format!("{}/api/harness/profiles/media", svc.url))
        .bearer_auth(&svc.token)
        .send()
        .await
        .unwrap();
    assert_eq!(deleted.status(), 204);
    alternate["profile_id"] = json!("alternate");
    alternate["name"] = json!("Alternate");
    let (status, result) = svc.send("/api/harness/profiles", alternate).await;
    assert_eq!(status, 200, "{result}");
    let response = svc
        .client
        .put(format!("{}/api/harness/effective-model", svc.url))
        .bearer_auth(&svc.token)
        .json(&json!({"project_id":project,"profile_id":"alternate"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let (status, result) = svc
        .send(&format!("/api/tasks/{inherited}/run"), json!({}))
        .await;
    assert_eq!(status, 400, "{result}");
    assert_eq!(server.post_requests().len(), 3);
    svc.stop().await;
}

#[tokio::test]
async fn explicit_provider_default_on_creation_suppresses_saved_high_on_the_wire() {
    let dir = TempDir::new();
    let (svc, server, project, mut profile) = setup(&dir).await;
    profile["model_settings"]["visual"]["preferred_effort"] = json!("high");
    let (status, saved) = svc.send("/api/harness/profiles", profile).await;
    assert_eq!(status, 200, "{saved}");
    for effort in [None, Some("default")] {
        let mut request = json!({
            "project_id": project, "engine": "orbyn-harness", "model": "media:visual",
            "title": "Effort control", "worktree": null, "skill_profile": null
        });
        if let Some(value) = effort {
            request["effort"] = json!(value);
        }
        let (status, thread) = svc.send("/api/threads", request).await;
        assert_eq!(status, 201, "{thread}");
        assert_eq!(thread["effort"].as_str(), effort);
        let id = thread["id"].as_str().unwrap();
        svc.admit(id, "Check effort").await;
        assert_eq!(svc.finished(id).await, "completed");
    }
    let requests = server.post_requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].body["reasoning_effort"], "high");
    assert!(requests[1].body.get("reasoning_effort").is_none());
    svc.stop().await;
}

#[tokio::test]
async fn queued_visual_turn_delivers_two_images_once_and_does_not_replay_bytes() {
    let dir = TempDir::new();
    let (svc, server, project, _) = setup(&dir).await;
    let thread = svc.thread(&project, "orbyn-harness").await;
    let path = format!("/api/threads/{thread}/queue");
    let mut ids = Vec::new();
    let mut parts = vec![json!({"type":"text","text":"Compare these markers"})];
    let mut markers = Vec::new();
    for color in [[56, 42, 137], [10, 20, 30]] {
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(3, 2, image::Rgb(color)))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        ids.push(upload(&svc, &thread, png.get_ref()).await);
        let marker = format!("data:image/png;base64,{}", STANDARD.encode(png.get_ref()));
        parts.push(json!({"type":"image_url","image_url":{"url":marker}}));
        markers.push(marker);
    }
    let profiles = svc.json("/api/harness/profiles").await;
    let profile = &profiles["profiles"][0];
    let body = json!({"prompt":"Compare these markers","model":"media:visual","attachment_ids":ids,
        "expected_harness":{"profile_id":"media", "model_id":"visual", "revision":profile["revision"],
        "probe_generation":profile["probe_generation"]}});
    for operation in ["runs", "queue"] {
        let url = format!("/api/threads/{thread}/{operation}");
        let (status, _) = svc.send(&url, body.clone()).await;
        assert_eq!(status, 400);
        for (field, replacement) in [
            ("model_id", json!("plain")),
            ("profile_id", json!("other")),
            ("revision", json!(0)),
            ("probe_generation", json!("stale")),
        ] {
            let mut stale = body.clone();
            stale["expected_harness"][field] = replacement;
            let refused = svc
                .post(&url)
                .header("Idempotency-Key", format!("stale-{operation}-{field}"))
                .json(&stale)
                .send()
                .await
                .unwrap();
            assert_eq!(
                refused.status().as_u16(),
                409,
                "{operation} accepted stale {field}"
            );
        }
    }
    assert!(server.post_requests().is_empty());
    let enqueue = || {
        svc.post(&path)
            .header("Idempotency-Key", "queue-5642")
            .json(&body)
    };
    let accepted = enqueue().send().await.unwrap();
    assert_eq!(accepted.status().as_u16(), 201);
    let queued: Value = accepted.json().await.unwrap();
    assert_eq!(queued["attachment_ids"], json!(ids));
    assert!(queued["id"].is_string());
    crate::support::poll_until(std::time::Duration::from_secs(10), || async {
        (!server.post_requests().is_empty()).then_some(())
    })
    .await
    .expect("queued turn never reached the visual model");
    assert_eq!(svc.finished(&thread).await, "completed");
    let replay = enqueue().send().await.unwrap();
    assert_eq!(replay.status().as_u16(), 201);
    assert_eq!(replay.json::<Value>().await.unwrap()["id"], queued["id"]);
    assert_eq!(svc.json(&path).await, json!([]));
    let requests = server.post_requests();
    assert_eq!(requests.len(), 1);
    let first = &requests[0].body;
    assert_eq!(first["model"], "visual");
    let user = first["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["role"] == "user")
        .unwrap();
    assert_eq!(user["content"], json!(parts));
    let (status, run) = svc
        .send(
            &format!("/api/threads/{thread}/runs"),
            json!({"model":"media:visual","prompt":"Text follow-up"}),
        )
        .await;
    assert_eq!(status, 202, "{run}");
    assert_eq!(svc.finished(&thread).await, "completed");
    let requests = server.post_requests();
    assert_eq!(requests.len(), 2);
    for marker in markers {
        assert_eq!(first.to_string().matches(&marker).count(), 1);
        assert!(!requests[1].body.to_string().contains(&marker));
    }
    svc.stop().await;
}
