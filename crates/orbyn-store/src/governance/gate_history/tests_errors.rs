//! Gate history tests for error tasks surfacing worker run errors and result summaries.

use orbyn_contracts::{
    CheckOutcome, CrewAuthor, CrewHash, CrewId, CrewObject, CrewResult, CrewRole, CrewToken,
    ResultState, ResultUsage, RunState, StopReason,
};
use rusqlite::params;

use super::tests_gate::{make_evidence, make_task, open, ts, zero_hash};
use crate::util::format_unix;
use crate::{Admission, NewProject, NewThread};

fn make_stopped_result(
    task_id: &str,
    run_id: &str,
    created_unix: i64,
    summary: &str,
) -> CrewResult {
    let mut result = CrewResult {
        v: 0,
        id: zero_hash(66),
        crew_id: CrewId::new("crew-01").unwrap(),
        author: CrewAuthor {
            role: CrewRole::Core,
            engine: CrewToken::new("orbyn").unwrap(),
            member: None,
        },
        created_at: ts(created_unix),
        run_id: CrewId::new(run_id).unwrap(),
        brief: CrewHash::new(task_id).unwrap(),
        state: ResultState::Stopped,
        r#final: true,
        stop_reason: Some(StopReason::EngineError),
        summary: summary.to_owned(),
        branch: None,
        commit: None,
        checks: vec![],
        not_verified: vec![],
        attempts: 1,
        usage: ResultUsage {
            turns: None,
            minutes: Some(0),
            tokens_in: Some(0),
            tokens_out: Some(0),
            cost_micros: None,
        },
        route: None,
        report: None,
    };
    result.id = CrewObject::Result(result.clone()).computed_id().unwrap();
    result
}

#[test]
fn error_tasks_surface_worker_run_error_and_fall_back_to_result_summary_with_evidence_priority() {
    let (_dir, store) = open();
    let now_unix = 1_800_000_000;

    let project = store
        .add_project(NewProject {
            path: "/tmp/repo-gate-history-errors",
            name: "repo",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    store.trust_project(&project.id, "tester").unwrap();
    let lead = store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "Lead thread".into(),
            engine: "claude".into(),
            model: None,
            cwd: project.path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let new_worker = |suffix: &str| {
        store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: format!("Worker {suffix}"),
                engine: "claude".into(),
                model: None,
                cwd: project.path.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: Some(lead.id.clone()),
                relation: None,
                scratch: false,
            })
            .unwrap()
    };

    // 1. engine_error task with failed worker run in `runs` and no `crew_evidence` -> uses `runs.error`.
    let w_run_err = new_worker("run-err");
    let t_run_err = make_task(
        &store,
        30,
        "Run error surfaced",
        now_unix - 100,
        "run-err-surface",
    );
    store
        .add_crew_run(&t_run_err, &lead.id, "worker-1")
        .unwrap();
    store
        .set_crew_worker(&t_run_err, &w_run_err.id, &project.path, None)
        .unwrap();
    store.move_crew_task(&t_run_err, "routed", None).unwrap();
    store.move_crew_task(&t_run_err, "running", None).unwrap();
    store
        .move_crew_task(&t_run_err, "stopped", Some("engine_error"))
        .unwrap();
    store
        .writer()
        .execute(
            "UPDATE crew_tasks SET updated_at = ?2 WHERE id = ?1",
            params![t_run_err, format_unix(now_unix - 100)],
        )
        .unwrap();
    let run1 = store
        .admit_run(Admission {
            thread_id: &w_run_err.id,
            prompt: "go",
            actor: "user",
        })
        .unwrap();
    store
        .finish_run(
            &run1.id,
            RunState::Failed,
            Some("Claude Code can't use your Claude subscription."),
        )
        .unwrap();
    let stopped_res1 = make_stopped_result(
        &t_run_err,
        "run-err-surface",
        now_unix - 100,
        "fallback summary should not override runs.error",
    );
    store
        .add_crew_object(&t_run_err, &CrewObject::Result(stopped_res1))
        .unwrap();

    // 2. engine_error task with empty/absent `runs.error` falls back to `crew_results` summary.
    let w_res_err = new_worker("res-err");
    let t_res_err = make_task(
        &store,
        32,
        "Result summary fallback",
        now_unix - 200,
        "run-res-fallback",
    );
    store
        .add_crew_run(&t_res_err, &lead.id, "worker-2")
        .unwrap();
    store
        .set_crew_worker(&t_res_err, &w_res_err.id, &project.path, None)
        .unwrap();
    store.move_crew_task(&t_res_err, "routed", None).unwrap();
    store.move_crew_task(&t_res_err, "running", None).unwrap();
    store
        .move_crew_task(&t_res_err, "stopped", Some("engine_error"))
        .unwrap();
    store
        .writer()
        .execute(
            "UPDATE crew_tasks SET updated_at = ?2 WHERE id = ?1",
            params![t_res_err, format_unix(now_unix - 200)],
        )
        .unwrap();
    let run2 = store
        .admit_run(Admission {
            thread_id: &w_res_err.id,
            prompt: "go",
            actor: "user",
        })
        .unwrap();
    store
        .finish_run(&run2.id, RunState::Failed, Some("   "))
        .unwrap();
    let stopped_res2 = make_stopped_result(
        &t_res_err,
        "run-res-fallback",
        now_unix - 200,
        "The worker's engine stopped with an error: process exited 1",
    );
    store
        .add_crew_object(&t_res_err, &CrewObject::Result(stopped_res2))
        .unwrap();

    // 3. Existing `crew_evidence` excerpts still take priority over `runs.error` and `crew_results.summary`.
    let w_ev_err = new_worker("ev-err");
    let t_ev_err = make_task(
        &store,
        34,
        "Evidence takes priority",
        now_unix - 50,
        "run-ev-priority",
    );
    store.add_crew_run(&t_ev_err, &lead.id, "worker-3").unwrap();
    store
        .set_crew_worker(&t_ev_err, &w_ev_err.id, &project.path, None)
        .unwrap();
    store.move_crew_task(&t_ev_err, "routed", None).unwrap();
    store.move_crew_task(&t_ev_err, "running", None).unwrap();
    store
        .move_crew_task(&t_ev_err, "stopped", Some("engine_error"))
        .unwrap();
    let run3 = store
        .admit_run(Admission {
            thread_id: &w_ev_err.id,
            prompt: "go",
            actor: "user",
        })
        .unwrap();
    store
        .finish_run(&run3.id, RunState::Failed, Some("worker run error ignored"))
        .unwrap();
    let stopped_res3 = make_stopped_result(
        &t_ev_err,
        "run-ev-priority",
        now_unix - 50,
        "result summary ignored",
    );
    store
        .add_crew_object(&t_ev_err, &CrewObject::Result(stopped_res3))
        .unwrap();
    let ev_err = make_evidence(
        "run-ev-priority",
        now_unix - 50,
        CheckOutcome::Error,
        Some(3),
        "check evidence excerpt wins",
    );
    store
        .add_crew_object(&t_ev_err, &CrewObject::Evidence(ev_err))
        .unwrap();

    // 4. Newest `runs.error` with only `\n\t\r ` falls back to an older non-blank `runs.error`.
    let w_ws_err = new_worker("ws-err");
    let t_ws_err = make_task(
        &store,
        36,
        "Whitespace run error fallback",
        now_unix - 150,
        "run-ws-fallback",
    );
    store.add_crew_run(&t_ws_err, &lead.id, "worker-4").unwrap();
    store
        .set_crew_worker(&t_ws_err, &w_ws_err.id, &project.path, None)
        .unwrap();
    store.move_crew_task(&t_ws_err, "routed", None).unwrap();
    store.move_crew_task(&t_ws_err, "running", None).unwrap();
    store
        .move_crew_task(&t_ws_err, "stopped", Some("engine_error"))
        .unwrap();
    store
        .writer()
        .execute(
            "UPDATE crew_tasks SET updated_at = ?2 WHERE id = ?1",
            params![t_ws_err, format_unix(now_unix - 150)],
        )
        .unwrap();
    let run4a = store
        .admit_run(Admission {
            thread_id: &w_ws_err.id,
            prompt: "go",
            actor: "user",
        })
        .unwrap();
    store
        .finish_run(&run4a.id, RunState::Failed, Some("older real run error"))
        .unwrap();
    let run4b = store
        .admit_run(Admission {
            thread_id: &w_ws_err.id,
            prompt: "retry",
            actor: "user",
        })
        .unwrap();
    store
        .finish_run(&run4b.id, RunState::Failed, Some("\n\t\r "))
        .unwrap();

    let summary = store.gate_history(now_unix, 100).unwrap();
    assert_eq!(summary.entries.len(), 4);

    let by_id = |id: &str| {
        summary
            .entries
            .iter()
            .find(|entry| entry.id == id)
            .unwrap_or_else(|| panic!("missing entry {id}: {:?}", summary.entries))
    };
    assert_eq!(
        by_id(&format!("error:{t_ev_err}")).log.as_deref(),
        Some("check evidence excerpt wins")
    );
    assert_eq!(
        by_id(&format!("error:{t_run_err}")).log.as_deref(),
        Some("Claude Code can't use your Claude subscription.")
    );
    assert_eq!(
        by_id(&format!("error:{t_res_err}")).log.as_deref(),
        Some("The worker's engine stopped with an error: process exited 1")
    );
    assert_eq!(
        by_id(&format!("error:{t_ws_err}")).log.as_deref(),
        Some("older real run error")
    );
}
