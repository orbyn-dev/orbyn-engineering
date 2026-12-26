use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use orbyn_contracts::{
    ActionKind, AuditEvent, ConnectTracker, CreatePolicyRule, PermissionMode, PolicyEffect,
    PullCheck, TrackerKind,
};
use serde_json::{Value, json};

use crate::app::Core;
use crate::browser::preview::{
    DEFAULT_SCROLL, MAX_SCROLL, MAX_SELECTOR_CHARS, MAX_TYPE_CHARS, MAX_WAIT_TEXT_CHARS,
    PreviewAct, PreviewAction,
};
use crate::credentials::{Credentials, MemoryBackend};
use crate::devices::test_support::{Fake, fake_png};
use crate::error::CoreError;
use crate::governance::approvals::RunScope;
use crate::issues::StateFilter;
use crate::source_control::forge::with_crew_fixture;
use crate::store::{NewProject, NewThread};
use crate::testing::{TempDir, run_git};
use crate::tools::mcp::McpBinding;

use self::device_support::{
    argv_ends_with, device_calls, device_tool_names, device_tools, wait_for_pending_approval,
};
use self::forge_support::{
    CHECK_NAME, FAKE_TOKEN, FakeIssues, ForgeFixture, IssueWorld, OTHER_HEAD, PULL_HEAD,
    RecordedForgeCalls, a_pull, a_pull_detail, editable_issue_world, forge_runtime, issue_world,
    issue_world_at, merge_view, pull_world, recording_forge, run_with_fixture, strings,
};

use super::definitions::TOOLS;
use super::guide::{
    MAX_FILE_NOTE_CHARS, MAX_GUIDE_PATH_BYTES, MAX_GUIDE_STOPS, MAX_STOP_FILES, MAX_STOP_QUESTIONS,
    MAX_STOP_SUMMARY_CHARS, MAX_STOP_TITLE_CHARS, guide_head, guide_stops,
};
use super::preview::{page_act, wait_target};
use super::project::{MAX_PROJECT_ID_BYTES, MAX_PROJECT_PATH_BYTES, bounded_project_text};
use super::render::{
    DEFAULT_RENDER_HEIGHT, MAX_RENDER_HEIGHT, MIN_RENDER_HEIGHT, render_height, render_title,
};
use super::*;

/// Exercise scoped writes using only the identity resolved by the mock forge.
async fn github_pull_world() -> IssueWorld {
    let world = issue_world_at(false, "https://github.com/acme/app.git").await;
    let account = "test-reviewer";
    world
        .core
        .seed_forges_for_test(vec![orbyn_contracts::ForgeStatus {
            id: "github".into(),
            name: "GitHub".into(),
            program: Some("gh".into()),
            installed: true,
            version: None,
            signed_in: true,
            enabled: true,
            accounts: vec![account.into()],
            host_accounts: vec![orbyn_contracts::ForgeHostAccount {
                host: "github.com".into(),
                account: account.into(),
                active: true,
                available: true,
            }],
            viewer: Some(account.into()),
            problem: None,
        }]);
    world
}

/// The exact refusal a parser answers: `Invalid` with the sentence the tool shows its caller.
fn invalid<T>(result: crate::error::Result<T>) -> String {
    match result {
        Err(CoreError::Invalid(message)) => message,
        Ok(_) => panic!("expected a refusal"),
        Err(other) => panic!("expected Invalid, got {other:?}"),
    }
}

/// A real Core with one git project, the caller's MCP token, and the device service the test
/// asked for: the fake platform tools, or the same service with no platform tools at all.
struct DeviceWorld {
    core: Arc<Core>,
    token: String,
    thread: String,
    binding: McpBinding,
    fake: Fake,
    _dir: TempDir,
}

impl DeviceWorld {
    async fn new(devices: impl FnOnce(&Fake) -> crate::devices::Devices) -> Self {
        let dir = TempDir::new();
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        run_git(&repo, &["init", "-q", "-b", "main"]);
        let fake = Fake::new();
        let mut config =
            crate::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.claude_program = dir.path().join("no-claude").to_string_lossy().into_owned();
        config.engines.codex_program = dir.path().join("no-codex").to_string_lossy().into_owned();
        config.engines.known_engine_ids = Some(Vec::new());
        let mut core = Core::open(config).unwrap();
        core.devices = Arc::new(devices(&fake));
        let core = Arc::new(core);
        core.mcp.bind_host(&core);
        let path = repo.to_str().unwrap();
        let project = core
            .store
            .add_project(NewProject {
                path,
                name: "project",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "test").unwrap();
        let thread = core
            .store
            .create_thread(NewThread {
                project_id: project.id,
                title: "lead".into(),
                engine: "alpha".into(),
                model: None,
                cwd: path.to_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        // A device tool is only reachable inside a live run, and the gate asks a person for
        // an effect like any other, so the world has a live run from the start.
        let run = core
            .store
            .admit_run(crate::store::Admission {
                thread_id: &thread.id,
                prompt: "device tools",
                actor: "test",
            })
            .unwrap();
        core.store.mark_starting(&run.id).unwrap();
        core.store.mark_running(&run.id).unwrap();
        let binding = McpBinding {
            scope: RunScope {
                run_id: run.id.clone(),
                thread_id: thread.id.clone(),
                project_id: thread.project_id.clone(),
                engine: "alpha".into(),
                family: "alpha".into(),
                write_scope: None,
                mode: PermissionMode::FullAccess,
            },
            permission_prompt: false,
            skills: Vec::new(),
        };
        let token = core.mcp.register(binding.clone()).unwrap();
        Self {
            _dir: dir,
            core,
            token,
            thread: thread.id,
            binding,
            fake,
        }
    }

    fn audit(&self) -> Vec<AuditEvent> {
        self.core.store.list_audit(None, 100).unwrap()
    }

    /// The same world with a permission mode that asks the gate, so a test can answer it.
    fn in_mode(mut self, mode: PermissionMode) -> Self {
        self.binding.scope.mode = mode;
        self
    }
}

pub(in crate::tools::mcp::tools) trait McpTestWorld {
    fn core(&self) -> &Core;
    fn token(&self) -> &str;

    /// One request through the MCP transport, the way the shell sends it: the JSON-RPC
    /// envelope, the token's binding and the budget timer around the dispatch entry.
    async fn rpc(&self, method: &str, params: Value) -> Value {
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        // Keep the transport future off the test thread's stack across nested device calls.
        Box::pin(self.core().mcp.handle(self.token(), &message))
            .await
            .unwrap()
            .unwrap()
    }

    /// Calls the tool through that same transport, so a device tool test covers the chain a
    /// live engine does and not only the dispatch entry behind it (#1515).
    async fn call_text(&self, name: &str, args: Value) -> (String, bool) {
        let reply = self
            .rpc("tools/call", json!({ "name": name, "arguments": args }))
            .await;
        if let Some(text) = reply["result"]["content"][0]["text"].as_str() {
            return (text.to_owned(), reply["result"]["isError"] == json!(true));
        }
        // A name the tool table never held is the transport's own error, not a tool result.
        (
            reply["error"]["message"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            true,
        )
    }

    async fn call_json(&self, name: &str, args: Value) -> (Value, bool) {
        let (text, error) = self.call_text(name, args).await;
        let answer = serde_json::from_str(&text)
            .unwrap_or_else(|why| panic!("{name} answered text that is not JSON ({why}): {text}"));
        (answer, error)
    }

    async fn tool_names(&self) -> Vec<String> {
        self.rpc("tools/list", json!({})).await["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_owned())
            .collect()
    }
}

impl McpTestWorld for DeviceWorld {
    fn core(&self) -> &Core {
        &self.core
    }

    fn token(&self) -> &str {
        &self.token
    }
}

/// The one audit row that action wrote.
fn the_one<'a>(audit: &'a [AuditEvent], action: &str) -> &'a AuditEvent {
    let rows: Vec<&AuditEvent> = audit.iter().filter(|row| row.action == action).collect();
    assert_eq!(rows.len(), 1, "{action}: {rows:?}");
    rows[0]
}

/// The gate allowed exactly this tool once, as a tool action.
fn the_gate_allowed_once(audit: &[AuditEvent], tool: &str) {
    let row = the_one(audit, "action.allow");
    assert_eq!(row.target, tool);
    assert_eq!(row.detail["kind"], json!("tool"));
    assert!(
        audit.iter().all(|row| row.action != "action.deny"),
        "no denial"
    );
}

/// Makes the thread the worker of a stored Crew task.
fn make_crew_worker(core: &Core, thread: &str) {
    use orbyn_contracts as wire;
    let stamper = crate::crew::Stamper {
        crew_id: wire::CrewId::new("crew-1").unwrap(),
        engine: wire::CrewToken::new("alpha").unwrap(),
        member: wire::CrewMember::new("lead-01").unwrap(),
        now: wire::CrewTimestamp::new("2026-11-12T10:00:00Z").unwrap(),
    };
    let brief = stamper
        .brief(&json!({
            "kind": "implement",
            "outcome": "The device tools.",
            "inputs": [],
            "files": [{ "path": "src/**", "mode": "write" }],
            "allowed_effects": ["read_repo", "write_leased", "run_checks"],
            "stop_when": ["Done."],
            "budget": { "turns": 20, "minutes": 30 }
        }))
        .unwrap();
    let key = stamper
        .answer_key(
            &json!({
                "checks": [{ "id": "chk-run", "kind": "command",
                    "params": { "run": "echo ok" }, "proves": "It runs." }],
                "protected_paths": ["tests/**"]
            }),
            &brief.id,
        )
        .unwrap();
    let task = core
        .store
        .create_crew_task(&brief, &key, "run-device-tools")
        .unwrap();
    core.store
        .add_crew_run(&task.id, "lead-thread", "member-01")
        .unwrap();
    core.store
        .set_crew_worker(&task.id, thread, "/work", None)
        .unwrap();
}

mod device_actions;
mod device_actions_late;
mod device_core;
mod device_open;
mod device_support;
pub(super) mod forge_support;
mod issues;
mod pull_mutations;
mod pull_respond;
mod pulls;
mod validation;
