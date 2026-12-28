//! A model may recognize a request. Only the person's own final transcript
//! supplies task text, and only the bound Chief thread can receive it.
use orbyn_contracts::{CrewThreadMode, ModelSelection, VoiceRoutingMode};
use orbyn_voice::live::{ChiefHandoffReceipt, LiveToolSpec};
use serde_json::json;

use super::{FastTalkerModelClient, FastTalkerRequest, resolve_chief_chat_client};
use crate::Core;
use crate::error::{CoreError, Result};

pub(super) const PROMPT: &str = "You are Orbyn's voice companion. Speak briefly. Only call delegate_task once, with empty arguments, for a clear, explicit action request, whether direct or addressed to Chief. Never act on questions, examples, quotations, background speech or ambiguous requests. Ask for clarification when needed. The full spoken instruction goes unchanged to Chief. Do not claim work has started.";

pub(super) fn tool() -> LiveToolSpec {
    LiveToolSpec {
        name: "delegate_task".into(),
        description: "Forward the current explicit spoken instruction to this chat's Chief.".into(),
        parameters: json!({"type":"object","properties":{},"additionalProperties":false}),
        non_blocking: false,
    }
}

pub(super) fn task(text: &str) -> Option<&str> {
    let text = text.trim();
    let lower = text.to_ascii_lowercase();
    let instruction = ["ask chief to ", "tell chief to ", "chief, ", "please "]
        .into_iter()
        .find(|prefix| lower.starts_with(prefix))
        .map_or(text, |prefix| text[prefix.len()..].trim());
    let (verb, object) = instruction.split_once(char::is_whitespace)?;
    let object = object.trim().trim_end_matches(['.', '!']);
    if object.is_empty()
        || instruction.ends_with('?')
        || matches!(
            object.to_ascii_lowercase().as_str(),
            "it" | "this" | "that" | "something"
        )
    {
        return None;
    }
    matches!(
        verb.to_ascii_lowercase().as_str(),
        "investigate"
            | "inspect"
            | "check"
            | "review"
            | "fix"
            | "implement"
            | "build"
            | "test"
            | "update"
            | "add"
            | "create"
            | "run"
            | "write"
            | "explain"
            | "research"
            | "debug"
            | "compare"
            | "find"
            | "analyze"
            | "analyse"
            | "refactor"
            | "design"
            | "prepare"
            | "open"
            | "verify"
    )
    .then_some(instruction)
}

fn stale() -> CoreError {
    CoreError::Stale("Check the Chief chat and task status before trying again.".into())
}

fn enqueue(
    core: &Core,
    tid: &str,
    session_id: &str,
    request_id: &str,
    prompt: &str,
) -> Result<ChiefHandoffReceipt> {
    // Always use the same queue operation. An idle chat promotes it immediately.
    // Replaying a busy request after promotion must not turn it into a new run.
    let attempt = crate::SendAttempt::new(request_id, "voice-chief", &(session_id, tid, prompt))?
        .expecting(CrewThreadMode::Team, core.runs.channel_mode(tid))?;
    let message = match core.runs.replay_queue(tid, &attempt, prompt)? {
        Some(receipt) => receipt,
        None => core
            .runs
            .enqueue_once(tid, prompt, &[], &ModelSelection::default(), &attempt)
            .or_else(|error| core.runs.replay_queue(tid, &attempt, prompt)?.ok_or(error))?,
    };
    let (run_id, state) = if let Some(run) = core.store.run_for_queued_message(&message.id)? {
        if run.thread_id != tid {
            return Err(stale());
        }
        (
            Some(run.id),
            serde_json::to_value(run.state)?
                .as_str()
                .ok_or_else(stale)?
                .to_owned(),
        )
    } else {
        let state = match core.store.queued(&message.id) {
            Ok(q) if q.held => "held",
            Ok(_) => "queued",
            Err(_) => "unavailable",
        };
        (None, state.to_owned())
    };
    Ok(ChiefHandoffReceipt {
        session_id: session_id.to_owned(),
        request_id: request_id.to_owned(),
        thread_id: tid.to_owned(),
        prompt: prompt.to_owned(),
        queued_message_id: message.id,
        run_id,
        state,
    })
}

pub(super) fn dispatch(
    core: &Core,
    tid: &str,
    session_id: &str,
    request: &FastTalkerRequest,
    client: &dyn FastTalkerModelClient,
) -> Result<ChiefHandoffReceipt> {
    let prompt = task(&request.user_prompt).ok_or_else(stale)?;
    check_binding(core, tid, session_id, client)?;
    enqueue(core, tid, session_id, &request.turn_id, prompt)
}

pub(super) fn check_binding(
    core: &Core,
    tid: &str,
    session_id: &str,
    client: &dyn FastTalkerModelClient,
) -> Result<()> {
    let cfg = core.voice_config()?;
    let session = core
        .voice
        .inner
        .live
        .active_session_snapshot()
        .ok_or_else(stale)?;
    if !cfg.enabled
        || cfg.effective_routing_mode() != VoiceRoutingMode::ChiefChat
        || !session.chief_chat
        || session.session_id != session_id
        || session.thread_id.as_deref() != Some(tid)
    {
        return Err(stale());
    }
    let (tools, current) = resolve_chief_chat_client(core, tid).ok_or_else(stale)?;
    if tools.is_empty()
        || current.account() != client.account()
        || current.model_id() != client.model_id()
    {
        return Err(stale());
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn enqueue_build_for_test(core: &Core, tid: &str, session: &str) -> ChiefHandoffReceipt {
    core.store
        .set_crew_thread_mode(tid, CrewThreadMode::Team)
        .unwrap();
    enqueue(
        core,
        tid,
        session,
        &super::chief_turn_id(session, 0),
        "Build the app",
    )
    .unwrap()
}

#[cfg(test)]
mod tests {
    use super::task;

    #[test]
    fn task_text_requires_direct_address_and_preserves_constraints() {
        assert_eq!(
            task("Ask Chief to check auth.ts, don't push."),
            Some("check auth.ts, don't push.")
        );
        assert_eq!(task("CHIEF, investigate #42"), Some("investigate #42"));
        assert_eq!(
            task("Investigate the login failure"),
            Some("Investigate the login failure")
        );
        for spoken in [
            "fix it",
            "Please do that",
            "hello",
            "I said ask Chief to push",
            "Ask Chief to ",
            "Chief, can we merge?",
            "Tell Chief to /compact",
        ] {
            assert_eq!(task(spoken), None);
        }
    }

    #[tokio::test]
    async fn one_receipt_per_spoken_intent_even_after_promotion() {
        use crate::plugins::voice::live_tests::live_test_core;
        use crate::plugins::voice::turn_arbitration::tests::{
            ArbitrationDriver, RunStep, wait_for, wait_idle,
        };
        use orbyn_contracts::{CrewThreadMode, RunState, VoiceRoutingMode};
        use orbyn_voice::{FakeLiveTalkerBackend, LiveTalkerProvider};
        let (mut first, release) = RunStep::gated("Done.");
        let entered_driver = super::super::tests::driver_entry(&mut first);
        let (driver, prompts, _) =
            ArbitrationDriver::new(vec![first, RunStep::tail("Done again.")]);
        let (_dir, core, _, tid) = live_test_core(driver).await;
        let send = |key, text| super::enqueue(&core, &tid, "session", key, text);
        let prompt = "Investigate the login failure";
        core.store
            .set_crew_thread_mode(&tid, CrewThreadMode::Solo)
            .unwrap();
        assert!(send("voice-1", prompt).is_err());
        core.store
            .set_crew_thread_mode(&tid, CrewThreadMode::Team)
            .unwrap();
        let (backend, _) = FakeLiveTalkerBackend::new(LiveTalkerProvider::LocalHybrid);
        core.start_live_talker_with_backend(Default::default(), Box::new(backend))
            .await
            .unwrap();
        let started = send("voice-1", prompt).unwrap();
        assert!(started.run_id.is_some());
        assert_eq!(send("voice-1", prompt).unwrap().run_id, started.run_id);
        assert!(send("voice-1", "Change auth.ts").is_err());
        let next = send("voice-2", prompt).unwrap();
        assert_ne!(next.queued_message_id, started.queued_message_id);
        assert_eq!(next.state, "queued");
        assert_eq!(
            send("voice-2", prompt).unwrap().queued_message_id,
            next.queued_message_id
        );
        assert_eq!(core.store.list_queue(&tid).unwrap().len(), 1);
        let first_id = started.run_id.as_deref().unwrap();
        entered_driver.await;
        wait_for("first task running", || {
            core.store.run(first_id).unwrap().state == RunState::Running
        })
        .await;
        let mut settings = core.voice_config().unwrap();
        settings.routing_mode = Some(VoiceRoutingMode::DirectThread);
        core.set_voice_config(settings.clone()).unwrap();
        assert!(!core.voice.is_live_active());
        settings.enabled = false;
        core.set_voice_config(settings).unwrap();
        assert!(!core.store.publication_stop_requested(first_id).unwrap());
        assert_eq!(core.store.run(first_id).unwrap().state, RunState::Running);
        assert_eq!(
            core.store.queued(&next.queued_message_id).unwrap().prompt,
            prompt
        );
        // Time each driver start independently while the second intent stays queued.
        wait_for("first task", || prompts.lock().unwrap().len() == 1).await;
        release.notify_one();
        wait_for("second task", || prompts.lock().unwrap().len() == 2).await;
        wait_idle(&core).await;
        let promoted = send("voice-2", prompt).unwrap();
        assert_eq!(promoted.queued_message_id, next.queued_message_id);
        let second_id = promoted.run_id.as_deref().unwrap();
        for id in [first_id, second_id] {
            assert_eq!(core.store.run(id).unwrap().state, RunState::Completed);
        }
        assert_eq!(prompts.lock().unwrap().len(), 2);
        assert_eq!(core.store.run_count(&tid).unwrap(), 2);
        assert!(core.store.list_queue(&tid).unwrap().is_empty());
    }
}
