//! `POST /api/crew/tasks` over HTTP: the Preview gate, the person key, the local-only refusal, the body's shape, the caps, and the
//! fixed refusals for the project, the goal, the brief and the evidence. A successful start needs a routed engine and is tested in
//! the core (`crew::tests::start_from_brief`); these requests stop before one is read.

use std::path::PathBuf;
use std::sync::Arc;

use orbyn_core::store::NewProject;
use orbyn_core::{Core, CoreConfig};
use serde_json::{Value, json};
use tokio::net::TcpListener;

use super::router;
use crate::http::AppState;
use crate::http::access::Access;

const PERSON_KEY: &str = "the-person-key";
const SECRET_REFUSED: &str =
    "A secret was found in the goal, brief or evidence. Remove it and try again.";

struct Served {
    port: u16,
    core: Arc<Core>,
    dir: PathBuf,
}

async fn serve(name: &str, preview: bool, remote: bool, person_key: Option<&str>) -> Served {
    let dir =
        std::env::temp_dir().join(format!("orbynd-start-brief-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut config = CoreConfig::new(dir.join("data"), "http://127.0.0.1:1".into());
    let absent = dir.join("absent-native");
    assert!(absent.is_absolute() && absent.starts_with(&dir) && !absent.exists());
    config.engines.claude_program = absent.join("claude.exe").to_string_lossy().into_owned();
    config.engines.codex_program = absent.join("codex.exe").to_string_lossy().into_owned();
    config.engines.lookup_latest = false;
    config.engines.known_engine_ids = Some(Vec::new());
    config.crew_preview = preview;
    config.crew_confine_workers = false;
    let core = Arc::new(Core::open(config).unwrap());
    let access = Access::new("token", vec![], None).with_person_key(person_key);
    let app = router(AppState {
        core: core.clone(),
        access: Arc::new(access),
        remote,
        ui_dir: None,
        images: Arc::new(orbyn_core::browser::remote_images::ImageProxy::default()),
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await });
    Served { port, core, dir }
}

impl Served {
    /// A trusted project with one folder, and its id.
    fn project(&self, name: &str, trusted: bool) -> String {
        let path = self.dir.join(name);
        std::fs::create_dir_all(&path).unwrap();
        let path_text = path.to_string_lossy();
        let project = self
            .core
            .store
            .add_project(NewProject {
                path: &path_text,
                name,
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        if trusted {
            self.core.store.trust_project(&project.id, "user").unwrap();
        }
        project.id
    }

    /// A thread of a project, for an evidence reference.
    fn thread(&self, project: &str, name: &str) -> String {
        let path = self.dir.join(name);
        std::fs::create_dir_all(&path).unwrap();
        self.core
            .store
            .create_thread(orbyn_core::store::NewThread {
                project_id: project.to_owned(),
                title: name.into(),
                engine: "claude".into(),
                model: None,
                cwd: path.to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap()
            .id
    }

    fn audit(&self) -> Vec<String> {
        self.core
            .store
            .list_audit(None, 200)
            .unwrap()
            .into_iter()
            .map(|row| row.action)
            .filter(|action| action.starts_with("crew.task"))
            .collect()
    }

    async fn start_as(
        &self,
        body: Option<&str>,
        token: Option<&str>,
        person: Option<&str>,
    ) -> (u16, Value) {
        let url = format!("http://127.0.0.1:{}/api/crew/tasks", self.port);
        let mut request = reqwest::Client::new().post(url);
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        if let Some(person) = person {
            request = request.header("x-orbyn-person", person);
        }
        if let Some(body) = body {
            request = request
                .header("content-type", "application/json")
                .body(body.to_owned());
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    async fn start(&self, body: &Value) -> (u16, Value) {
        let text = body.to_string();
        self.start_as(Some(text.as_str()), Some("token"), Some(PERSON_KEY))
            .await
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn body(project: &str) -> Value {
    json!({
        "project": project,
        "goal": "Make the flaky test reliable.",
        "brief": "Find why the test fails at random and fix it without weakening it.",
    })
}

#[tokio::test]
async fn with_the_flag_off_the_route_is_not_found_and_writes_no_audit() {
    let app = serve("off", false, false, Some(PERSON_KEY)).await;
    let project = app.project("repo", true);
    let (status, answer) = app.start(&body(&project)).await;
    assert_eq!((status, answer["code"].as_str()), (404, Some("not_found")));
    assert!(app.audit().is_empty());
    assert_eq!(
        app.core
            .store
            .list_threads(Some(project.as_str()), false)
            .unwrap()
            .len(),
        0,
        "no lead thread was made"
    );
}

#[tokio::test]
async fn an_agent_caller_and_a_request_without_the_person_key_are_refused() {
    let app = serve("person", true, false, Some(PERSON_KEY)).await;
    let project = app.project("repo", true);
    let payload = body(&project).to_string();
    for person in [None, Some("wrong")] {
        let (status, answer) = app
            .start_as(Some(payload.as_str()), Some("token"), person)
            .await;
        assert_eq!(
            (status, answer["code"].as_str()),
            (403, Some("person_required"))
        );
    }
    // The correct key is needed even when the body is read: an unknown project is the route's own answer then.
    let unknown = body("no-such-project").to_string();
    let (status, answer) = app
        .start_as(Some(unknown.as_str()), Some("token"), Some(PERSON_KEY))
        .await;
    assert_eq!((status, answer["code"].as_str()), (404, Some("not_found")));
    assert!(app.audit().is_empty());
}

#[tokio::test]
async fn a_remote_viewer_is_refused_before_anything_is_read() {
    let app = serve("remote", true, true, Some(PERSON_KEY)).await;
    let project = app.project("repo", true);
    let (status, answer) = app.start(&body(&project)).await;
    assert_eq!((status, answer["code"].as_str()), (403, Some("local_only")));
    assert!(app.audit().is_empty());
}

#[tokio::test]
async fn a_client_sent_output_is_refused_at_the_top_level_and_in_the_evidence() {
    let app = serve("output", true, false, Some(PERSON_KEY)).await;
    let project = app.project("repo", true);
    let mut top = body(&project);
    top["output"] = json!("the client's own text");
    let (status, answer) = app.start(&top).await;
    assert_eq!(
        (status, answer["code"].as_str()),
        (400, Some("invalid_input")),
        "{answer}"
    );
    let mut nested = body(&project);
    nested["evidence"] = json!({
        "kind": "terminal_block", "thread": "t", "terminal": "main", "block": "b",
        "output": "the client's own text",
    });
    let (status, answer) = app.start(&nested).await;
    assert_eq!(
        (status, answer["code"].as_str()),
        (400, Some("invalid_input")),
        "{answer}"
    );
    assert!(app.audit().is_empty());
}

#[tokio::test]
async fn the_project_errors_are_their_fixed_answers() {
    let app = serve("project", true, false, Some(PERSON_KEY)).await;
    let untrusted = app.project("untrusted", false);
    let (status, answer) = app.start(&body(&untrusted)).await;
    assert_eq!(status, 403);
    assert_eq!(answer["code"], "folder_untrusted");
    assert_eq!(
        answer["message"],
        "trust this folder before starting an engine in it"
    );
    let (status, answer) = app.start(&body("no-such-project")).await;
    assert_eq!((status, answer["code"].as_str()), (404, Some("not_found")));
    assert!(app.audit().is_empty());
}

#[tokio::test]
async fn the_goal_and_brief_caps_are_exact_and_store_nothing() {
    let app = serve("caps", true, false, Some(PERSON_KEY)).await;
    let project = app.project("repo", true);
    let threads = app
        .core
        .store
        .list_threads(Some(project.as_str()), false)
        .unwrap()
        .len();
    for (field, value) in [
        ("goal", json!("")),
        ("goal", json!("one\ntwo")),
        ("goal", json!("x".repeat(201))),
        ("brief", json!("")),
        ("brief", json!("x".repeat(8001))),
    ] {
        let mut payload = body(&project);
        payload[field] = value;
        let (status, answer) = app.start(&payload).await;
        assert_eq!(
            (status, answer["code"].as_str()),
            (400, Some("invalid_input")),
            "{field}: {answer}"
        );
    }
    assert_eq!(
        app.core
            .store
            .list_threads(Some(project.as_str()), false)
            .unwrap()
            .len(),
        threads,
        "no lead thread was made"
    );
    assert!(app.audit().is_empty());
}

#[tokio::test]
async fn a_secret_in_the_goal_or_brief_is_refused_without_echoing_it() {
    let app = serve("secret", true, false, Some(PERSON_KEY)).await;
    let project = app.project("repo", true);
    let secret = format!("sk-{}", "a1".repeat(12));
    for field in ["goal", "brief"] {
        let mut payload = body(&project);
        payload[field] = json!(format!("Do this {secret} now"));
        let (status, answer) = app.start(&payload).await;
        assert_eq!(
            (status, answer["code"].as_str()),
            (400, Some("invalid_input")),
            "{field}: {answer}"
        );
        assert_eq!(answer["message"], SECRET_REFUSED);
        assert!(!answer.to_string().contains(secret.as_str()), "{answer}");
    }
    assert!(app.audit().is_empty());
    assert_eq!(
        app.core
            .store
            .list_threads(Some(project.as_str()), false)
            .unwrap()
            .len(),
        0
    );
}

#[tokio::test]
async fn evidence_for_an_unknown_thread_terminal_or_block_is_the_same_not_found() {
    let app = serve("evidence", true, false, Some(PERSON_KEY)).await;
    let project = app.project("repo", true);
    let thread = app.thread(&project, "repo");
    for evidence in [
        json!({ "kind": "terminal_block", "thread": "no-thread", "terminal": "main", "block": "b" }),
        json!({ "kind": "terminal_block", "thread": thread, "terminal": "no-terminal", "block": "b" }),
        json!({ "kind": "terminal_block", "thread": thread, "terminal": "main", "block": "no-block" }),
    ] {
        let mut payload = body(&project);
        payload["evidence"] = evidence.clone();
        let (status, answer) = app.start(&payload).await;
        assert_eq!(
            (status, answer["code"].as_str()),
            (404, Some("not_found")),
            "{evidence}: {answer}"
        );
    }
    // The kind is a closed word: anything but `terminal_block` is the body's own 400.
    let mut payload = body(&project);
    payload["evidence"] = json!({
        "kind": "other", "thread": thread, "terminal": "main", "block": "b"
    });
    let (status, answer) = app.start(&payload).await;
    assert_eq!(
        (status, answer["code"].as_str()),
        (400, Some("invalid_input")),
        "{answer}"
    );
    assert!(app.audit().is_empty());
}

#[tokio::test]
async fn another_projects_thread_is_not_found() {
    let app = serve("other", true, false, Some(PERSON_KEY)).await;
    let project = app.project("one", true);
    let other = app.project("two", true);
    let thread = app.thread(&other, "two");
    let mut payload = body(&project);
    payload["evidence"] = json!({
        "kind": "terminal_block", "thread": thread, "terminal": "main", "block": "b"
    });
    let (status, answer) = app.start(&payload).await;
    assert_eq!((status, answer["code"].as_str()), (404, Some("not_found")));
    assert!(app.audit().is_empty());
}

#[tokio::test]
async fn ack_grants_and_seen_revision_are_validated_at_the_http_boundary() {
    let app = serve("grants-wire", true, false, Some(PERSON_KEY)).await;
    let project = app.project("repo", true);

    // An unknown grant code is refused at deserialization before touching core.
    let mut bad_grant = body(&project);
    bad_grant["ack_grants"] = json!(["not_a_grant"]);
    let (status, answer) = app.start(&bad_grant).await;
    assert_eq!(
        (status, answer["code"].as_str()),
        (400, Some("invalid_input")),
        "{answer}"
    );

    // Valid seen_revision and ack_grants deserialize cleanly and reach core (which lacks a routed engine here).
    let mut valid = body(&project);
    valid["profile"] = json!("builtin:careful");
    valid["seen_revision"] = json!(1);
    valid["ack_grants"] = json!(["full_access"]);
    let (status, answer) = app.start(&valid).await;
    assert_eq!(
        (status, answer["code"].as_str()),
        (503, Some("engine_unavailable")),
        "{answer}"
    );
    assert!(app.audit().is_empty());
}
