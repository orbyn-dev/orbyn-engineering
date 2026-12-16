//! The personal library: the rules of a save, the keychain boundary, injection-safe rendering, the grants a run needs, the masking of a
//! run's output and the reading of committed `.orbyn/` files. A memory keychain stands in for the real one in every test.

use std::collections::BTreeMap;
use std::sync::Arc;

use orbyn_contracts::{
    ApplyEnvSet, CopySuggestion, EnvSetDraft, LibraryKind, Param, ParamKind, ProfileGrant,
    PromptDraft, RenderValues, RunWorkflow, UpdateEnvSet, UpdateWorkflow, WorkflowDraft,
};
use serde_json::{Value, json};

use super::*;
use crate::app::CoreConfig;
use crate::credentials::{ENV_DEV_SERVICE, EnvSets, Failure, MemoryBackend};
use crate::library::params::{Shell, quote};
use crate::redaction::LiteralMasker;
use crate::store::{NewProject, NewThread};
use crate::testing::TempDir;

const SECRET: &str = "s3cr3t-Value/with+odd=chars-7731";

struct Fixture {
    core: Core,
    memory: Arc<MemoryBackend>,
    thread: String,
    project: String,
    dir: TempDir,
}

fn fixture() -> Fixture {
    let dir = TempDir::new();
    let mut core = Core::open(CoreConfig::new(
        dir.path().join("data"),
        "http://127.0.0.1:1".into(),
    ))
    .unwrap();
    let memory = Arc::new(MemoryBackend::default());
    core.env_sets = EnvSets::new(memory.clone(), ENV_DEV_SERVICE);
    let work = dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let project = core
        .store
        .add_project(NewProject {
            path: &work.to_string_lossy(),
            name: "p",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "user").unwrap();
    let thread = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "t".into(),
            engine: "claude".into(),
            model: None,
            cwd: work.to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    Fixture {
        dir,
        core,
        memory,
        thread: thread.id,
        project: project.id,
    }
}

#[cfg(unix)]
async fn finished_output(f: &Fixture, terminal: &str) -> String {
    let session = f.core.terminals.named(&f.thread, terminal).unwrap();
    let mut state = session.output_state();
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while *state.borrow() == crate::host::terminal::PtyOutputState::Reading {
            state.changed().await.unwrap();
        }
    })
    .await
    .unwrap();
    String::from_utf8_lossy(&session.scrollback()).into_owned()
}

async fn close_environment_shell(f: &Fixture, id: &str) {
    // Keep the session alive while the shell exits so the reader can drain
    // ConPTY output before the fixture drops its last terminal handle.
    let session = f.core.terminals.named(&f.thread, id).unwrap();
    let mut exit = session.exited();
    f.core.terminals.close_one(&f.thread, id).unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while exit.borrow().is_none() {
            exit.changed().await.unwrap();
        }
    })
    .await
    .expect("the environment shell should exit before service teardown");
}

fn code(error: &CoreError) -> (u16, &'static str) {
    (error.status(), error.code())
}

fn param(name: &str, kind: ParamKind) -> Param {
    Param {
        name: name.into(),
        label: name.into(),
        kind,
        default: None,
        required: false,
        choices: None,
    }
}

fn wf(name: &str, command: &str, params: Vec<Param>, sets: Vec<String>) -> WorkflowDraft {
    WorkflowDraft {
        name: name.into(),
        description: String::new(),
        command: command.into(),
        params,
        env_set_ids: sets,
    }
}

fn values(pairs: &[(&str, &str)]) -> RenderValues {
    RenderValues {
        values: pairs
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect(),
    }
}

fn audit(core: &Core, action: &str) -> Vec<orbyn_contracts::AuditEvent> {
    core.store
        .list_audit(None, 500)
        .unwrap()
        .into_iter()
        .filter(|row| row.action == action)
        .collect()
}

fn env_set_with_value(f: &Fixture, name: &str, key: &str) -> EnvSet {
    let set = f
        .core
        .create_env_set(&EnvSetDraft {
            name: name.into(),
            description: String::new(),
            keys: vec![key.into()],
        })
        .unwrap();
    f.core.set_env_key(&set.id, key, SECRET).unwrap();
    set
}

/// The stored presence of each key of a set, in order.
fn stored_flags(f: &Fixture, set_id: &str) -> Vec<Option<bool>> {
    let reader = f.core.store.reader_for_test();
    let mut statement = reader
        .prepare("SELECT is_set FROM library_env_keys WHERE set_id = ?1 ORDER BY rowid")
        .unwrap();
    statement
        .query_map([set_id], |row| row.get::<_, Option<bool>>(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// Leaves the keys as migration 72 found them: present unknown.
fn forget_flags(f: &Fixture, set_id: &str) {
    f.core
        .store
        .writer_for_test()
        .execute(
            "UPDATE library_env_keys SET is_set = NULL WHERE set_id = ?1",
            [set_id],
        )
        .unwrap();
}

fn run_body(thread: &str, ack: Vec<ProfileGrant>) -> RunWorkflow {
    RunWorkflow {
        values: BTreeMap::new(),
        thread_id: Some(thread.into()),
        project_id: None,
        ack_grants: ack,
        env_set_ids: None,
    }
}

mod keychain_and_render;
mod runs_and_files;
