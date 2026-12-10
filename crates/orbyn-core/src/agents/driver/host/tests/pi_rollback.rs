//! Pi native rollback (`HostDriver::revert_session` + `Core::rewind_thread`) and native
//! fork (`HostDriver::fork_session` + `Core::fork_thread`) over the stand-in host.

use std::path::Path;
use std::sync::Arc;

use orbyn_contracts::{CustomEngine, EngineTier, ForkThread, RewindMode, RewindThread, RunState};
use serde_json::Value;

use super::{fast, standin_family};
use crate::agents::driver::EngineDriver;
use crate::agents::driver::acp::AcpDriver;
use crate::agents::driver::host::HostDriver;
use crate::app::{Core, CoreConfig};
use crate::error::CoreError;
use crate::store::{Admission, NewProject, NewThread, Store};
use crate::testing::TempDir;

fn pi_inner() -> Arc<dyn EngineDriver> {
    Arc::new(AcpDriver::new(CustomEngine {
        id: "pi".into(),
        name: "Pi".into(),
        tier: EngineTier::Acp,
        target: "pi".into(),
        args: Vec::new(),
    }))
}

fn pi_driver(pool: &Arc<super::Pool>, args: Vec<String>) -> HostDriver {
    HostDriver::new(pi_inner(), pool.clone(), "/people/bin/pi".into()).with_args(args)
}

fn open_core(dir: &TempDir) -> Arc<Core> {
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    Arc::new(Core::open(config).unwrap())
}

fn seed_thread(store: &Store, cwd: &Path) -> String {
    let path = cwd.to_string_lossy().into_owned();
    let project = store
        .add_project(NewProject {
            path: &path,
            name: "repo",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    store.trust_project(&project.id, "tester").unwrap();
    store
        .create_thread(NewThread {
            project_id: project.id,
            title: "pi".into(),
            engine: "pi".into(),
            model: None,
            cwd: path,
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap()
        .id
}

fn record_run(store: &Store, thread: &str, prompt: &str, session: &str, turn: &str) -> String {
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
    store.set_engine_turn(&run.id, turn).unwrap();
    store
        .finish_run(&run.id, RunState::Completed, None)
        .unwrap();
    run.id
}

#[tokio::test]
async fn pi_revert_session_opens_resumed_session_rolls_back_and_always_closes() {
    let Some(rig) = standin_family("pi", &[], fast()) else {
        return;
    };
    let driver = pi_driver(&rig.pool, vec!["--account".into(), "work".into()]);
    let next = driver
        .revert_session(Path::new("/work"), "/pi/s1.jsonl", "turn-2")
        .await
        .unwrap();
    assert_eq!(next.as_deref(), Some("/pi/s1.jsonl.rolled-turn-2"));

    let log = rig.log();
    let kinds: Vec<&str> = log.iter().filter_map(|r| r["type"].as_str()).collect();
    assert!(kinds.contains(&"open"));
    assert!(kinds.contains(&"rollback"));
    assert!(kinds.contains(&"closeSession"));

    let open = log.iter().find(|r| r["type"] == "open").unwrap();
    assert_eq!(open["operation"], "resume");
    assert_eq!(open["engineSessionId"], "/pi/s1.jsonl");
    assert_eq!(open["cwd"], "/work");
    assert_eq!(open["options"]["piPath"], "/people/bin/pi");
    assert_eq!(
        open["options"]["args"],
        serde_json::json!(["--account", "work"])
    );
    assert!(open["options"].get("extensionPath").is_none());

    let rollback = log.iter().find(|r| r["type"] == "rollback").unwrap();
    assert_eq!(rollback["sessionId"], open["sessionId"]);
    assert_eq!(rollback["beforeTurn"], "turn-2");

    let close = log.iter().find(|r| r["type"] == "closeSession").unwrap();
    assert_eq!(close["sessionId"], open["sessionId"]);
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn pi_revert_session_closes_ephemeral_session_when_rollback_is_refused_or_cancelled() {
    let Some(rig) = standin_family("pi", &[], fast()) else {
        return;
    };
    let driver = pi_driver(&rig.pool, Vec::new());

    let err = driver
        .revert_session(Path::new("/work"), "/pi/s1.jsonl", "unknown-turn")
        .await
        .unwrap_err();
    assert!(matches!(err, CoreError::Invalid(_)), "{err:?}");

    let cancelled = driver
        .revert_session(Path::new("/work"), "/pi/s1.jsonl", "cancel-turn")
        .await
        .unwrap_err();
    assert!(
        matches!(cancelled, CoreError::EngineUnavailable(_)),
        "{cancelled:?}"
    );

    let lost = driver
        .revert_session(Path::new("/work"), "gone", "turn-2")
        .await
        .unwrap_err();
    assert!(matches!(lost, CoreError::SessionLost), "{lost:?}");

    let log = rig.log();
    let closes = log.iter().filter(|r| r["type"] == "closeSession").count();
    assert_eq!(closes, 3, "every attempt sends closeSession: {log:?}");
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn pi_fork_session_handles_whole_and_at_turn_and_closes_on_error() {
    let Some(rig) = standin_family("pi", &[], fast()) else {
        return;
    };
    let driver = pi_driver(&rig.pool, Vec::new());

    let whole = driver
        .fork_session(Path::new("/work"), "/pi/s1.jsonl", None)
        .await
        .unwrap();
    assert_eq!(whole.as_deref(), Some("/pi/s1.jsonl.forked"));

    let at_turn = driver
        .fork_session(Path::new("/work"), "/pi/s1.jsonl", Some("turn-1"))
        .await
        .unwrap();
    assert_eq!(at_turn.as_deref(), Some("/pi/s1.jsonl.forked-turn-1"));

    let failed = driver
        .fork_session(Path::new("/work"), "/pi/s1.jsonl", Some("unknown-turn"))
        .await
        .unwrap_err();
    assert!(matches!(failed, CoreError::Invalid(_)), "{failed:?}");

    let log = rig.log();
    let forks: Vec<&Value> = log.iter().filter(|r| r["type"] == "fork").collect();
    assert_eq!(forks.len(), 3);
    assert!(forks[0].get("atTurn").is_none());
    assert_eq!(forks[1]["atTurn"], "turn-1");
    assert_eq!(forks[2]["atTurn"], "unknown-turn");
    assert_eq!(
        log.iter().filter(|r| r["type"] == "closeSession").count(),
        3
    );
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn core_rewind_thread_on_pi_moves_session_and_supports_a_second_native_rewind() {
    let Some(rig) = standin_family("pi", &[], fast()) else {
        return;
    };
    let dir = TempDir::new();
    let cwd = dir.path().join("repo");
    std::fs::create_dir_all(&cwd).unwrap();
    let core = open_core(&dir);
    core.engines
        .register(Arc::new(pi_driver(&rig.pool, Vec::new())));

    let thread = seed_thread(&core.store, &cwd);
    let r1 = record_run(&core.store, &thread, "one", "/pi/s0.jsonl", "t1");
    let r2 = record_run(&core.store, &thread, "two", "/pi/s0.jsonl", "t2");
    let r3 = record_run(&core.store, &thread, "three", "/pi/s0.jsonl", "t3");

    let first = core
        .rewind_thread(
            &thread,
            &RewindThread {
                run_id: r3.clone(),
                restore_files: false,
            },
            "tester",
        )
        .await
        .unwrap();
    assert_eq!(first.mode, RewindMode::Native);
    assert_eq!(
        core.store.engine_session(&thread).unwrap().as_deref(),
        Some("/pi/s0.jsonl.rolled-t3")
    );
    assert!(core.store.pending_handoff(&thread).unwrap().is_none());

    // A second rewind to an earlier turn still sees the thread and kept runs on the moved session.
    let second = core
        .rewind_thread(
            &thread,
            &RewindThread {
                run_id: r2.clone(),
                restore_files: false,
            },
            "tester",
        )
        .await
        .unwrap();
    assert_eq!(second.mode, RewindMode::Native);
    assert_eq!(
        core.store.engine_session(&thread).unwrap().as_deref(),
        Some("/pi/s0.jsonl.rolled-t3.rolled-t2")
    );

    let sessions = |run_id: &str| -> Option<String> {
        core.store
            .reader()
            .query_row(
                "SELECT engine_session FROM runs WHERE id = ?1",
                [run_id],
                |row| row.get(0),
            )
            .unwrap()
    };
    assert_eq!(
        sessions(&r1).as_deref(),
        Some("/pi/s0.jsonl.rolled-t3.rolled-t2")
    );
    assert_eq!(sessions(&r2).as_deref(), Some("/pi/s0.jsonl.rolled-t3"));
    assert_eq!(sessions(&r3).as_deref(), Some("/pi/s0.jsonl"));

    let rollbacks: Vec<Value> = rig
        .log()
        .into_iter()
        .filter(|r| r["type"] == "rollback")
        .collect();
    assert_eq!(rollbacks.len(), 2);
    assert_eq!(rollbacks[0]["beforeTurn"], "t3");
    assert_eq!(rollbacks[1]["beforeTurn"], "t2");
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn core_fork_thread_on_pi_uses_native_fork_and_falls_back_to_handoff_on_error() {
    let Some(rig) = standin_family("pi", &[], fast()) else {
        return;
    };
    let dir = TempDir::new();
    let cwd = dir.path().join("repo");
    std::fs::create_dir_all(&cwd).unwrap();
    let core = open_core(&dir);
    core.engines
        .register(Arc::new(pi_driver(&rig.pool, Vec::new())));

    let thread = seed_thread(&core.store, &cwd);
    let r1 = record_run(&core.store, &thread, "one", "/pi/s0.jsonl", "t1");
    let r2 = record_run(&core.store, &thread, "two", "/pi/s0.jsonl", "t2");

    let whole = core
        .fork_thread(
            &thread,
            &ForkThread {
                run_id: None,
                title: None,
                side: false,
                before: false,
            },
            "tester",
        )
        .await
        .unwrap();
    assert_eq!(
        core.store.engine_session(&whole.id).unwrap().as_deref(),
        Some("/pi/s0.jsonl.forked")
    );
    assert!(core.store.pending_handoff(&whole.id).unwrap().is_none());

    let after_r1 = core
        .fork_thread(
            &thread,
            &ForkThread {
                run_id: Some(r1),
                title: None,
                side: false,
                before: false,
            },
            "tester",
        )
        .await
        .unwrap();
    assert_eq!(
        core.store.engine_session(&after_r1.id).unwrap().as_deref(),
        Some("/pi/s0.jsonl.forked-t1")
    );
    assert!(core.store.pending_handoff(&after_r1.id).unwrap().is_none());

    let before_r2 = core
        .fork_thread(
            &thread,
            &ForkThread {
                run_id: Some(r2),
                title: None,
                side: false,
                before: true,
            },
            "tester",
        )
        .await
        .unwrap();
    assert_eq!(
        core.store.engine_session(&before_r2.id).unwrap().as_deref(),
        Some("/pi/s0.jsonl.forked-t1")
    );
    assert!(core.store.pending_handoff(&before_r2.id).unwrap().is_none());
    rig.pool.shutdown().await;

    // Fallback: when the host refuses fork, Core::fork_thread leaves a handoff cleanly.
    let Some(failing_rig) = standin_family("pi", &[("STANDIN_FORK_FAIL", "1")], fast()) else {
        return;
    };
    let dir2 = TempDir::new();
    let cwd2 = dir2.path().join("repo");
    std::fs::create_dir_all(&cwd2).unwrap();
    let core2 = open_core(&dir2);
    core2
        .engines
        .register(Arc::new(pi_driver(&failing_rig.pool, Vec::new())));
    let thread2 = seed_thread(&core2.store, &cwd2);
    record_run(&core2.store, &thread2, "one", "/pi/s0.jsonl", "t1");
    let fallback = core2
        .fork_thread(
            &thread2,
            &ForkThread {
                run_id: None,
                title: None,
                side: false,
                before: false,
            },
            "tester",
        )
        .await
        .unwrap();
    assert!(core2.store.engine_session(&fallback.id).unwrap().is_none());
    assert!(core2.store.pending_handoff(&fallback.id).unwrap().is_some());
    failing_rig.pool.shutdown().await;
}
