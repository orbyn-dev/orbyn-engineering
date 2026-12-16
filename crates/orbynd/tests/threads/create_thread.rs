//! F25: a new worktree's branch name follows the naming mode, through the real service
//! over HTTP and real Git. The engine is the protocol double, so its one-shot calls are
//! recorded at the executable boundary: the prompts on stdin are the wire evidence.

use crate::support;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde_json::{Value, json};
use support::{FAKE, Options, Service, TempDir, run_git};

const ENGINE: &str = "codex";

/// Records every one-shot prompt and makes the engine answer `reply` to a branch-name
/// request. Any other one-shot still answers the title double's reply.
fn one_shot_options(dir: &TempDir, reply: &str) -> (PathBuf, Options) {
    let record = dir.path().join("one-shot");
    let options = Options {
        env: vec![
            (
                "ORBYN_FAKE_ONE_SHOT_FILE".into(),
                record.to_string_lossy().into_owned(),
            ),
            ("ORBYN_FAKE_BRANCH_NAME".into(), reply.to_owned()),
        ],
        ..Options::default()
    };
    (record, options)
}

fn init_repo(repo: &Path) {
    std::fs::create_dir_all(repo).unwrap();
    std::fs::write(repo.join("README.md"), "fixture\n").unwrap();
    run_git(repo, &["init", "-q", "-b", "main"]);
    run_git(repo, &["config", "user.email", "t@example.com"]);
    run_git(repo, &["config", "user.name", "T"]);
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-qm", "Initial"]);
}

/// A trusted real Git project, so the service makes real worktrees beside it.
async fn project(dir: &TempDir, options: Options) -> (Service, String, PathBuf) {
    let service = Service::start(&dir.path().join("data"), options);
    let repo = dir.path().join("project");
    init_repo(&repo);
    let project = service.project(&repo, true).await;
    (service, project, repo)
}

async fn put(service: &Service, path: &str, body: Value) -> (u16, Value) {
    let response = service
        .client
        .put(format!("{}{path}", service.url))
        .bearer_auth(&service.token)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

async fn set_preferences(service: &Service, values: Value) {
    let (status, body) = put(service, "/api/preferences", json!({ "values": values })).await;
    assert_eq!(status, 200, "{body}");
}

/// Creates a worktree thread whose title stays the service default: the seed names the
/// branch only, as the browser draft's does.
async fn new_worktree_thread(
    service: &Service,
    project: &str,
    purpose: &str,
    seed: &str,
) -> (u16, Value) {
    service
        .send(
            "/api/threads",
            json!({
                "project_id": project,
                "engine": ENGINE,
                "model": null,
                "title": null,
                "branch_name_seed": seed,
                "worktree": purpose,
                "skill_profile": null,
            }),
        )
        .await
}

fn branch_exists(repo: &Path, branch: &str) -> bool {
    Command::new("git")
        .args([
            "-C",
            repo.to_str().unwrap(),
            "rev-parse",
            "--verify",
            &format!("refs/heads/{branch}"),
        ])
        .output()
        .unwrap()
        .status
        .success()
}

async fn wait_for_title(service: &Service, id: &str, title: &str) {
    for _ in 0..200 {
        if service.json(&format!("/api/threads/{id}")).await["title"] == title {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the title never became {title}");
}

#[tokio::test]
async fn create_thread_custom_naming_asks_the_engine_with_the_instructions() {
    let dir = TempDir::new();
    let (record, options) = one_shot_options(&dir, "release/rewrite-login");
    let (service, project, repo) = project(&dir, options).await;
    set_preferences(
        &service,
        json!({
            "branch_naming_mode": "custom",
            "branch_name_instructions": "Use release/ and the issue number 42.",
        }),
    )
    .await;

    let (status, thread) =
        new_worktree_thread(&service, &project, "login-timeout", "Add the login timeout").await;
    assert_eq!(status, 201, "{thread}");
    assert_eq!(
        thread["title"], "New thread",
        "the seed never becomes the thread title"
    );
    assert_eq!(thread["worktree"]["branch"], "release/rewrite-login");
    assert!(
        branch_exists(&repo, "release/rewrite-login"),
        "the model-written name is a real local ref"
    );

    let prompt = std::fs::read_to_string(&record).expect("the engine answered one prompt");
    assert!(
        prompt.contains("Use release/ and the issue number 42."),
        "the instructions reach the prompt: {prompt}"
    );
    assert!(
        prompt.contains("Add the login timeout"),
        "the seed reaches the prompt: {prompt}"
    );
    assert!(
        !prompt.contains("## Conversation"),
        "the branch-name prompt is not the title prompt: {prompt}"
    );
    let args = std::fs::read_to_string(record.with_extension("args")).unwrap();
    assert!(
        args.contains("fake-small"),
        "the resolved text model: {args}"
    );

    let audit = service.json("/api/audit?limit=100").await;
    let row = audit
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["action"] == "engine.one_shot" && row["detail"]["purpose"] == "branch_name")
        .expect("the spending call is audited");
    assert_eq!(row["target"], ENGINE);
    assert_eq!(row["detail"]["model"], "fake-small");
}

#[tokio::test]
async fn create_thread_custom_naming_uses_the_chosen_text_model() {
    let dir = TempDir::new();
    let (record, options) = one_shot_options(&dir, "release/rewrite-login");
    let (service, project, repo) = project(&dir, options).await;
    let args_path = record.with_extension("args");
    set_preferences(
        &service,
        json!({
            "branch_naming_mode": "custom",
            "branch_name_instructions": "Use release/ and the issue number 42.",
            "text_generation_models": { "codex": "fake-big", "claude": "fable" },
        }),
    )
    .await;

    let (status, thread) =
        new_worktree_thread(&service, &project, "login-timeout", "Add the login timeout").await;
    assert_eq!(status, 201, "{thread}");
    assert_eq!(thread["worktree"]["branch"], "release/rewrite-login");
    assert!(branch_exists(&repo, "release/rewrite-login"));
    let args = std::fs::read_to_string(&args_path).unwrap();
    assert!(args.contains("fake-big"), "the chosen text model: {args}");
    assert!(!args.contains("fake-small"), "{args}");
    assert!(!args.contains("fable"), "{args}");

    let audit = service.json("/api/audit?limit=100").await;
    let row = audit
        .as_array()
        .unwrap()
        .iter()
        .find(|row| {
            row["action"] == "engine.one_shot"
                && row["detail"]["purpose"] == "branch_name"
                && row["detail"]["project_id"] == project
        })
        .expect("the global-chosen call is audited");
    assert_eq!(row["target"], ENGINE);
    assert_eq!(row["detail"]["model"], "fake-big");

    // Project-scoped text_generation_models overrides the global entry for that engine.
    set_preferences(
        &service,
        json!({ "text_generation_models": { "codex": "fake-small", "claude": "fable" } }),
    )
    .await;
    let repo_two = dir.path().join("project-two");
    init_repo(&repo_two);
    let project_two = service.project(&repo_two, true).await;
    let (status, body) = put(
        &service,
        &format!("/api/projects/{project_two}/preferences"),
        json!({ "values": { "text_generation_models": { "codex": "fake-big" } } }),
    )
    .await;
    assert_eq!(status, 200, "{body}");

    std::fs::remove_file(&record).unwrap();
    std::fs::remove_file(&args_path).unwrap();
    let (status, thread_two) = new_worktree_thread(
        &service,
        &project_two,
        "login-timeout-two",
        "Add the login timeout",
    )
    .await;
    assert_eq!(status, 201, "{thread_two}");
    assert_eq!(thread_two["worktree"]["branch"], "release/rewrite-login");
    assert!(branch_exists(&repo_two, "release/rewrite-login"));
    let args = std::fs::read_to_string(&args_path).unwrap();
    assert!(
        args.contains("fake-big"),
        "project override chooses fake-big over global fake-small: {args}"
    );
    assert!(!args.contains("fake-small"), "{args}");

    let audit = service.json("/api/audit?limit=100").await;
    let row = audit
        .as_array()
        .unwrap()
        .iter()
        .find(|row| {
            row["action"] == "engine.one_shot"
                && row["detail"]["purpose"] == "branch_name"
                && row["detail"]["project_id"] == project_two
        })
        .expect("the project-chosen call is audited");
    assert_eq!(row["target"], ENGINE);
    assert_eq!(row["detail"]["model"], "fake-big");
}

#[tokio::test]
async fn create_thread_custom_naming_skips_an_engine_that_cannot_one_shot() {
    let dir = TempDir::new();
    let (record, options) = one_shot_options(&dir, "release/should-not-be-used");
    let (service, project, _repo) = project(&dir, options).await;
    // A terminal engine has no one-shot or writing path: the driver says so before any model
    // lookup or usage audit. (ACP engines, custom ones included, now answer one-shot prompts.)
    let (status, body) = service
        .send(
            "/api/engines/custom",
            json!({
                "id": "askless",
                "name": "Askless",
                "tier": "terminal",
                "target": FAKE,
                "args": [],
            }),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    set_preferences(
        &service,
        json!({
            "branch_naming_mode": "custom",
            "branch_name_instructions": "Use release/.",
        }),
    )
    .await;

    let (status, thread) = service
        .send(
            "/api/threads",
            json!({
                "project_id": project,
                "engine": "askless",
                "model": null,
                "title": null,
                "branch_name_seed": "Add the login timeout",
                "worktree": "login-timeout",
                "skill_profile": null,
            }),
        )
        .await;
    assert_eq!(status, 201, "{thread}");
    assert_eq!(
        thread["worktree"]["branch"], "login-timeout",
        "the purpose is the complete name when the engine cannot answer"
    );
    assert!(
        !record.exists(),
        "an engine without one_shot is never asked"
    );
    let audit = service.json("/api/audit?limit=100").await;
    assert!(
        !audit.as_array().unwrap().iter().any(|row| {
            row["action"] == "engine.one_shot" && row["detail"]["purpose"] == "branch_name"
        }),
        "no usage is audited for a call that never happens: {audit}"
    );
}

#[tokio::test]
async fn create_thread_a_seeded_title_still_generates_its_own_title() {
    let dir = TempDir::new();
    let (record, options) = one_shot_options(&dir, "release/should-not-be-used");
    let (service, project, _repo) = project(&dir, options).await;
    set_preferences(&service, json!({ "branch_naming_mode": "semantic" })).await;

    let (status, thread) =
        new_worktree_thread(&service, &project, "seed-titled", "Add the login timeout").await;
    assert_eq!(status, 201, "{thread}");
    assert_eq!(thread["title"], "New thread");
    assert_eq!(
        thread["worktree"]["branch"], "feat/add-the-login-timeout",
        "the seed names the branch"
    );
    let id = thread["id"].as_str().unwrap();
    assert!(
        !record.exists(),
        "semantic naming asks no engine at creation"
    );

    // The first message titles the thread, as it does for a thread created without a seed.
    service.admit(id, "please fix the login bug").await;
    service.finished(id).await;
    wait_for_title(&service, id, "A fresh title").await;
    let prompt = std::fs::read_to_string(&record).expect("the title call is recorded");
    assert!(
        prompt.contains("please fix the login bug"),
        "the title prompt reads the first message: {prompt}"
    );
    let audit = service.json("/api/audit?limit=100").await;
    assert!(
        audit.as_array().unwrap().iter().any(|row| {
            row["action"] == "engine.one_shot" && row["detail"]["purpose"] == "title"
        }),
        "the title one-shot is audited"
    );
}

#[tokio::test]
async fn create_thread_static_and_semantic_naming_never_ask_the_engine() {
    let dir = TempDir::new();
    let (record, options) = one_shot_options(&dir, "release/should-not-be-used");
    let (service, project, _repo) = project(&dir, options).await;

    set_preferences(
        &service,
        json!({
            "branch_naming_mode": "static",
            "branch_name_prefix": "team",
            "branch_name_instructions": "Use release/.",
        }),
    )
    .await;
    let (status, thread) =
        new_worktree_thread(&service, &project, "static-one", "Static proof").await;
    assert_eq!(status, 201, "{thread}");
    assert_eq!(thread["title"], "New thread");
    assert_eq!(thread["worktree"]["branch"], "team/static-one");
    assert!(!record.exists(), "static naming spends no engine call");

    set_preferences(
        &service,
        json!({ "branch_naming_mode": "semantic", "branch_name_prefix": "feat" }),
    )
    .await;
    let (status, thread) =
        new_worktree_thread(&service, &project, "semantic-one", "Add the login timeout").await;
    assert_eq!(status, 201, "{thread}");
    assert_eq!(thread["title"], "New thread");
    assert_eq!(thread["worktree"]["branch"], "feat/add-the-login-timeout");
    assert!(!record.exists(), "semantic naming spends no engine call");
}

#[tokio::test]
async fn create_thread_custom_naming_without_instructions_asks_no_engine() {
    let dir = TempDir::new();
    let (record, options) = one_shot_options(&dir, "release/should-not-be-used");
    let (service, project, _repo) = project(&dir, options).await;
    set_preferences(
        &service,
        json!({ "branch_naming_mode": "custom", "branch_name_instructions": "" }),
    )
    .await;

    let (status, thread) =
        new_worktree_thread(&service, &project, "plain-custom", "Add the login timeout").await;
    assert_eq!(status, 201, "{thread}");
    assert_eq!(thread["worktree"]["branch"], "plain-custom");
    assert!(!record.exists(), "nothing to follow, so nothing is asked");
}

#[tokio::test]
async fn create_thread_on_a_reused_worktree_asks_no_engine() {
    let dir = TempDir::new();
    let (record, options) = one_shot_options(&dir, "release/rewrite-login");
    let (service, project, _repo) = project(&dir, options).await;
    set_preferences(
        &service,
        json!({
            "branch_naming_mode": "custom",
            "branch_name_instructions": "Use release/.",
        }),
    )
    .await;

    let (status, first) =
        new_worktree_thread(&service, &project, "reused-one", "Rewrite the login").await;
    assert_eq!(status, 201, "{first}");
    assert_eq!(first["worktree"]["branch"], "release/rewrite-login");
    assert!(record.exists());
    std::fs::remove_file(&record).unwrap();

    // The same purpose names the worktree already there, whose branch is kept.
    let (status, second) =
        new_worktree_thread(&service, &project, "reused-one", "Rewrite the login again").await;
    assert_eq!(status, 201, "{second}");
    assert_eq!(second["worktree"]["branch"], "release/rewrite-login");
    assert!(
        !record.exists(),
        "a reused worktree keeps its name without a model call"
    );
}

#[tokio::test]
async fn create_thread_two_custom_names_for_one_branch_keep_the_purpose() {
    let dir = TempDir::new();
    let (record, options) = one_shot_options(&dir, "release/rewrite-login");
    let (service, project, repo) = project(&dir, options).await;
    set_preferences(
        &service,
        json!({
            "branch_naming_mode": "custom",
            "branch_name_instructions": "Use release/ and the issue number 42.",
        }),
    )
    .await;

    let (status, first) =
        new_worktree_thread(&service, &project, "login-one", "Rewrite the login").await;
    assert_eq!(status, 201, "{first}");
    assert_eq!(first["worktree"]["branch"], "release/rewrite-login");

    // The engine writes the same complete name again, which Git would refuse: it is
    // unusable, so the second worktree keeps its purpose as the complete name.
    let (status, second) =
        new_worktree_thread(&service, &project, "login-two", "Rewrite the login").await;
    assert_eq!(status, 201, "{second}");
    assert_eq!(second["worktree"]["branch"], "login-two");
    assert!(branch_exists(&repo, "release/rewrite-login"));
    assert!(branch_exists(&repo, "login-two"));
    assert!(
        record.exists(),
        "the second call was still asked before its name was found taken"
    );
}

#[tokio::test]
async fn create_thread_custom_naming_falls_back_when_the_reply_is_not_a_ref() {
    let dir = TempDir::new();
    let (record, options) = one_shot_options(&dir, "HEAD");
    let (service, project, _repo) = project(&dir, options).await;
    set_preferences(
        &service,
        json!({
            "branch_naming_mode": "custom",
            "branch_name_instructions": "Use release/.",
        }),
    )
    .await;

    let (status, thread) =
        new_worktree_thread(&service, &project, "login-timeout", "Add the login timeout").await;
    assert_eq!(status, 201, "{thread}");
    assert_eq!(
        thread["worktree"]["branch"], "login-timeout",
        "HEAD is reserved, so the purpose stays the complete name"
    );
    assert!(record.exists(), "the engine was asked before the fallback");
}

#[tokio::test]
async fn create_thread_an_invalid_purpose_spends_no_engine_call() {
    let dir = TempDir::new();
    let (record, options) = one_shot_options(&dir, "release/rewrite-login");
    let (service, project, _repo) = project(&dir, options).await;
    set_preferences(
        &service,
        json!({
            "branch_naming_mode": "custom",
            "branch_name_instructions": "Use release/.",
        }),
    )
    .await;

    let (status, body) =
        new_worktree_thread(&service, &project, "Bad Purpose", "Rewrite the login").await;
    assert_eq!(status, 400, "{body}");
    assert!(!record.exists(), "the purpose is refused before any call");
}
