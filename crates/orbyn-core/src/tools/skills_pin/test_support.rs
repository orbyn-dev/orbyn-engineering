use std::path::PathBuf;
use std::sync::Arc;

use orbyn_contracts::{AgUiEvent, PermissionMode, Run, SkillDelivery, Thread, WorkspaceSetup};
use serde_json::{Value, json};

use crate::app::{Core, CoreConfig};
use crate::crew::fixtures;
use crate::governance::approvals::RunScope;
use crate::store::NewThread;
use crate::testing::{TempDir, library};
use crate::tools::mcp::McpBinding;

pub(crate) struct Fixture {
    pub(crate) core: Arc<Core>,
    pub(crate) project_id: String,
    pub(crate) project_path: PathBuf,
    pub(crate) lib_root: PathBuf,
    // Owns the temp folder until the core above has closed.
    pub(crate) dir: TempDir,
}

pub(crate) async fn fixture_with(project_title: &str, clone_upstream: bool) -> Fixture {
    let dir = TempDir::new();
    let lib_root = library(&dir.path().join(if clone_upstream {
        "upstream"
    } else {
        "library"
    }));
    let mut config = CoreConfig::new(dir.path().to_owned(), "http://127.0.0.1:1".into());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    let core = Arc::new(Core::open(config).unwrap());
    core.mcp.bind_host(&core);
    let setup = if clone_upstream {
        WorkspaceSetup {
            url: Some(lib_root.to_string_lossy().into_owned()),
            adopt_path: None,
        }
    } else {
        WorkspaceSetup {
            url: None,
            adopt_path: Some(lib_root.to_string_lossy().into_owned()),
        }
    };
    core.workspace.setup(setup).await.unwrap();
    let project_path = dir.path().join("project");
    std::fs::create_dir_all(&project_path).unwrap();
    let project = fixtures::project(&core, project_path.to_str().unwrap(), project_title, false);
    core.store.trust_project(&project.id, "test").unwrap();
    Fixture {
        core,
        project_id: project.id,
        project_path,
        lib_root,
        dir,
    }
}

pub(crate) async fn thread_and_run(f: &Fixture, profile: Option<&str>) -> (Thread, Run) {
    let thread = f
        .core
        .store
        .create_thread(NewThread {
            project_id: f.project_id.clone(),
            title: "Skills".into(),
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

pub(crate) fn allowed_for(f: &Fixture, profile: Option<&str>) -> Vec<String> {
    let route = f
        .core
        .skills
        .route(&[SkillDelivery::McpSkillServer], profile)
        .unwrap();
    f.core.skills.tool_selection(&route).unwrap()
}

pub(crate) fn register(f: &Fixture, run: &Run, thread: &Thread, allowed: Vec<String>) -> String {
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

async fn call_skill_load(core: &Core, token: &str, arguments: Value) -> (String, bool) {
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

pub(crate) async fn load(
    core: &Core,
    token: &str,
    name: &str,
    file: Option<&str>,
) -> (String, bool) {
    let mut arguments = json!({ "name": name });
    if let Some(file) = file {
        arguments["file"] = json!(file);
    }
    call_skill_load(core, token, arguments).await
}

pub(crate) async fn load_with_purpose(
    core: &Core,
    token: &str,
    name: &str,
    purpose: Option<&str>,
) -> (String, bool) {
    let mut arguments = json!({ "name": name });
    if let Some(purpose) = purpose {
        arguments["purpose"] = json!(purpose);
    }
    call_skill_load(core, token, arguments).await
}

pub(crate) async fn search(core: &Core, token: &str, arguments: Value) -> Value {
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

pub(crate) fn custom_events(core: &Core, thread_id: &str, name: &str) -> Vec<Value> {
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

pub(crate) fn add_device_skill(core: &Core, name: &str, body: &str) {
    let folder = core.config.data_dir.join("skills-local").join(name);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("SKILL.md"), body).unwrap();
}
