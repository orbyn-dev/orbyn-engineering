//! Spoken controls target a server-issued receipt, never a model-supplied run ID.
use orbyn_contracts::RunState;
use orbyn_voice::live::ChiefHandoffReceipt;

use super::{FastTalkerModelClient, handoff};
use crate::Core;
use crate::error::{CoreError, Result};

#[derive(Debug, PartialEq)]
pub(super) enum Action<'a> {
    Status,
    Cancel,
    CancelBuild,
    Clarify,
    Correct(&'a str),
}

pub(super) fn parse<'a>(
    text: &'a str,
    receipt: Option<&ChiefHandoffReceipt>,
    generation: u64,
) -> Option<Action<'a>> {
    let command = text.trim().trim_end_matches(['.', '!']).trim();
    let lower = command.to_ascii_lowercase();
    let command = lower.strip_prefix("please ").unwrap_or(&lower);
    if matches!(
        command.trim_end_matches('?'),
        "task status"
            | "what's the status"
            | "what is the task status"
            | "what's the task status"
            | "how's the task going"
            | "how is the task going"
            | "how is that task going"
            | "what's running"
            | "what is running"
            | "what's waiting for approval"
    ) {
        return Some(Action::Status);
    }
    if matches!(
        command,
        "cancel that task"
            | "cancel the task"
            | "cancel the last task"
            | "stop that task"
            | "stop the last task"
            | "cancel the current task"
    ) {
        return Some(Action::Cancel);
    }
    if command == "cancel the build" {
        return Some(Action::CancelBuild);
    }
    let explicit = command.strip_prefix("correct the task to ");
    let correction = command
        .strip_prefix("actually, i meant ")
        .or_else(|| command.strip_prefix("actually i meant "))
        .or(explicit)?
        .trim();
    if correction.is_empty() || correction.ends_with('?') || correction.starts_with('/') {
        return None;
    }
    // Each final turn and playback interruption advances the router generation,
    // including aborted turns that never made it into conversation history.
    if explicit.is_none()
        && !receipt.is_some_and(|r| {
            generation.checked_sub(1).is_some_and(|previous| {
                r.request_id == super::chief_turn_id(&r.session_id, previous)
            })
        })
    {
        return Some(Action::Clarify);
    }
    Some(Action::Correct(text.trim()))
}

const WHICH_BUILD: &str = "Which build should I cancel? Select it in the Chief chat.";
const UNAVAILABLE: &str = "I can't confirm a task for this call. Check the Chief chat.";
const UNCHANGED: &str = "That task isn't running. I haven't changed anything.";

pub(super) fn apply(
    core: &Core,
    tid: &str,
    session_id: &str,
    client: &dyn FastTalkerModelClient,
    receipt: Option<&mut ChiefHandoffReceipt>,
    action: Action<'_>,
) -> &'static str {
    if action == Action::Clarify {
        return "Did you mean to correct the task or our conversation?";
    }
    let Some(receipt) = receipt else {
        return if action == Action::CancelBuild {
            WHICH_BUILD
        } else {
            UNAVAILABLE
        };
    };
    if receipt.session_id != session_id
        || receipt.thread_id != tid
        || handoff::check_binding(core, tid, session_id, client).is_err()
    {
        return UNAVAILABLE;
    }
    apply_bound(core, receipt, action).unwrap_or(UNAVAILABLE)
}

/// Read-only reconciliation uses the same admission checks as spoken commands.
pub(in crate::plugins::voice) fn refresh(core: &Core, receipt: &mut ChiefHandoffReceipt) {
    if apply_bound(core, receipt, Action::Status).is_err() {
        receipt.run_id = None;
        receipt.state = "unavailable".into();
    }
}

fn apply_bound(
    core: &Core,
    receipt: &mut ChiefHandoffReceipt,
    action: Action<'_>,
) -> Result<&'static str> {
    let tid = &receipt.thread_id;
    let run = match receipt.run_id.as_deref() {
        Some(id) => core.store.run(id)?,
        None => match core
            .store
            .run_for_queued_message(&receipt.queued_message_id)?
        {
            Some(promoted) => promoted,
            None => match core.store.queued(&receipt.queued_message_id) {
                // Promotion can commit in between the two store reads.
                Err(CoreError::NotFound(_)) => core
                    .store
                    .run_for_queued_message(&receipt.queued_message_id)?
                    .ok_or_else(|| CoreError::Stale("The queued task was removed.".into()))?,
                Err(error) => return Err(error),
                Ok(message) => {
                    if message.thread_id != *tid || message.prompt != receipt.prompt {
                        return Err(CoreError::Stale("The original instruction changed.".into()));
                    }
                    receipt.state = if message.held { "held" } else { "queued" }.into();
                    return Ok(if action == Action::CancelBuild {
                        WHICH_BUILD
                    } else if action != Action::Status {
                        UNCHANGED
                    } else if message.held {
                        "The task is on hold in the Chief chat."
                    } else {
                        "The task is queued in the Chief chat."
                    });
                }
            },
        },
    };
    if run.thread_id != *tid {
        return Err(CoreError::Stale("The task destination changed.".into()));
    }
    // Editing a queued message keeps its queue ID. Only the original
    // admission message proves this run still represents the spoken task.
    if !core
        .store
        .run_messages(&run.id, 1)?
        .first()
        .is_some_and(|first| {
            first.role == "user"
                && first.message_id == format!("{}:prompt", run.id)
                && first.text == receipt.prompt
        })
    {
        return Err(CoreError::Stale("The original instruction changed.".into()));
    }
    receipt.run_id = Some(run.id.clone());
    receipt.state = serde_json::to_value(run.state)?
        .as_str()
        .ok_or_else(|| CoreError::Invalid("Unknown task state.".into()))?
        .to_owned();
    if action == Action::Status {
        return Ok(match run.state {
            RunState::Admitted | RunState::Starting => "Chief is starting the task.",
            RunState::Running => "The task is running.",
            RunState::AwaitingApproval => "The task is waiting for your approval in chat.",
            RunState::Completed => "The Chief turn completed. Check chat for any delegated work.",
            RunState::Cancelled => "The task was cancelled.",
            RunState::Failed => "The task failed. Check the Chief chat for details.",
            RunState::Interrupted => "The task was interrupted.",
        });
    }
    if run.state.is_terminal()
        || core
            .store
            .thread(tid)?
            .active_run
            .is_none_or(|active| active.id != run.id)
    {
        return Ok(if action == Action::CancelBuild {
            WHICH_BUILD
        } else {
            UNCHANGED
        });
    }
    match action {
        Action::Cancel | Action::CancelBuild => {
            if action == Action::CancelBuild {
                let prompt = receipt
                    .prompt
                    .trim_end_matches(['.', '!'])
                    .to_ascii_lowercase();
                if !matches!(
                    prompt.as_str(),
                    "build the app"
                        | "build the project"
                        | "build the application"
                        | "run the build"
                        | "run a build"
                ) || !core
                    .runs
                    .cancel_if_original_prompt(tid, &run.id, &receipt.prompt)?
                {
                    return Ok(WHICH_BUILD);
                }
            } else {
                core.runs.cancel(&run.id)?;
            }
            Ok("I requested cancellation of that task.")
        }
        Action::Correct(_) if run.state == RunState::AwaitingApproval => {
            Ok("The task is waiting for your approval in chat.")
        }
        Action::Correct(prompt) => {
            if core
                .runs
                .steer_live_for(tid, Some(&run.id), prompt, "user", |_| {})?
            {
                core.note_crew_human_message(tid);
                Ok("I sent the correction to the running task.")
            } else {
                Ok("I couldn't deliver that correction. Check the Chief chat.")
            }
        }
        Action::Status | Action::Clarify => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::voice::live_tests::live_test_core;
    use crate::plugins::voice::turn_arbitration::tests::{
        ArbitrationDriver, RunStep, wait_for, wait_idle,
    };
    use std::sync::{Arc, Mutex};

    // Real workspace preparation precedes start_run. Arm the notification before
    // admission: notify_waiters can fire before the test first polls this future.
    // Driver entry is not Running; keep the separate state checks below.
    fn observe_start(step: &mut RunStep) -> impl Future<Output = ()> + use<> {
        let signal = Arc::new(tokio::sync::Notify::new());
        step.start_entered = Some(signal.clone());
        let entered = signal.notified_owned();
        async move {
            tokio::time::timeout(std::time::Duration::from_secs(90), entered)
                .await
                .expect("voice fixture did not reach the gated driver");
        }
    }

    #[test]
    fn playback_and_negated_speech_never_cancel_a_task() {
        for text in [
            "stop talking",
            "cancel",
            "don't cancel that task",
            "cancel that task?",
            "cancel that task and run tests",
            "don't cancel the build",
            "cancel the build?",
            "cancel the build and deploy",
            "approve",
            "Actually, I meant   /approve",
        ] {
            assert_eq!(parse(text, None, 1), None);
        }
        assert_eq!(parse("Cancel that task.", None, 1), Some(Action::Cancel));
        assert_eq!(
            parse("How is the task going?", None, 1),
            Some(Action::Status)
        );
        let correction = "Actually, I meant staging";
        assert_eq!(parse(correction, None, 1), Some(Action::Clarify));
    }

    #[tokio::test]
    async fn edited_queue_promotion_rejects_spoken_cancellation_and_steering() {
        let (mut first, release) = RunStep::gated("First finished.");
        let started = observe_start(&mut first);
        let (mut second, finish) = RunStep::gated("Edited task finished.");
        let steers = Arc::new(Mutex::new(Vec::new()));
        second.steerable = true;
        second.steers_out = Some(steers.clone());
        let (driver, prompts, _) = ArbitrationDriver::new(vec![first, second]);
        let (_dir, core, _, tid) = live_test_core(driver).await;
        core.runs.admit(&tid, "Busy", "user").unwrap();
        let item = core.runs.enqueue(&tid, "Check login", &[]).unwrap();
        core.store.edit_queued(&item.id, "Different task").unwrap();
        let mut receipt = ChiefHandoffReceipt {
            thread_id: tid.clone(),
            session_id: "session".into(),
            request_id: "one".into(),
            prompt: "Check login".into(),
            queued_message_id: item.id,
            run_id: None,
            state: "queued".into(),
        };
        // Observe the gated turn before timing promotion of the edited item.
        started.await;
        assert_eq!(prompts.lock().unwrap().len(), 1);
        release.notify_one();
        let promoted = || {
            core.store
                .run_for_queued_message(&receipt.queued_message_id)
                .unwrap()
        };
        wait_for("edited task", || {
            promoted().is_some_and(|run| run.state == RunState::Running)
        })
        .await;
        let run = promoted().unwrap();
        for id in [None, Some(run.id.clone())] {
            receipt.run_id = id;
            for action in [
                Action::Status,
                Action::Correct("Actually, I meant staging"),
                Action::Cancel,
            ] {
                assert!(matches!(
                    apply_bound(&core, &mut receipt, action),
                    Err(CoreError::Stale(_))
                ));
            }
        }
        refresh(&core, &mut receipt);
        assert_eq!(receipt.state, "unavailable");
        assert!(receipt.run_id.is_none());
        assert_eq!(core.store.run(&run.id).unwrap().state, RunState::Running);
        finish.notify_one();
        wait_idle(&core).await;
        assert!(steers.lock().unwrap().is_empty());
        assert_eq!(core.store.run(&run.id).unwrap().state, RunState::Completed);
    }

    #[tokio::test]
    async fn explicit_correction_after_clarification_steers_only_the_original_build() {
        let (mut build, finish) = RunStep::gated("Built.");
        let steers = Arc::new(Mutex::new(Vec::new()));
        build.steerable = true;
        build.steers_out = Some(steers.clone());
        let (driver, prompts, _) = ArbitrationDriver::new(vec![build]);
        let (_dir, core, _, tid) = live_test_core(driver).await;
        let mut receipt = handoff::enqueue_build_for_test(&core, &tid, "session");
        let id = receipt.run_id.clone().unwrap();
        wait_for("running build", || {
            core.store.run(&id).unwrap().state == RunState::Running
        })
        .await;
        assert_eq!(
            parse("Actually, I meant London.", Some(&receipt), 2),
            Some(Action::Clarify)
        );
        let explicit = "Correct the task to Build iOS.";
        let action = parse(explicit, Some(&receipt), 3).unwrap();
        assert_eq!(
            apply_bound(&core, &mut receipt, action).unwrap(),
            "I sent the correction to the running task."
        );
        wait_for("build correction", || !steers.lock().unwrap().is_empty()).await;
        assert_eq!(receipt.run_id, Some(id));
        assert!(core.store.list_queue(&tid).unwrap().is_empty());
        finish.notify_one();
        wait_idle(&core).await;
        assert_eq!(*steers.lock().unwrap(), [explicit]);
        assert_eq!(prompts.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn cancel_the_build_requires_one_confirmed_build() {
        let (mut build, _gate) = RunStep::gated("Built.");
        let started = observe_start(&mut build);
        let (driver, _, _) = ArbitrationDriver::new(vec![build]);
        let (_dir, core, _, tid) = live_test_core(driver).await;
        let mut receipt = handoff::enqueue_build_for_test(&core, &tid, "session");
        let id = receipt.run_id.clone().unwrap();
        started.await;
        wait_for("active build", || {
            core.store.run(&id).unwrap().state == RunState::Running
        })
        .await;
        let other = core.runs.enqueue(&tid, "Build the project", &[]).unwrap();
        let cancel = parse("Cancel the build", Some(&receipt), 1).unwrap();
        assert_eq!(
            apply_bound(&core, &mut receipt, cancel).unwrap(),
            WHICH_BUILD
        );
        assert_eq!(core.store.run(&id).unwrap().state, RunState::Running);
        core.store.remove_queued(&other.id).unwrap();
        let cancel = parse("Cancel the build", Some(&receipt), 2).unwrap();
        assert_eq!(
            apply_bound(&core, &mut receipt, cancel).unwrap(),
            "I requested cancellation of that task."
        );
        wait_idle(&core).await;
        assert_eq!(core.store.run(&id).unwrap().state, RunState::Cancelled);
    }

    #[tokio::test]
    async fn chat_steer_disarms_named_build_cancellation_but_not_explicit_run_stop() {
        let (mut build, _gate) = RunStep::gated("Built.");
        build.steerable = true;
        let started = observe_start(&mut build);
        let (driver, _, _) = ArbitrationDriver::new(vec![build]);
        let (_dir, core, _, tid) = live_test_core(driver).await;
        let mut receipt = handoff::enqueue_build_for_test(&core, &tid, "session");
        let id = receipt.run_id.clone().unwrap();
        started.await;
        wait_for("active build", || {
            core.store.run(&id).unwrap().state == RunState::Running
        })
        .await;
        let result = core
            .runs
            .steer(&tid, Some("from-chat"), "Review auth instead")
            .unwrap();
        assert!(result.queued_message_id.is_none());
        assert_eq!(
            apply_bound(&core, &mut receipt, Action::CancelBuild).unwrap(),
            WHICH_BUILD
        );
        assert_eq!(core.store.run(&id).unwrap().state, RunState::Running);
        assert_eq!(
            apply_bound(&core, &mut receipt, Action::Cancel).unwrap(),
            "I requested cancellation of that task."
        );
        wait_idle(&core).await;
        assert_eq!(core.store.run(&id).unwrap().state, RunState::Cancelled);
    }

    #[tokio::test]
    async fn controls_follow_one_promotion_and_never_target_its_successor() {
        let (mut first, release) = RunStep::gated("First finished.");
        let steers = Arc::new(Mutex::new(Vec::new()));
        first.steerable = true;
        first.steers_out = Some(steers.clone());
        let (second, _gate) = RunStep::gated("Second finished.");
        let (driver, _, _) = ArbitrationDriver::new(vec![first, second]);
        let (_dir, core, _, tid) = live_test_core(driver).await;
        let item = core.runs.enqueue(&tid, "Build the app", &[]).unwrap();
        let mut receipt = ChiefHandoffReceipt {
            thread_id: tid.clone(),
            session_id: "session".into(),
            request_id: "voice-session-1".into(),
            prompt: "Build the app".into(),
            queued_message_id: item.id,
            run_id: None,
            state: "queued".into(),
        };
        wait_for("first run", || {
            core.store
                .thread(&tid)
                .unwrap()
                .active_run
                .is_some_and(|r| r.state == RunState::Running)
        })
        .await;
        assert_eq!(
            apply_bound(&core, &mut receipt, Action::Status).unwrap(),
            "The task is running."
        );
        let original = receipt.run_id.clone().unwrap();
        let mut tracked = receipt.clone();
        tracked.run_id = None;
        refresh(&core, &mut tracked);
        assert_eq!(tracked.run_id.as_ref(), Some(&original));
        assert_eq!(tracked.state, "running");
        let correction = "Actually, I meant Staging";
        let adjacent = parse(correction, Some(&receipt), 2).unwrap();
        assert_eq!(adjacent, Action::Correct(correction));
        // Interrupted or superseded turns leave a gap even without a saved reply.
        assert_eq!(parse(correction, Some(&receipt), 3), Some(Action::Clarify));
        let explicit = "Correct the task to Build iOS.";
        assert_eq!(
            parse(explicit, Some(&receipt), 4),
            Some(Action::Correct(explicit))
        );
        assert_eq!(
            apply_bound(&core, &mut receipt, adjacent).unwrap(),
            "I sent the correction to the running task."
        );
        wait_for("one correction", || steers.lock().unwrap().len() == 1).await;
        assert_eq!(steers.lock().unwrap()[0], correction);
        assert_eq!(
            apply_bound(&core, &mut receipt, Action::CancelBuild).unwrap(),
            WHICH_BUILD
        );
        assert_eq!(core.store.run(&original).unwrap().state, RunState::Running);
        release.notify_one();
        wait_idle(&core).await;
        let next = core.runs.admit(&tid, "Different task", "user").unwrap();
        wait_for("next run", || {
            core.store.run(&next.id).unwrap().state == RunState::Running
        })
        .await;
        for action in [Action::Correct(correction), Action::Cancel] {
            assert_eq!(apply_bound(&core, &mut receipt, action).unwrap(), UNCHANGED);
        }
        assert!(
            !core
                .runs
                .steer_live_for(&tid, Some(&original), correction, "user", |_| {})
                .unwrap()
        );
        refresh(&core, &mut tracked);
        assert_eq!(tracked.run_id.as_ref(), Some(&original));
        assert_eq!(tracked.state, "completed");
        assert_eq!(core.store.run(&next.id).unwrap().state, RunState::Running);
        assert!(core.store.list_queue(&tid).unwrap().is_empty());
        receipt.thread_id = "unrelated".into();
        receipt.run_id = Some(next.id.clone());
        assert!(apply_bound(&core, &mut receipt, Action::Cancel).is_err());
        receipt.thread_id = tid.clone();
        receipt.prompt = "Different task".into();
        let cancel = parse("Cancel the build.", Some(&receipt), 5).unwrap();
        assert_eq!(
            apply_bound(&core, &mut receipt, cancel).unwrap(),
            WHICH_BUILD
        );
        assert_eq!(core.store.run(&next.id).unwrap().state, RunState::Running);
        assert_eq!(
            apply_bound(&core, &mut receipt, Action::Cancel).unwrap(),
            "I requested cancellation of that task."
        );
        wait_idle(&core).await;
        assert_eq!(core.store.run(&next.id).unwrap().state, RunState::Cancelled);
    }
}
