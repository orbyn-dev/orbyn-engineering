use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use orbyn_contracts::WorkspaceSetup;

use super::*;
use crate::CoreConfig;
use crate::testing::{TempDir, library, run_git};

/// An `Invalid` refusal and its exact sentence, which is what a caller sees for these name and slot rules.
fn refused_invalid<T: std::fmt::Debug>(result: crate::error::Result<T>, what: &str) -> String {
    match result {
        Err(CoreError::Invalid(message)) => message,
        other => panic!("{what}: expected an Invalid refusal, got {other:?}"),
    }
}

async fn core(dir: &TempDir) -> Core {
    let root = library(&dir.path().join("library"));
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    let core = Core::open(config).unwrap();
    core.workspace
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    core
}

fn commit_all(repo: &Path, message: &str) {
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-q", "-m", message]);
}

fn source_repo(path: &Path) -> PathBuf {
    std::fs::create_dir_all(path).unwrap();
    run_git(path, &["init", "-q", "-b", "main"]);
    run_git(path, &["config", "user.email", "t@example.com"]);
    run_git(path, &["config", "user.name", "T"]);
    // Background maintenance would change `.git` while a test snapshots it.
    run_git(path, &["config", "gc.auto", "0"]);
    run_git(path, &["config", "maintenance.auto", "false"]);
    std::fs::write(path.join("a.txt"), "one\n").unwrap();
    commit_all(path, "first");
    crate::util::canonicalize(path).unwrap()
}

/// Every file under a folder with its bytes, `.git` included.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(dir: &Path, into: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                walk(&path, into);
            } else if kind.is_file() && path.extension().is_none_or(|e| e != "lock") {
                into.insert(path.clone(), std::fs::read(&path).unwrap());
            }
        }
    }
    let mut files = BTreeMap::new();
    walk(root, &mut files);
    files
}

async fn thread_in(core: &Core, project: &Project) -> orbyn_contracts::Thread {
    core.store.trust_project(&project.id, "t").unwrap();
    core.store
        .create_thread(crate::store::NewThread {
            project_id: project.id.clone(),
            title: "work".into(),
            engine: "claude-beta".into(),
            model: None,
            cwd: project.path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap()
}

fn interval_task(project: &str) -> orbyn_contracts::UpsertTask {
    orbyn_contracts::UpsertTask {
        id: None,
        project_id: project.to_owned(),
        thread_id: None,
        name: "Tick".into(),
        prompt: "hi".into(),
        engine: "claude".into(),
        model: None,
        permission_mode: None,
        schedule: orbyn_contracts::TaskSchedule {
            kind: "interval".into(),
            every_minutes: Some(5),
            time: None,
            weekdays: Vec::new(),
            utc_offset_minutes: 0,
            after_thread: None,
            only_on_success: false,
        },
        prerequisite: None,
        crew_workflow: None,
        signature: None,
        secret: None,
        filters: Vec::new(),
        dedupe: None,
        max_age_seconds: None,
        timestamp_path: None,
    }
}

mod git_and_clone;
mod lifecycle;
mod removal;
mod scheduled_prerequisites;
mod scheduled_tasks;
