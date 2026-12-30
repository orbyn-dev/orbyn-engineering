//! Genuine production-entrypoint tests for Findings A, B, and C.
//! Zero manual `crew_counterexample_start_provisional` calls and zero manual background tick calls.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use orbyn_contracts::{
    AgUiEvent, AttachDecisionEvidenceRequest, AutonomousJobStatus as JobSt,
    AutonomousMaintenanceMode as Mode, AutonomousWorkflow as Wf, CounterexampleFinding,
    CounterexampleRun, EscapeDecide, FindingState, PermissionMode, ProviderHoldReason,
    RecordDecisionRequest, RunStatus, ScenarioDraft, ScenarioStatus, SetMaintenancePolicyRequest,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::autonomous_pilot_support::{PilotEnv, wait_until};
use super::autonomous_pilot_tests::PilotDriver;
use crate::crew::counterexamples::CounterexampleCreateOutcome;
use crate::crew::fixtures;
use crate::governance::approvals::RunScope;
use crate::tools::mcp::McpBinding;

fn j<T: DeserializeOwned>(v: Value) -> T {
    serde_json::from_value(v).unwrap()
}

fn policy(e: &PilotEnv, m: Mode, wfs: &[Wf], c: u32, q: Option<(u8, u8)>) {
    let iv = (m == Mode::Continuous).then_some(60);
    let (qs, qe) = (q.map(|x| x.0), q.map(|x| x.1));
    let req: SetMaintenancePolicyRequest = j(json!({
        "mode": m, "enabledWorkflows": wfs, "allowedPaths": ["crates/"], "allowedTools": ["cargo_test"],
        "allowedRoles": ["builder", "researcher"], "approvedRunnerDigest": "pilot-digest",
        "maxConcurrency": c, "timeBudgetSecs": 600, "costBudgetCents": 1000,
        "continuousIntervalSecs": iv, "quietHoursStart": qs, "quietHoursEnd": qe
    }));
    e.core
        .set_autonomous_maintenance_policy(&e.project, req, "person")
        .unwrap();
}

pub(super) fn corr(e: &PilotEnv, run_id: &str, text: &str) {
    let id = format!("{run_id}:prompt");
    let st = &e.core.store;
    let role = "user".to_owned();
    let evs = [
        AgUiEvent::TextMessageStart {
            message_id: id.clone(),
            role,
        },
        AgUiEvent::TextMessageContent {
            message_id: id.clone(),
            delta: text.into(),
        },
        AgUiEvent::TextMessageEnd { message_id: id },
    ];
    evs.iter().for_each(|ev| {
        st.append_thread_event(&e.thread_id, ev).unwrap();
    });
}

fn spec(fix: &str) -> Value {
    let items = json!([{"key": "old", "label": "#41", "title": "One"}, {"key": "new", "label": "#42", "title": "Two"}]);
    let steps = json!([{"kind": "open"}, {"kind": "select", "item": "old"}, {"kind": "select", "item": "new"}]);
    json!({ "fixture": fix, "rule": "identity", "cache": "cold", "items": items, "steps": steps })
}

async fn autostart(e: &PilotEnv, title: &str, fix: &str, run: &str) -> CounterexampleCreateOutcome {
    corr(e, run, title);
    let mid = format!("{run}:prompt");
    let d: ScenarioDraft =
        j(json!({ "title": title, "spec": spec(fix), "threadId": e.thread_id, "messageId": mid }));
    e.core
        .crew_counterexample_create_with_autostart(&e.project, d, false)
        .await
        .unwrap()
}

fn runs(e: &PilotEnv) -> Vec<CounterexampleRun> {
    e.core.store.counterexample_runs(&e.project).unwrap()
}

fn findings(e: &PilotEnv) -> Vec<CounterexampleFinding> {
    e.core.store.counterexample_findings(&e.project).unwrap()
}

fn has_run(e: &PilotEnv, st: RunStatus, sid: Option<&str>) -> bool {
    runs(e)
        .iter()
        .any(|r| r.status == st && sid.is_none_or(|s| r.scenario_id == s))
}

fn has_sched(e: &PilotEnv, st: JobSt, rcpt: bool) -> bool {
    let jobs = e.jobs();
    jobs.iter().any(|x| {
        x.trigger_origin == "scheduled_revalidation"
            && x.status == st
            && (!rcpt || x.receipt_confirmed)
    })
}

fn wf_count(e: &PilotEnv, wf: Wf) -> usize {
    e.jobs().iter().filter(|x| x.workflow == wf).count()
}

fn find_f(e: &PilotEnv, sid: &str) -> Option<CounterexampleFinding> {
    findings(e).into_iter().find(|f| f.scenario_id == sid)
}

fn draft_done(e: &PilotEnv, sid: &str) -> bool {
    let red = runs(e).iter().any(|x| {
        x.scenario_id == sid
            && x.status == RunStatus::Failed
            && x.report.as_ref().is_some_and(|p| p.reduced.is_some())
    });
    let ver = find_f(e, sid).is_some_and(|f| f.state == FindingState::Verified);
    let done = e.jobs().iter().any(|x| {
        x.workflow == Wf::Counterexamples
            && x.feature_key.as_deref() == Some(sid)
            && x.status == JobSt::Completed
    });
    red && ver && done
}

#[tokio::test]
async fn scenario_1_automatic_counterexamples_from_production_draft_paths() {
    let env = PilotEnv::open_with(false, true, |r| Arc::new(PilotDriver(r))).await;
    // max_concurrency=1 with [Counterexamples, TimeMachine] proves no starvation or cap collision.
    let wfs = [Wf::Counterexamples, Wf::TimeMachine];
    policy(&env, Mode::Autonomous, &wfs, 1, None);
    corr(&env, "run-prod-1", "Switching reviews flashed old review.");

    let (c, p) = (&env.core, &env.project);
    let scope = RunScope {
        run_id: "run-prod-1".into(),
        thread_id: env.thread_id.clone(),
        project_id: p.clone(),
        engine: "alpha".into(),
        family: "alpha".into(),
        mode: PermissionMode::FullAccess,
        write_scope: None,
    };
    let bind = McpBinding {
        scope,
        permission_prompt: false,
        skills: Vec::new(),
    };
    let args =
        json!({ "title": "Auto provisional review detail", "spec": spec("reviewsSwitchIdentity") });
    let (raw, failed) = c
        .crew_tool_text(&bind, "crew_counterexample_draft", &args)
        .await;
    assert!(!failed, "{raw}");
    let r: Value = serde_json::from_str(&raw).unwrap();
    let flags = [
        r["created"].as_bool(),
        r["accepted"].as_bool(),
        r["run_started"].as_bool(),
        r["policy_changed"].as_bool(),
    ];
    assert_eq!(flags, [Some(true), Some(false), Some(true), Some(false)]);
    assert_eq!(r["status"].as_str(), Some("draft"));
    assert!(
        !r["provisional_job_key"]
            .as_str()
            .unwrap_or_default()
            .is_empty()
    );
    let sid = r["scenario_id"].as_str().unwrap().to_owned();

    wait_until(|| draft_done(&env, &sid), "automatic provisional lifecycle").await;
    let sc = c.store.counterexample_scenario(p, &sid, None).unwrap();
    assert_eq!(sc.status, ScenarioStatus::Draft);
    let assign = find_f(&env, &sid).unwrap().assignment.unwrap();
    assert_ne!(assign.owner_bot_id, assign.verifier_bot_id.unwrap());
    let ver = find_f(&env, &sid).unwrap().verification.unwrap();
    assert!(ver.passed && ver.run_id.is_some() && ver.variation_run_id.is_some());
    let rb = c.crew_return_briefing(p).unwrap();
    assert!(
        rb.verified_outcomes
            .iter()
            .any(|i| i.source == "autonomous_maintenance")
    );
    assert!(wf_count(&env, Wf::TimeMachine) >= 1);

    // Calibration never auto-runs; Observe leaves finding Open with zero repair; Off starts nothing.
    let cal = autostart(&env, "Cal", "reviewsSwitchIdentityFixture", "run-cal").await;
    assert!(!cal.run_started && cal.provisional_job_key.is_none());

    env.runner.auto_fix.store(false, Ordering::SeqCst);
    env.runner.pass.store(false, Ordering::SeqCst);
    policy(&env, Mode::Observe, &[Wf::Counterexamples], 4, None);
    let obs = autostart(&env, "Obs", "reviewsSwitchIdentity", "run-obs").await;
    let obs_id = &obs.scenario.id;
    assert!(obs.run_started);
    wait_until(|| find_f(&env, obs_id).is_some(), "obs").await;
    let obs_f = find_f(&env, obs_id).unwrap();
    assert!(obs_f.state == FindingState::Open && obs_f.assignment.is_none());

    policy(&env, Mode::Off, &[Wf::Counterexamples], 4, None);
    let off = autostart(&env, "Off", "reviewsSwitchIdentity", "run-off").await;
    assert!(!off.run_started && !has_run(&env, RunStatus::Failed, Some(&off.scenario.id)));
    env.core.runs.shutdown().await;
}

fn dep(e: &PilotEnv, crate_name: &str) {
    e.core
        .record_dependency_change(&e.project, crate_name, Some("cargo"), &e.head)
        .unwrap();
}

fn mig(e: &PilotEnv, sql: &str) {
    let p = [sql.to_owned()];
    e.core
        .mark_features_at_risk_for_change(&e.project, &p, &[], &[])
        .unwrap();
}

#[tokio::test]
async fn scenario_2_real_production_callers_emit_deduplicated_jobs_and_respect_holds() {
    let env = PilotEnv::open_with(true, false, |r| Arc::new(PilotDriver(r))).await;
    let dec_req: RecordDecisionRequest = j(json!({
        "domain": "auth", "settingKey": "session", "title": "Session policy", "ruleSummary": "Keep session binding",
        "choiceKind": "preserve", "sourceKind": "person_direct", "originRevision": env.head
    }));
    let dec = env
        .core
        .crew_record_decision(&env.project, dec_req)
        .unwrap();
    let task =
        crate::crew::counterexamples::test_support::crew_task(&env.core, &env.thread_id, "fix");
    let st = &env.core.store;
    st.add_crew_merge(&fixtures::merge_record(&task, "/repo", "main", "fix"))
        .unwrap();
    st.link_merge_to_project_for_test(&env.project, &task)
        .unwrap();
    st.insert_escape_for_test(
        "esc-prod-1",
        &env.project,
        &task,
        "revert",
        "possible",
        "rev",
    )
    .unwrap();

    dep(&env, "serde");
    mig(&env, "crates/orbyn-store/src/sql/153_test.sql");
    assert!(env.jobs().is_empty());

    let all = [
        Wf::FutureStateSimulator,
        Wf::IntentDebugger,
        Wf::BugImmunity,
        Wf::ComplexityReduction,
        Wf::Counterexamples,
    ];
    policy(&env, Mode::Autonomous, &all, 4, None);
    let ev: AttachDecisionEvidenceRequest = j(json!({
        "checkId": "test:session", "checkKind": "project_test", "testedRevision": env.head,
        "configDigest": "cfg-1", "result": "fail", "evidenceUri": "ci://fail/1"
    }));
    let esc: EscapeDecide = j(json!({ "project": env.project, "seen": { "state": "possible" } }));
    for _ in 0..2 {
        dep(&env, "tokio");
        mig(&env, "crates/orbyn-store/src/sql/154_mig.sql");
        env.core
            .crew_attach_decision_evidence(&env.project, &dec.id, ev.clone())
            .unwrap();
        env.core.crew_escape_confirm("esc-prod-1", &esc).unwrap();
    }
    let cnt = (
        wf_count(&env, Wf::IntentDebugger),
        wf_count(&env, Wf::FutureStateSimulator),
        wf_count(&env, Wf::BugImmunity),
    );
    assert_eq!(cnt, (2, 1, 1));
    assert!(env.jobs().iter().all(|x| x.status == JobSt::Queued));

    env.core
        .pause_autonomous_maintenance(&env.project, true, "person")
        .unwrap();
    let n = env.jobs().len();
    dep(&env, "axum");
    assert_eq!(env.jobs().len(), n);
    env.core
        .revoke_autonomous_maintenance(&env.project, "person")
        .unwrap();
    mig(&env, "crates/orbyn-store/src/sql/155_rev.sql");
    assert_eq!(env.jobs().len(), n);
    env.core.runs.shutdown().await;
}

enum ContMode {
    Ok,
    NoRunner,
    RunnerErr,
    HoldResume,
}

async fn run_cont_case(mode: ContMode) {
    let ms = Some(Duration::from_millis(50));
    let env = PilotEnv::open_with_watch(true, false, ms, |r| Arc::new(PilotDriver(r))).await;
    let d: ScenarioDraft =
        j(json!({ "title": "Continuous", "spec": spec("reviewsSwitchIdentity") }));
    let (c, p) = (&env.core, &env.project);
    c.crew_counterexample_create(p, d, true).unwrap();
    if matches!(mode, ContMode::NoRunner) {
        c.set_counterexample_runner_for_test(None);
    }
    env.runner
        .fail_err
        .store(matches!(mode, ContMode::RunnerErr), Ordering::SeqCst);
    let q = ProviderHoldReason::QuotaExhausted;
    let hold_id = matches!(mode, ContMode::HoldResume).then(|| {
        c.crew_record_provider_hold(p, "alpha", "default", q, "2099-01-01T00:00:00Z")
            .unwrap()
            .id
    });
    policy(&env, Mode::Continuous, &[Wf::Counterexamples], 4, None);
    let stop = CancellationToken::new();
    let (bg, t) = (c.clone(), stop.clone());
    let h = tokio::spawn(async move { bg.run_crew_background_listeners(t).await });
    let r = &env;
    let ws = |st, rcpt| async move { wait_until(|| has_sched(r, st, rcpt), "sched").await };
    let wp = || async {
        wait_until(
            || has_run(&env, RunStatus::Passed, None) && has_sched(&env, JobSt::Completed, true),
            "pass",
        )
        .await;
    };
    match mode {
        ContMode::Ok => {
            wp().await;
            let audits = c.store.list_audit(None, 50).unwrap();
            assert!(
                audits
                    .iter()
                    .any(|a| a.action == "crew.maintenance.continuous_tick" && a.target == *p)
            );
        }
        ContMode::NoRunner => {
            ws(JobSt::Blocked, false).await;
            assert!(env.jobs().iter().all(|x| x.status != JobSt::Completed));
        }
        ContMode::RunnerErr => {
            ws(JobSt::Blocked, false).await;
            assert!(env.jobs().iter().any(|job| {
                job.trigger_origin == "scheduled_revalidation"
                    && job.status == JobSt::Blocked
                    && !job.receipt_confirmed
                    && job.spent_time_secs >= 1
            }));
            let aud = c.store.list_audit(None, 20).unwrap();
            let hit = aud
                .iter()
                .find(|a| a.action == "crew.maintenance.continuous_tick")
                .unwrap();
            let b: i64 = hit.detail["scheduleBucket"]
                .as_str()
                .unwrap()
                .trim_start_matches("continuous:")
                .parse()
                .unwrap();
            c.crew_background_autonomous_maintenance_tick(b + 1, &stop)
                .await;
            c.crew_background_autonomous_maintenance_tick(b + 2, &stop)
                .await;
            assert_eq!(runs(&env).len(), 1);
        }
        ContMode::HoldResume => {
            ws(JobSt::Deferred, false).await;
            c.crew_clear_provider_hold(p, &hold_id.unwrap()).unwrap();
            wp().await;
        }
    }
    stop.cancel();
    h.await.unwrap().unwrap();
    c.runs.shutdown().await;
}

#[tokio::test]
async fn scenario_3_real_background_listeners_continuous_blocked_and_quota_resume() {
    for mode in [
        ContMode::Ok,
        ContMode::NoRunner,
        ContMode::RunnerErr,
        ContMode::HoldResume,
    ] {
        run_cont_case(mode).await;
    }
    // Deterministic now_unix honors quiet hours.
    let env = PilotEnv::open_with(true, false, |r| Arc::new(PilotDriver(r))).await;
    let d: ScenarioDraft = j(json!({ "title": "QH", "spec": spec("reviewsSwitchIdentity") }));
    env.core
        .crew_counterexample_create(&env.project, d, true)
        .unwrap();
    policy(
        &env,
        Mode::Continuous,
        &[Wf::Counterexamples],
        4,
        Some((13, 15)),
    );
    let stop = CancellationToken::new();
    env.core
        .crew_background_autonomous_maintenance_tick(14 * 3600, &stop)
        .await;
    assert!(has_sched(&env, JobSt::Deferred, false));
    let tick = || {
        env.core
            .crew_background_autonomous_maintenance_tick(16 * 3600, &stop)
    };
    tokio::join!(tick(), tick());
    assert_eq!(runs(&env).len(), 1);
    assert!(has_sched(&env, JobSt::Completed, true));
    env.core.runs.shutdown().await;
}
