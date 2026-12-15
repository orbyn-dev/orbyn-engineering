//! MCP tests for `orbyn_issue_create` auto-linking and `orbyn_issue_watch` / `orbyn_issue_unwatch` (#3259).

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use orbyn_contracts::{
    ConnectTracker, IssueActor, IssueDetail, IssueState, IssueStateCategory, IssueSummary,
    PermissionMode, TrackerKind,
};
use serde_json::{Value, json};

use crate::Core;
use crate::app::CoreConfig;
use crate::credentials::{Credentials, MemoryBackend};
use crate::error::Result;
use crate::governance::approvals::RunScope;
use crate::issues::{IssueQuery, IssueSource, NewIssue, ScopeList};
use crate::store::{NewProject, NewThread};
use crate::testing::TempDir;
use crate::tools::mcp::McpBinding;
use crate::tools::mcp::tools::{has_effect, is_tool};

struct WritableStubSource {
    created: Mutex<Vec<IssueDetail>>,
}

impl WritableStubSource {
    fn new() -> Self {
        Self {
            created: Mutex::new(vec![issue_detail("1", "Existing issue")]),
        }
    }
}

fn issue_detail(key: &str, title: &str) -> IssueDetail {
    IssueDetail {
        summary: IssueSummary {
            tracker: TrackerKind::Gitlab,
            scope: "acme/app".into(),
            key: key.into(),
            display_key: format!("#{key}"),
            title: title.into(),
            url: format!("https://gitlab.example.test/acme/app/-/issues/{key}"),
            author: Some(IssueActor {
                login: "alice".into(),
            }),
            state: IssueState {
                category: IssueStateCategory::Open,
                name: "Open".into(),
                close_reason: None,
            },
            created_at: "2026-11-01T00:00:00Z".into(),
            updated_at: "2026-11-01T00:00:00Z".into(),
            closed_at: None,
            assignees: Vec::new(),
            labels: Vec::new(),
            comment_count: 0,
        },
        body: "Body".into(),
        comments: Vec::new(),
        activity: Vec::new(),
        linked_pull_requests: Vec::new(),
        linked_threads: Vec::new(),
        reactions: None,
        states: None,
    }
}

#[async_trait]
impl IssueSource for WritableStubSource {
    async fn list(&self, _scope: &str, _query: &IssueQuery) -> Result<ScopeList> {
        Ok(ScopeList {
            issues: self
                .created
                .lock()
                .unwrap()
                .iter()
                .map(|d| d.summary.clone())
                .collect(),
            counts: None,
            next: None,
        })
    }

    async fn get(&self, _scope: &str, key: &str) -> Result<IssueDetail> {
        self.created
            .lock()
            .unwrap()
            .iter()
            .find(|d| d.summary.key == key)
            .cloned()
            .ok_or_else(|| crate::error::CoreError::NotFound("issue".into()))
    }

    fn can_write(&self) -> bool {
        true
    }

    async fn create(&self, _scope: &str, new: &NewIssue<'_>) -> Result<IssueDetail> {
        let mut guard = self.created.lock().unwrap();
        let next_key = (guard.len() + 1).to_string();
        let detail = issue_detail(&next_key, new.title);
        guard.push(detail.clone());
        Ok(detail)
    }
}

async fn setup() -> (TempDir, Arc<Core>, String, String) {
    let dir = TempDir::new();
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    for args in [
        &["init", "-q", "-b", "main"][..],
        &[
            "remote",
            "add",
            "origin",
            "https://gitlab.example.test/acme/app.git",
        ][..],
    ] {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(&repo)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.issues = true;
    config.engines.lookup_latest = false;
    let core = Arc::new(Core::open(config).unwrap());
    core.mcp.bind_host(&core);
    core.issues
        .set_credentials(Credentials::new(Arc::new(MemoryBackend::default()), "test"));
    core.issues
        .set_source(TrackerKind::Gitlab, Arc::new(WritableStubSource::new()));
    core.connect_issue_tracker(
        TrackerKind::Gitlab,
        ConnectTracker {
            host: Some("https://gitlab.example.test".into()),
            scope: Some("acme/app".into()),
            token: Some("glpat-test-token".into()),
        },
    )
    .await
    .unwrap();
    let repo_path = repo.to_string_lossy().into_owned();
    let project = core
        .store
        .add_project(NewProject {
            path: &repo_path,
            name: "demo",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "test").unwrap();
    core.store
        .set_project_issue_tracker(&project.id, "gitlab", "acme/app", "2026-11-01T00:00:00Z")
        .unwrap();
    let thread = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "MCP issue watch".into(),
            engine: "claude".into(),
            model: None,
            cwd: repo_path,
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let token = core
        .mcp
        .register(McpBinding {
            scope: RunScope {
                run_id: "run-1".into(),
                thread_id: thread.id.clone(),
                project_id: project.id,
                engine: "claude".into(),
                family: "claude".into(),
                write_scope: None,
                mode: PermissionMode::FullAccess,
            },
            permission_prompt: false,
            skills: Vec::new(),
        })
        .unwrap();
    (dir, core, token, thread.id)
}

async fn call_json(core: &Core, token: &str, name: &str, args: Value) -> (Value, bool) {
    let message = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": name, "arguments": args }
    });
    let reply = core.mcp.handle(token, &message).await.unwrap().unwrap();
    let text = reply["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("{name} did not answer: {reply}"));
    let parsed = serde_json::from_str(text).expect("tool returned json");
    (
        parsed,
        reply["result"]["isError"] == json!(true) || reply.get("error").is_some(),
    )
}

#[tokio::test]
async fn issue_create_auto_links_and_watch_unwatch_dispatch_works() {
    assert!(is_tool("orbyn_issue_watch"));
    assert!(has_effect("orbyn_issue_watch"));
    assert!(is_tool("orbyn_issue_unwatch"));
    assert!(has_effect("orbyn_issue_unwatch"));

    let (_dir, core, token, thread_id) = setup().await;

    // Creating an issue automatically links it to the calling thread.
    let (created, err) = call_json(
        &core,
        &token,
        "orbyn_issue_create",
        json!({ "title": "Auto linked issue" }),
    )
    .await;
    assert!(!err, "{created}");
    assert_eq!(created["key"], "2");

    let links = core.issue_links().unwrap();
    let thread_links = links.get(&thread_id).expect("thread has linked issue");
    assert_eq!(thread_links.len(), 1);
    assert_eq!(thread_links[0].key, "2");

    // Watch the created issue via MCP tool.
    let (watched, err) = call_json(&core, &token, "orbyn_issue_watch", json!({ "key": "2" })).await;
    assert!(!err, "{watched}");
    assert_eq!(watched["key"], "2");
    assert_eq!(watched["thread_id"], thread_id);
    assert_eq!(core.thread_issue_watches(&thread_id).unwrap().len(), 1);

    // Unwatch via MCP tool.
    let (unwatched, err) =
        call_json(&core, &token, "orbyn_issue_unwatch", json!({ "key": "2" })).await;
    assert!(!err, "{unwatched}");
    assert_eq!(unwatched["unwatched"], true);
    assert!(core.thread_issue_watches(&thread_id).unwrap().is_empty());
}
