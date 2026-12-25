use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    AgUiEvent, EngineCapabilities, EngineTier, PermissionMode, ProviderInstance, RewindThread,
    RunState, Thread,
};
use serde_json::json;
use tokio::sync::mpsc;

use super::diff::reported_paths;
use crate::agents::claude_history::project_folder_name;
use crate::agents::driver::claude::ClaudeDriver;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineProbe, InstanceEnv, RunHandle, RunSpec,
};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::store::thread_repos::ThreadRepoRecord;
use crate::store::{Admission, NewProject, NewThread, Store};
use crate::testing::{TempDir, run_git};

mod restore;

const SESSION: &str = "0f3c2b1a-1111-4222-8333-444455556666";
const PROMPT: &str = "a1a1a1a1-1111-4222-8333-444455556666";
const HEAD: &str = "b2b2b2b2-1111-4222-8333-444455556666";

#[test]
fn only_what_an_engine_reports_writing_counts() {
    let codex = json!({ "changes": [{ "path": "a.rs" }, { "path": "b.rs" }] });
    assert_eq!(reported_paths("fileChange", &codex), ["a.rs", "b.rs"]);
    let edit = json!({ "name": "Edit", "input": { "file_path": "/w/a.rs" } });
    assert_eq!(reported_paths("tool_use", &edit), ["/w/a.rs"]);
    let read = json!({ "name": "Read", "input": { "file_path": "/w/a.rs" } });
    assert!(reported_paths("tool_use", &read).is_empty());
    let bash = json!({ "name": "Bash", "input": { "command": "echo > x" } });
    assert!(reported_paths("tool_use", &bash).is_empty());
    assert!(reported_paths("commandExecution", &json!({})).is_empty());
}

fn open_core(dir: &TempDir) -> Arc<Core> {
    let mut config = crate::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    Arc::new(Core::open(config).unwrap())
}

fn seed(repo: &Path) {
    std::fs::create_dir_all(repo).unwrap();
    run_git(repo, &["init", "-q", "-b", "main"]);
    run_git(repo, &["config", "user.email", "t@example.com"]);
    run_git(repo, &["config", "user.name", "T"]);
    std::fs::write(repo.join("base.txt"), "base\n").unwrap();
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-q", "-m", "first"]);
}

fn head(repo: &Path) -> String {
    let output = std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(repo)
        .output()
        .unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn project_and_thread(core: &Core, repo: &Path, engine: &str) -> String {
    let path = repo.to_string_lossy().into_owned();
    let project = core
        .store
        .add_project(NewProject {
            path: &path,
            name: "repo",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "tester").unwrap();
    let thread = core
        .store
        .create_thread(NewThread {
            project_id: project.id,
            title: "t".into(),
            engine: engine.into(),
            model: None,
            cwd: path,
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    thread.id
}

fn ran(store: &Store, thread: &str, prompt: &str, session: &str, turn: Option<&str>) -> String {
    let run = store
        .admit_run(Admission {
            thread_id: thread,
            prompt,
            actor: "tester",
        })
        .unwrap();
    store.mark_starting(&run.id).unwrap();
    store.mark_running(&run.id).unwrap();
    store.set_engine_session(&run.id, session).unwrap();
    if let Some(turn) = turn {
        store.set_engine_turn(&run.id, turn).unwrap();
    }
    store
        .finish_run(&run.id, RunState::Completed, None)
        .unwrap();
    run.id
}

struct NativeFixture {
    core: Arc<Core>,
    repo: PathBuf,
    thread: String,
    second: String,
    session: String,
    _dir: TempDir,
}

/// A Claude thread whose second run can be rewound natively through a session file.
fn native_fixture() -> NativeFixture {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    let session = format!(
        "0f3c2b1a-1111-4222-8333-{:012x}",
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = TempDir::new();
    let repo = dir.path().join("repo");
    seed(&repo);
    let core = open_core(&dir);
    let config = dir.path().join("claude-config");
    let folder = config
        .join("projects")
        .join(project_folder_name(&repo.to_string_lossy()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join(format!("{session}.jsonl")),
        format!(
            "{}
{}
",
            json!({"type":"assistant","uuid":HEAD,"sessionId":session,"message":{}}),
            json!({"type":"user","uuid":PROMPT,"sessionId":session,"message":{}}),
        ),
    )
    .unwrap();
    let base = ClaudeDriver::new("claude".into(), Duration::from_secs(1));
    let instance = ProviderInstance {
        id: "claude".into(),
        driver: "claude".into(),
        config_dir: Some(config.to_string_lossy().into_owned()),
        ..ProviderInstance::default()
    };
    let driver = base
        .instance_with_env(&instance, InstanceEnv::default())
        .expect("a Claude connection");
    core.engines.register(driver);
    let thread = project_and_thread(&core, &repo, "claude");
    let first = ran(&core.store, &thread, "first", &session, None);
    let second = ran(&core.store, &thread, "second", &session, Some(PROMPT));
    assert_eq!(
        core.store.native_revert_point(&thread, &second).unwrap(),
        Some((session.clone(), PROMPT.to_owned())),
        "the second run has an earlier run in the same session to keep"
    );
    let start = head(&repo);
    core.store.add_checkpoint(&thread, &second, &start).unwrap();
    core.store.finish_checkpoint(&second, &start).unwrap();
    let _ = first;
    NativeFixture {
        _dir: dir,
        core,
        repo,
        thread,
        second,
        session,
    }
}

fn has_rewound_event(core: &Core, thread: &str) -> bool {
    core.store
        .events_after(thread, 0, 10_000)
        .unwrap()
        .iter()
        .any(|event| {
            matches!(
                &event.event,
                AgUiEvent::Custom { name, .. } if name == "thread.rewound"
            )
        })
}

fn has_rewind_audit(core: &Core, thread: &str) -> bool {
    core.store
        .list_audit(Some(thread), 1000)
        .unwrap()
        .iter()
        .any(|event| event.action == "thread.rewind")
}

#[tokio::test]
async fn a_failed_file_restore_leaves_the_thread_unrewound_and_its_point_forgotten() {
    let f = native_fixture();
    std::fs::write(f.repo.join("after.txt"), "later").unwrap();
    // The safety snapshot fails before a file is touched: the folder is no longer a
    // checkout, so the checkpoint's start commit cannot be read.
    std::fs::remove_dir_all(f.repo.join(".git")).unwrap();

    let error = f
        .core
        .rewind_thread(
            &f.thread,
            &RewindThread {
                run_id: f.second.clone(),
                restore_files: true,
            },
            "tester",
        )
        .await
        .expect_err("the restore cannot succeed without Git");
    assert_eq!(
        error.to_string(),
        "Your files were not changed. The thread was not rewound."
    );
    assert_eq!(
        std::fs::read_to_string(f.repo.join("after.txt")).unwrap(),
        "later",
        "files stay as they were"
    );
    assert!(
        f.core.store.pending_handoff(&f.thread).unwrap().is_none(),
        "no handoff was set"
    );
    assert!(!has_rewound_event(&f.core, &f.thread));
    assert!(!has_rewind_audit(&f.core, &f.thread));
    assert_eq!(
        crate::agents::driver::claude::pending_resume_at_for_test("claude", &f.session),
        None,
        "the point noted by the native step was forgotten"
    );
}

#[tokio::test]
async fn a_claude_rewind_notes_its_resume_point_until_the_next_resume() {
    let f = native_fixture();
    let driver = f.core.engines.driver("claude").unwrap();
    assert!(
        crate::agents::driver::claude::pending_resume_at_for_test("claude", &f.session).is_none()
    );
    driver
        .revert_session(&f.repo, &f.session, PROMPT)
        .await
        .unwrap();
    assert_eq!(
        crate::agents::driver::claude::pending_resume_at_for_test("claude", &f.session).as_deref(),
        Some(HEAD)
    );
    driver.forget_revert(&f.repo, &f.session).await;
    assert!(
        crate::agents::driver::claude::pending_resume_at_for_test("claude", &f.session).is_none()
    );
}

/// A driver whose engine step fails and corrupts the event log the handoff reads, so
/// the rewind fails before it can touch the files.
struct BreakHandoff {
    store: Arc<Store>,
    thread: String,
}

#[async_trait]
impl EngineDriver for BreakHandoff {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: "fake".into(),
            name: "Fake".into(),
            tier: EngineTier::Terminal,
            capabilities: EngineCapabilities {
                streaming: false,
                approvals: false,
                resume: false,
                mcp: false,
                sandbox: false,
                managed: true,
                skill_delivery: Vec::new(),
                permission_modes: PermissionMode::ALL.to_vec(),
                ..Default::default()
            },
        }
    }

    async fn probe(&self) -> EngineProbe {
        EngineProbe::default()
    }

    async fn start_run(
        &self,
        _spec: RunSpec,
        _events: mpsc::Sender<EngineEvent>,
    ) -> Result<RunHandle> {
        Err(CoreError::Unsupported("no run".into()))
    }

    async fn revert_session(
        &self,
        _cwd: &Path,
        _session: &str,
        _turn: &str,
    ) -> Result<Option<String>> {
        // Handoff reads only the history before the rewound run. An appended
        // event would fall outside that range and fail later, after restore.
        let changed = self
            .store
            .writer_for_test()
            .execute(
                "UPDATE thread_events SET event = 'not json'
                 WHERE thread_id = ?1 AND seq = (
                    SELECT MIN(seq) FROM thread_events WHERE thread_id = ?1
                 )",
                [&self.thread],
            )
            .unwrap();
        assert_eq!(changed, 1);
        Err(CoreError::Unsupported("the engine refused".into()))
    }
}

#[tokio::test]
async fn a_failed_handoff_step_does_not_restore_files() {
    let dir = TempDir::new();
    let repo = dir.path().join("repo");
    seed(&repo);
    let core = open_core(&dir);
    let thread = project_and_thread(&core, &repo, "fake");
    core.engines.register(Arc::new(BreakHandoff {
        store: core.store.clone(),
        thread: thread.clone(),
    }));
    ran(&core.store, &thread, "first", SESSION, None);
    let second = ran(&core.store, &thread, "second", SESSION, Some(PROMPT));
    let start = head(&repo);
    core.store.add_checkpoint(&thread, &second, &start).unwrap();
    core.store.finish_checkpoint(&second, &start).unwrap();
    std::fs::write(repo.join("after.txt"), "later").unwrap();

    core.rewind_thread(
        &thread,
        &RewindThread {
            run_id: second.clone(),
            restore_files: true,
        },
        "tester",
    )
    .await
    .expect_err("the handoff text cannot be read");
    assert_eq!(
        std::fs::read_to_string(repo.join("after.txt")).unwrap(),
        "later",
        "the files were not restored on a failed engine step"
    );
    assert!(core.store.pending_handoff(&thread).unwrap().is_none());
    assert!(!has_rewind_audit(&core, &thread));
}

/// A thread over two repositories, each restored in its own worktree, with a task folder of its own.
struct TwoRepositories {
    core: Arc<Core>,
    thread: Thread,
    primary: String,
    other: String,
    primary_worktree: PathBuf,
    other_worktree: PathBuf,
    _dir: TempDir,
}

async fn two_repositories() -> TwoRepositories {
    let dir = TempDir::new();
    let primary_worktree = dir.path().join("first");
    seed(&primary_worktree);
    let other_worktree = dir.path().join("second");
    seed(&other_worktree);
    let task = dir.path().join("task");
    std::fs::create_dir_all(&task).unwrap();
    let core = open_core(&dir);
    let path = primary_worktree.to_string_lossy().into_owned();
    let project = core
        .store
        .add_project(NewProject {
            path: &path,
            name: "first",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "tester").unwrap();
    let thread = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "t".into(),
            engine: "codex".into(),
            model: None,
            cwd: task.to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let other = "repo-second".to_owned();
    for (position, (repo_id, name, worktree)) in [
        (project.id.clone(), "first", &primary_worktree),
        (other.clone(), "second", &other_worktree),
    ]
    .into_iter()
    .enumerate()
    {
        core.store
            .thread_repo_insert(
                &ThreadRepoRecord {
                    thread_id: thread.id.clone(),
                    repo_id,
                    position: position as u32,
                    name: name.to_owned(),
                    branch: "orbyn/thread".into(),
                    // The fixture writes the row itself, with no base: a thread stored before the column.
                    base_branch: None,
                    worktree_path: worktree.to_string_lossy().into_owned(),
                },
                &crate::util::now(),
            )
            .unwrap();
    }
    TwoRepositories {
        _dir: dir,
        core,
        thread,
        primary: project.id,
        other,
        primary_worktree,
        other_worktree,
    }
}
