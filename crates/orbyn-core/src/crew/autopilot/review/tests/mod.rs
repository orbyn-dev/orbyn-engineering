mod channel_bot_leases;
mod channel_bot_reads;
mod channel_bot_roles;
mod chief_of_staff_subagents;
mod chief_of_staff_writes;

use std::path::Path;
use std::sync::Arc;

use orbyn_contracts::{ActionKind, PermissionMode};
use serde_json::json;

use crate::CoreConfig;
use crate::app::Core;
use crate::governance::approvals::{ActionAsk, RunScope, WriteScope};
use crate::testing::TempDir;

pub(super) fn test_core(dir: &TempDir) -> Arc<Core> {
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = "orbyn-test-no-such-claude".into();
    config.engines.codex_program = "orbyn-test-no-such-codex".into();
    config.engines.known_engine_ids = Some(Vec::new());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    Arc::new(Core::open(config).unwrap())
}

pub(super) fn scope(
    thread_id: &str,
    project_id: &str,
    mode: PermissionMode,
    worktree: &Path,
) -> RunScope {
    RunScope {
        run_id: "run-1".into(),
        thread_id: thread_id.to_owned(),
        project_id: project_id.to_owned(),
        engine: "codex".into(),
        family: "codex".into(),
        write_scope: Some(WriteScope {
            checkout: worktree.to_path_buf(),
            engine_cwd: worktree.to_path_buf(),
            excluded: Vec::new(),
            data_dir: None,
        }),
        mode,
    }
}

pub(super) fn command_ask(cmd: &str) -> ActionAsk {
    ActionAsk {
        kind: ActionKind::Command,
        target: cmd.to_owned(),
        summary: format!("Run {cmd}"),
        detail: json!({ "command": cmd }),
        paths: Vec::new(),
    }
}
