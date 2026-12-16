use std::path::PathBuf;
use std::sync::Arc;

use orbyn_contracts::{
    AgUiEvent, PermissionMode, Run, SkillDelivery, SkillProfile, Thread, WorkspaceSetup,
};
use serde_json::{Value, json};

use crate::app::{Core, CoreConfig};
use crate::crew::fixtures;
use crate::governance::approvals::RunScope;
use crate::store::NewThread;
use crate::testing::{TempDir, library};
use crate::tools::mcp::McpBinding;

struct Fixture {
    core: Arc<Core>,
    project_id: String,
    project_path: PathBuf,
    #[allow(dead_code)]
    lib_root: PathBuf,
    #[allow(dead_code)]
    dir: TempDir,
}

async fn fixture() -> Fixture {
    let dir = TempDir::new();
    let lib_root = library(&dir.path().join("library"));
    let mut config = CoreConfig::new(dir.path().to_owned(), "http://127.0.0.1:1".into());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    let core = Arc::new(Core::open(config).unwrap());
    core.mcp.bind_host(&core);
    core.workspace
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: Some(lib_root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    let project_path = dir.path().join("project");
    std::fs::create_dir_all(&project_path).unwrap();
    let project = fixtures::project(
        &core,
        project_path.to_str().unwrap(),
        "Skills Selection Project",
        false,
    );
    core.store.trust_project(&project.id, "test").unwrap();
    Fixture {
        core,
        project_id: project.id,
        project_path,
        lib_root,
        dir,
    }
}

async fn thread_and_run(f: &Fixture, profile: Option<&str>) -> (Thread, Run) {
    let thread = f
        .core
        .store
        .create_thread(NewThread {
            project_id: f.project_id.clone(),
            title: "Skills selection".into(),
            engine: "codex".into(),
            model: None,
            cwd: f.project_path.to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: profile.map(str::to_owned),
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let run = fixtures::admit_run(&f.core, &thread.id, "Check skills", "person");
    (thread, run)
}

fn allowed_for(f: &Fixture, profile: Option<&str>) -> Vec<String> {
    let route = f
        .core
        .skills
        .route(&[SkillDelivery::McpSkillServer], profile)
        .unwrap();
    f.core.skills.tool_selection(&route).unwrap()
}

fn register(f: &Fixture, run: &Run, thread: &Thread, allowed: Vec<String>) -> String {
    f.core
        .mcp
        .register(McpBinding {
            scope: RunScope {
                run_id: run.id.clone(),
                thread_id: thread.id.clone(),
                project_id: f.project_id.clone(),
                engine: "codex".into(),
                family: "codex".into(),
                write_scope: None,
                mode: PermissionMode::Supervised,
            },
            permission_prompt: false,
            skills: allowed,
        })
        .unwrap()
}

async fn load(core: &Core, token: &str, name: &str, purpose: Option<&str>) -> (String, bool) {
    let mut arguments = json!({ "name": name });
    if let Some(purpose) = purpose {
        arguments["purpose"] = json!(purpose);
    }
    let call = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "skill_load", "arguments": arguments }
    });
    let reply = core.mcp.handle(token, &call).await.unwrap().unwrap();
    let text = reply["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    (text, reply["result"]["isError"].as_bool().unwrap_or(false))
}

async fn search(core: &Core, token: &str, arguments: Value) -> Value {
    let call = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "skill_search", "arguments": arguments }
    });
    let reply = core.mcp.handle(token, &call).await.unwrap().unwrap();
    let text = reply["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    serde_json::from_str(text).unwrap_or_else(|_| json!({ "error": text }))
}

fn custom_events(core: &Core, thread_id: &str, name: &str) -> Vec<Value> {
    core.store
        .events_after(thread_id, 0, 500)
        .unwrap()
        .into_iter()
        .filter_map(|record| match record.event {
            AgUiEvent::Custom {
                name: event_name,
                value,
            } if event_name == name => Some(value),
            _ => None,
        })
        .collect()
}

fn add_device_skill(core: &Core, name: &str, body: &str) {
    let folder = core.config.data_dir.join("skills-local").join(name);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("SKILL.md"), body).unwrap();
}

fn basis(event: &Value) -> &str {
    event["selection_basis"].as_str().unwrap_or_default()
}

#[tokio::test]
async fn selection_bases_cover_explicit_default_device_and_optional_discovery() {
    let f = fixture().await;

    // Default allowance, loaded directly: default_allowed and no purpose.
    let (thread, run) = thread_and_run(&f, None).await;
    let token = register(&f, &run, &thread, allowed_for(&f, None));
    let (text, failed) = load(&f.core, &token, "how", None).await;
    assert!(!failed, "{text}");
    let loaded = custom_events(&f.core, &thread.id, "skill.loaded");
    assert_eq!(loaded.len(), 1);
    assert_eq!(basis(&loaded[0]), "default_allowed");
    assert!(loaded[0].get("purpose").is_none(), "{}", loaded[0]);

    // Explicit profile: all resolved names are explicit_profile, even without require_all.
    f.core
        .store
        .save_profile(&SkillProfile {
            id: "limited".into(),
            name: "Limited".into(),
            skills: vec!["how".into()],
        })
        .unwrap();
    let (thread, run) = thread_and_run(&f, Some("limited")).await;
    let allowed = allowed_for(&f, Some("limited"));
    let token = register(&f, &run, &thread, allowed);
    let (text, failed) = load(
        &f.core,
        &token,
        "how",
        Some("required by the chosen profile"),
    )
    .await;
    assert!(!failed, "{text}");
    let loaded = custom_events(&f.core, &thread.id, "skill.loaded");
    assert_eq!(basis(&loaded[0]), "explicit_profile");
    assert_eq!(loaded[0]["purpose"], "required by the chosen profile");

    // Approved device-local skill on the default profile.
    add_device_skill(
        &f.core,
        "device-helper",
        "---\nname: device-helper\ndescription: \"Device helper\"\n---\n\n# device helper\n",
    );
    let (thread, run) = thread_and_run(&f, None).await;
    let allowed = allowed_for(&f, None);
    assert!(
        allowed.iter().any(|name| name == "device-helper"),
        "{allowed:?}"
    );
    let token = register(&f, &run, &thread, allowed);
    let (text, failed) = load(&f.core, &token, "device-helper", None).await;
    assert!(!failed, "{text}");
    let loaded = custom_events(&f.core, &thread.id, "skill.loaded");
    assert_eq!(basis(&loaded[0]), "device_approved");
    assert_eq!(loaded[0]["source"], "device");

    // Optional discovery: a search marks the attempt, and its purpose carries to the load;
    // a load purpose overrides it.
    let (thread, run) = thread_and_run(&f, None).await;
    let token = register(&f, &run, &thread, allowed_for(&f, None));
    let found = search(
        &f.core,
        &token,
        json!({"query": "trace", "purpose": "find the tracing skill"}),
    )
    .await;
    assert_eq!(found["total"].as_u64(), Some(1), "{found}");
    let (text, failed) = load(&f.core, &token, "how", None).await;
    assert!(!failed, "{text}");
    let (text, failed) = load(&f.core, &token, "how", Some("confirm the trace")).await;
    assert!(!failed, "{text}");
    let loaded = custom_events(&f.core, &thread.id, "skill.loaded");
    assert_eq!(loaded.len(), 2);
    assert_eq!(basis(&loaded[0]), "optional_discovery");
    assert_eq!(loaded[0]["purpose"], "find the tracing skill");
    assert_eq!(basis(&loaded[1]), "optional_discovery");
    assert_eq!(loaded[1]["purpose"], "confirm the trace");
}

#[tokio::test]
async fn purpose_is_bounded_redacted_and_never_prompt_or_body_text() {
    let f = fixture().await;
    let (thread, run) = thread_and_run(&f, None).await;
    let token = register(&f, &run, &thread, allowed_for(&f, None));
    let secret = format!("sk-{}", "A".repeat(24));
    let long = format!(
        "  Review\nthe   flow with {secret} and {}  ",
        "word ".repeat(60)
    );
    let (text, failed) = load(&f.core, &token, "how", Some(&long)).await;
    assert!(!failed, "{text}");
    let loaded = custom_events(&f.core, &thread.id, "skill.loaded");
    let receipt = &loaded[0];
    assert_eq!(basis(receipt), "optional_discovery");
    let purpose = receipt["purpose"].as_str().expect("purpose");
    assert!(
        purpose.chars().count() <= 160,
        "{} chars",
        purpose.chars().count()
    );
    assert!(purpose.starts_with("Review the flow with"), "{purpose}");
    assert!(purpose.contains("[redacted]"), "{purpose}");
    assert!(!purpose.contains(&secret), "secret leaked: {purpose}");
    assert!(!purpose.chars().any(char::is_control), "{purpose:?}");
    let event_text = receipt.to_string();
    for forbidden in [secret.as_str(), "Check skills", "Trace behavior", "# how"] {
        assert!(
            !event_text.contains(forbidden),
            "leaked {forbidden}: {event_text}"
        );
    }

    // A search purpose is redacted too and carried to the next load when it has none.
    let (thread_b, run_b) = thread_and_run(&f, None).await;
    let token_b = register(&f, &run_b, &thread_b, allowed_for(&f, None));
    let found = search(
        &f.core,
        &token_b,
        json!({"query": "trace", "purpose": format!("look up {secret}")}),
    )
    .await;
    assert!(found.get("error").is_none(), "{found}");
    let (text, failed) = load(&f.core, &token_b, "how", None).await;
    assert!(!failed, "{text}");
    let loaded = custom_events(&f.core, &thread_b.id, "skill.loaded");
    let purpose = loaded[0]["purpose"]
        .as_str()
        .expect("redacted search purpose");
    assert!(purpose.contains("[redacted]"), "{purpose}");
    assert!(!purpose.contains(&secret), "{purpose}");

    // A 200-character purpose is cut to 160; an empty/control-only purpose is omitted.
    let (thread_c, run_c) = thread_and_run(&f, None).await;
    let token_c = register(&f, &run_c, &thread_c, allowed_for(&f, None));
    let (text, failed) = load(&f.core, &token_c, "how", Some(&"x".repeat(200))).await;
    assert!(!failed, "{text}");
    let (text, failed) = load(&f.core, &token_c, "how", Some(" \n\t ")).await;
    assert!(!failed, "{text}");
    let loaded = custom_events(&f.core, &thread_c.id, "skill.loaded");
    assert_eq!(loaded[0]["purpose"].as_str().map(str::len), Some(160));
    assert!(loaded[1].get("purpose").is_none(), "{}", loaded[1]);
    assert_eq!(
        basis(&loaded[1]),
        "default_allowed",
        "an empty purpose is dropped"
    );
}
