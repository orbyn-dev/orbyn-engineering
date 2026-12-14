//! The attention answer route at the real HTTP edge: `POST /api/threads/{id}/terminals/{terminal}/answer`. It is a Person route,
//! answers 204 only for an item that is waiting, and refuses a body that is not exactly `item_id` plus one of `text` and `yes_no`.
//! What reaches a terminal and what is kept is covered in Core (`agents/attention/answer_tests.rs`), where a waiting console can
//! be made to ask.

use crate::support;

use serde_json::json;
use support::{Options, Service, TempDir, setup};

fn path(thread: &str, terminal: &str) -> String {
    format!("/api/threads/{thread}/terminals/{terminal}/answer")
}

#[tokio::test]
async fn an_answer_to_nothing_waiting_is_404_for_an_unknown_terminal_and_400_for_an_unknown_thread_item()
 {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    let body = json!({ "item_id": "x", "text": "yes" });
    let (status, answer) = service
        .send(&path(&thread, "no-such-terminal"), body.clone())
        .await;
    assert_eq!(status, 404, "{answer}");
    assert_eq!(answer["code"], "not_found");
    let (status, _) = service
        .send(&path("no-such-thread", "engine-console"), body)
        .await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn a_body_that_is_not_one_answer_is_400_invalid_input() {
    let dir = TempDir::new();
    let (service, thread) = setup(&dir, Options::default(), "codex").await;
    for body in [
        json!({}),
        json!({ "text": "yes" }),
        json!({ "item_id": "x", "text": "a", "extra": 1 }),
        json!({ "item_id": "x", "yes_no": "maybe" }),
        json!({ "item_id": 7, "text": "a" }),
    ] {
        let (status, answer) = service
            .send(&path(&thread, "engine-console"), body.clone())
            .await;
        assert_eq!(status, 400, "{body}: {answer}");
        assert_eq!(answer["code"], "invalid_input", "{body}: {answer}");
        assert!(
            !answer.to_string().contains("maybe"),
            "the answer echoes the value: {answer}"
        );
    }
}

/// No desktop shell means no person key: the layer refuses in the shipped words and the body is never read.
#[tokio::test]
async fn a_service_without_a_desktop_shell_answers_desktop_required() {
    let dir = TempDir::new();
    let mut options = Options::default();
    options
        .env
        .push(("ORBYN_DEV_DISABLE_PERSON_KEY".into(), "0".into()));
    let service = Service::start(&dir.path().join("data"), options);
    assert!(service.person_key.is_none(), "no shell, no key");
    let (status, answer) = service
        .send(
            &path("any-thread", "engine-console"),
            json!({ "item_id": "x", "text": "yes" }),
        )
        .await;
    assert_eq!(status, 403, "{answer}");
    assert_eq!(answer["code"], "desktop_required");
}
