//! `McpService::scope` tests (H27): a raw per-run token answers for the run,
//! thread, project and engine it is bound to, and for nothing after a rebind or
//! a revoke. The token itself is never returned.

use std::sync::Arc;

use orbyn_contracts::PermissionMode;

use super::McpBinding;
use crate::app::Core;
use crate::governance::approvals::RunScope;
use crate::testing::TempDir;

fn world() -> (TempDir, Arc<Core>) {
    let dir = TempDir::new();
    let mut config = crate::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = dir.path().join("no-claude").to_string_lossy().into_owned();
    config.engines.codex_program = dir.path().join("no-codex").to_string_lossy().into_owned();
    config.engines.known_engine_ids = Some(Vec::new());
    let core = Arc::new(Core::open(config).expect("the test core opens"));
    (dir, core)
}

fn binding(run: &str) -> McpBinding {
    McpBinding {
        scope: RunScope {
            run_id: run.into(),
            thread_id: "thread-1".into(),
            project_id: "project-1".into(),
            engine: "alpha".into(),
            family: "alpha".into(),
            write_scope: None,
            mode: PermissionMode::Supervised,
        },
        permission_prompt: false,
        skills: Vec::new(),
    }
}

#[tokio::test]
async fn a_token_scope_names_its_run_thread_project_and_engine() {
    let (_dir, core) = world();
    let token = core
        .mcp
        .register(binding("run-1"))
        .expect("the token is minted");
    let scope = core.mcp.scope(&token).expect("the token is live");
    assert_eq!(scope.run_id, "run-1");
    assert_eq!(scope.thread_id, "thread-1");
    assert_eq!(scope.project_id, "project-1");
    assert_eq!(scope.engine, "alpha");
}

#[tokio::test]
async fn a_rebound_or_revoked_token_does_not_answer_for_its_old_scope() {
    let (_dir, core) = world();
    let token = core
        .mcp
        .register(binding("run-1"))
        .expect("the token is minted");
    let mut next = binding("run-next");
    next.scope.thread_id = "thread-2".into();
    next.scope.project_id = "project-2".into();
    next.scope.mode = PermissionMode::Auto;
    assert!(core.mcp.rebind(&token, next));
    let scope = core.mcp.scope(&token).expect("rebinding keeps the token");
    assert_eq!(scope.run_id, "run-next");
    assert_eq!(scope.thread_id, "thread-2");
    assert_eq!(scope.project_id, "project-2");
    core.mcp.revoke(&token);
    assert!(core.mcp.scope(&token).is_none());
    assert!(!core.mcp.is_valid(&token));
    assert!(core.mcp.scope("unknown-token").is_none());
}
