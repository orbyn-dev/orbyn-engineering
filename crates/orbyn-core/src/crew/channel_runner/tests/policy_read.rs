//! P0 read projection at the channel/session boundary: policy, effective turns and stop codes.

use orbyn_contracts::{
    BotEffort, CrewExecutionPolicy, CrewStopCode, DelegationOrigin, ProjectCrewProfile, RunState,
};

use super::e2_stall::{bot, channel_fixture};
use super::{test_bot, test_profile};
use crate::crew::channel_runner::{ChannelRunRegistry, LastLaunchTurns};
use crate::store::Admission;

async fn fixture_with_profile() -> super::e2_stall::ChannelFixture {
    let f = channel_fixture(DelegationOrigin::ChiefOfStaff, "running").await;
    let mut profile = test_profile(&f.project, test_bot(BotEffort::Default));
    // Explicit finite channel run; test_profile already pins finite, keep this explicit so the
    // finite window assertions are independent of the new-profile continuous default.
    profile.execution_policy = Some(CrewExecutionPolicy::default());
    f.core
        .crew_save_project_profile(&f.project, profile)
        .await
        .unwrap();
    f
}

#[tokio::test]
async fn session_and_bots_project_policy_live_turns_and_turn_budget_stop() {
    let f = fixture_with_profile().await;
    // Live launch: 19 prior turns + step 2 => effective 20 (the observe formula).
    {
        let mut reg = f.core.crew.channel_runs.lock().unwrap();
        let entry = reg.active_by_child.get_mut(&f.worker).unwrap();
        entry.turns_used = 19;
        entry.step_count = 2;
    }
    let view = f.core.crew_thread_session(&f.parent).await.unwrap();
    let policy = view.policy.clone().expect("project policy read");
    assert_eq!(policy.effective_policy, CrewExecutionPolicy::default());
    assert!(!policy.fallback);
    assert_eq!(policy.turn_budget, 20);
    assert_eq!(policy.chief_wake_ceiling, 20);
    // Explicit finite save stays finite (the fixture saves explicit finite); legacy-omission
    // and new-profile continuous defaults are covered by profile/policy_read tests.
    assert_eq!(policy.saved_policy, Some(CrewExecutionPolicy::default()));
    let worker = view
        .workers
        .iter()
        .find(|w| w.bot_id == "builder")
        .expect("builder worker");
    assert_eq!(worker.turns_used, Some(20), "turns_used + step_count - 1");
    assert_eq!(
        worker.policy, view.policy,
        "live launch matches current profile"
    );
    assert_eq!(worker.stop_code, None);
    let bots = f.core.crew_thread_bots(&f.parent).unwrap();
    assert_eq!(
        bots.policy, view.policy,
        "bots response carries the same policy read"
    );
    assert_eq!(bots.goal_status, None, "no goal on this thread");

    // Hit at the limit while still live: TurnBudget comes from the launch hit flag even before
    // any paused label exists.
    {
        let mut reg = f.core.crew.channel_runs.lock().unwrap();
        reg.active_by_child
            .get_mut(&f.worker)
            .unwrap()
            .turn_budget_hit = true;
    }
    let live_hit = f.core.crew_thread_session(&f.parent).await.unwrap();
    let worker = live_hit
        .workers
        .iter()
        .find(|w| w.bot_id == "builder")
        .unwrap();
    assert_eq!(worker.turns_used, Some(20));
    assert_eq!(worker.stop_code, Some(CrewStopCode::TurnBudget));
    assert_eq!(worker.policy, live_hit.policy);

    // Paused at the limit: active entry is gone after run end; the bounded retained snapshot
    // keeps policy + effective 20 + hit, while the exact label is the closed stop code.
    {
        let mut reg = f.core.crew.channel_runs.lock().unwrap();
        reg.active_by_child.remove(&f.worker);
        reg.retain_last_launch_turns(
            &f.task,
            LastLaunchTurns {
                execution_policy: CrewExecutionPolicy::default(),
                turn_budget: 20,
                turns_used: 20,
                turn_budget_hit: true,
            },
        );
    }
    f.core.crew.channels.pause_bot_task(
        &f.parent,
        "builder",
        &f.task,
        "Stopped · turn budget".into(),
        None,
        None,
    );
    assert_eq!(bot(&f).status_label, "Stopped · turn budget");
    let paused = f.core.crew_thread_session(&f.parent).await.unwrap();
    let worker = paused
        .workers
        .iter()
        .find(|w| w.bot_id == "builder")
        .expect("paused worker");
    assert_eq!(
        worker.turns_used,
        Some(20),
        "retained launch snapshot, not window counter"
    );
    assert_eq!(worker.stop_code, Some(CrewStopCode::TurnBudget));
    assert_eq!(
        worker.policy, paused.policy,
        "retained launch matches current profile"
    );
    assert_eq!(
        paused.policy.as_ref().map(|p| p.turn_budget),
        Some(20),
        "S2 can read M from the session policy for paused rows"
    );
    f.core.runs.shutdown().await;
}

/// A profile saved with an unsupported policy preserves it and reports the finite fallback;
/// a mid-run edit hides the worker-level policy (launch snapshot no longer matches) while the
/// session/bots policy stays the current project read.
#[tokio::test]
async fn unsupported_saved_policy_falls_back_and_mid_run_edit_hides_worker_policy() {
    let f = channel_fixture(DelegationOrigin::ChiefOfStaff, "running").await;
    let unknown_policy = serde_json::from_value(serde_json::json!({
        "version": 2,
        "mode": "adaptive"
    }))
    .unwrap();
    // Save an explicit supported finite profile through the public API, then persist an
    // unsupported record through the store row (save validation rejects unknown modes; the read
    // must preserve them).
    let mut supported = test_profile(&f.project, test_bot(BotEffort::Default));
    supported.execution_policy = Some(CrewExecutionPolicy::default());
    f.core
        .crew_save_project_profile(&f.project, supported)
        .await
        .unwrap();
    let mut stored: ProjectCrewProfile = f
        .core
        .store
        .project_crew_profile(&f.project)
        .unwrap()
        .expect("saved profile");
    stored.execution_policy = Some(unknown_policy);
    f.core
        .store
        .save_project_crew_profile(&stored, "test")
        .unwrap();
    let view = f.core.crew_thread_session(&f.parent).await.unwrap();
    let policy = view.policy.clone().expect("policy read");
    assert!(
        policy.fallback,
        "unsupported saved policy falls back to finite"
    );
    assert_eq!(policy.effective_policy, CrewExecutionPolicy::default());
    assert_eq!(policy.saved_policy.as_ref().map(|p| p.version), Some(2));
    // The live launch's effective policy/turn budget equal the current effective read, so the
    // worker carries the same read (saved unknown + fallback true included); saved/fallback are
    // current profile facts, effective/turn budget are launch facts.
    let worker = view.workers.iter().find(|w| w.bot_id == "builder").unwrap();
    assert_eq!(worker.policy, view.policy);
    assert!(worker.policy.as_ref().is_some_and(|p| p.fallback));
    f.core.runs.shutdown().await;
}

/// Real run end at the turn-budget limit retains the launch snapshot: the paused row shows the
/// launch policy, effective 20 of 20 and TurnBudget; after a simulated restart (registry empty)
/// the launch facts are honestly absent while the closed label still gives TurnBudget.
#[tokio::test]
async fn run_end_at_turn_budget_retains_snapshot_and_restart_is_unknown() {
    let f = fixture_with_profile().await;
    let run = f
        .core
        .store
        .admit_run(Admission {
            thread_id: &f.worker,
            prompt: "bot work",
            actor: "crew",
        })
        .unwrap();
    f.core
        .store
        .finish_run(&run.id, RunState::Completed, None)
        .unwrap();
    {
        let mut reg = f.core.crew.channel_runs.lock().unwrap();
        let entry = reg.active_by_child.get_mut(&f.worker).unwrap();
        entry.turns_used = 19;
        entry.step_count = 2;
        entry.turn_budget_hit = true;
    }
    f.core.crew_channel_run_ended(&f.worker, &run.id).await;
    assert_eq!(bot(&f).status_label, "Stopped · turn budget");

    let paused = f.core.crew_thread_session(&f.parent).await.unwrap();
    let worker = paused
        .workers
        .iter()
        .find(|w| w.bot_id == "builder")
        .expect("paused worker");
    assert_eq!(worker.status_label, "Stopped · turn budget");
    assert_eq!(
        worker.turns_used,
        Some(20),
        "effective 20 of 20 from the retained snapshot"
    );
    assert_eq!(worker.stop_code, Some(CrewStopCode::TurnBudget));
    assert_eq!(
        worker.policy, paused.policy,
        "launch effective/turn budget match current profile"
    );

    // Simulated process restart: in-memory launch/stall registries are gone; the closed status
    // label still classifies the stop, but launch facts stay Unknown.
    {
        let mut reg = f.core.crew.channel_runs.lock().unwrap();
        reg.last_launch_turns.clear();
        reg.stall_episodes.clear();
    }
    let restarted = f.core.crew_thread_session(&f.parent).await.unwrap();
    let worker = restarted
        .workers
        .iter()
        .find(|w| w.bot_id == "builder")
        .expect("paused worker after restart");
    assert_eq!(worker.policy, None, "no launch snapshot after restart");
    assert_eq!(
        worker.turns_used, None,
        "unknown after restart, never a window counter"
    );
    assert_eq!(
        worker.stop_code,
        Some(CrewStopCode::TurnBudget),
        "closed label"
    );
    assert!(
        restarted.policy.is_some(),
        "project policy is still readable"
    );
    f.core.runs.shutdown().await;
}

#[test]
fn retained_launch_snapshots_are_bounded_replaceable_and_clearable() {
    let mut reg = ChannelRunRegistry::default();
    let snap = |turns| LastLaunchTurns {
        execution_policy: CrewExecutionPolicy::default(),
        turn_budget: 20,
        turns_used: turns,
        turn_budget_hit: false,
    };
    for n in 0..260 {
        reg.retain_last_launch_turns(&format!("task-{n:03}"), snap(n));
    }
    assert_eq!(reg.last_launch_turns.len(), 256, "bounded to 256 entries");
    assert!(
        reg.last_launch_turns("task-000").is_none(),
        "oldest deterministic key evicted"
    );
    assert!(reg.last_launch_turns("task-259").is_some());
    reg.retain_last_launch_turns("task-259", snap(99));
    assert_eq!(
        reg.last_launch_turns.len(),
        256,
        "replacing an existing task does not grow"
    );
    assert_eq!(reg.last_launch_turns("task-259").unwrap().turns_used, 99);
    reg.clear_last_launch_turns("task-259");
    assert!(
        reg.last_launch_turns("task-259").is_none(),
        "cleared on relaunch"
    );
    assert_eq!(reg.last_launch_turns.len(), 255);
}
