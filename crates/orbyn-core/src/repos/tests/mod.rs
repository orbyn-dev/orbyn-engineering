use crate::store::NewThread;
use crate::store::thread_repos::ThreadRepoRecord;
use orbyn_contracts::{GitAction, OpenInEditor, RestorePoint, RestoreWorkspace, WriteFile};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{
    AddRepoFolder, CloneRepo, CreateRepo, RepoCloneState, ScanRepos, WorkspaceSetup,
};

use crate::CoreConfig;
use crate::app::Core;
use crate::error::CoreError;
use crate::testing::{TempDir, library, run_git};

use self::multi_repo_support::{multi_thread, repo_thread, two_repos, two_trusted};

fn assert_invalid<T: std::fmt::Debug>(res: crate::error::Result<T>, sub: &str) {
    assert!(
        matches!(res, Err(CoreError::Invalid(ref m)) if m.contains(sub)),
        "{res:?}"
    );
}
fn assert_not_found<T: std::fmt::Debug>(res: crate::error::Result<T>) {
    assert!(matches!(res, Err(CoreError::NotFound(_))), "{res:?}");
}

async fn core(dir: &TempDir, flag: bool) -> Arc<Core> {
    let root = library(&dir.path().join("library"));
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.multi_repo = flag;
    let core = Arc::new(Core::open(config).unwrap());
    core.workspace
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    core
}

fn repo(path: &Path) -> PathBuf {
    std::fs::create_dir_all(path).unwrap();
    run_git(path, &["init", "-q", "-b", "main"]);
    run_git(path, &["config", "user.email", "t@example.com"]);
    run_git(path, &["config", "user.name", "T"]);
    // The fixture keeps LF on every machine: the worktree checkout must not depend
    // on the person's global `core.autocrlf`.
    run_git(path, &["config", "core.autocrlf", "false"]);
    std::fs::write(path.join("a.txt"), "one\n").unwrap();
    run_git(path, &["add", "."]);
    run_git(path, &["commit", "-q", "-m", "first"]);
    crate::util::canonicalize(path).unwrap()
}

async fn project(core: &Core, dir: &TempDir) -> String {
    let main = repo(&dir.path().join("main"));
    core.add_project(&main.to_string_lossy()).await.unwrap().id
}

fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn start_input(repos: &[(&str, &str)]) -> orbyn_contracts::StartThreadInput {
    orbyn_contracts::StartThreadInput {
        repos: repos
            .iter()
            .map(|(repo_id, base)| orbyn_contracts::StartRepoChoice {
                repo_id: (*repo_id).to_owned(),
                base_branch: (*base).to_owned(),
            })
            .collect(),
        engine: "claude".into(),
        model: None,
        permission_mode: orbyn_contracts::PermissionMode::Supervised,
        message: None,
        branch_name: None,
        effort: None,
        options: std::collections::BTreeMap::new(),
    }
}

fn branches(path: &Path) -> String {
    let out = std::process::Command::new("git")
        .args(["branch", "--format=%(refname:short)"])
        .current_dir(path)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

mod diff_restore;
mod lifecycle;
mod multi_repo_support;
mod navigation;
mod publish;
mod scoping;
mod thread_lifecycle;
mod thread_start;
