//! Async TTS sentence drain loop, turn arbitration resolution, and queued-run waiting.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use orbyn_contracts::{AgUiEvent, ComputerMode, RunState, VoiceConfig, VoiceRoutingMode};
use orbyn_voice::live::{LiveTalkerEvent, VoiceTurnNoticeKind};
use orbyn_voice::{FinalTranscript, VoiceEngineKind as PipelineEngineKind};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

#[cfg(test)]
use super::super::fast_talker::FastTalkerModelClient;
use super::super::fast_talker::{FastTalkerBrain, FastTalkerOutcome, resolve_fast_talker_client};
use super::super::live_tools::build_talker_tools;
use super::super::turn_arbitration::{PriorVoiceTurn, VoiceTurnOutcome};
use super::{
    LocalHybridRouter, RoutingThreadGuard, SentenceChunker, TTS_QUEUE_CAPACITY, TtsSpeakOptions,
};
use crate::app::Core;
use crate::error::CoreError;

const QUEUED_RECHECK_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Default)]
pub(super) struct TurnStreamState {
    pub(super) other_ids: HashSet<String>,
    pub(super) last_asst_msg_id: Option<String>,
    pub(super) chunker: SentenceChunker,
    pub(super) full: String,
}

impl TurnStreamState {
    pub(super) fn new() -> Self {
        Self::default()
    }
}

pub(super) struct ResolvedVoiceRun {
    pub(super) run_id: String,
    pub(super) is_steered: bool,
}

impl LocalHybridRouter {
    pub(in crate::plugins::voice) fn is_stale(&self, gen_id: u64, tok: &CancellationToken) -> bool {
        self.cancel.is_stale(gen_id, tok)
    }
    pub(in crate::plugins::voice) fn spawn_tts_drain(
        &self,
        opts: TtsSpeakOptions,
        gen_id: u64,
        tok: CancellationToken,
    ) -> mpsc::Sender<String> {
        let (tx, rx) = mpsc::channel::<String>(TTS_QUEUE_CAPACITY);
        tokio::spawn(self.clone().drain_tts(rx, opts, gen_id, tok));
        tx
    }
    pub(in crate::plugins::voice) async fn send_tts_sentence(
        &self,
        tx: &mpsc::Sender<String>,
        tok: &CancellationToken,
        sentence: String,
    ) -> bool {
        tokio::select! {
            biased;
            () = tok.cancelled() => false,
            res = tx.send(sentence) => res.is_ok(),
        }
    }
    pub(in crate::plugins::voice) fn emit_assistant_text(&self, text: String, is_final: bool) {
        let _ = self
            .events_tx
            .send(LiveTalkerEvent::AssistantText { text, is_final });
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn try_fast_companion_turn(
        &self,
        core: &Arc<Core>,
        tid: &str,
        text: &str,
        voice_cfg: Option<&VoiceConfig>,
        opts: TtsSpeakOptions,
        gen_id: u64,
        tok: &CancellationToken,
    ) -> bool {
        let mode = voice_cfg.map_or(
            VoiceRoutingMode::FastCompanion,
            VoiceConfig::effective_routing_mode,
        );
        if mode != VoiceRoutingMode::FastCompanion {
            return false;
        }
        let computer_use_enabled = core
            .computer_use_config()
            .is_ok_and(|cfg| cfg.enabled && cfg.mode != ComputerMode::Off);
        let tools = build_talker_tools(computer_use_enabled);

        #[cfg(test)]
        let client = self
            .cancel
            .fast_talker_override()
            .or_else(|| resolve_fast_talker_client(core, tid, voice_cfg, &tools));
        #[cfg(not(test))]
        let client = resolve_fast_talker_client(core, tid, voice_cfg, &tools);

        let Some(client) = client else {
            return false;
        };
        matches!(
            FastTalkerBrain::run_turn(
                self,
                core,
                tid,
                text.to_owned(),
                client,
                tools,
                opts,
                &self.memory,
                gen_id,
                tok,
            )
            .await,
            FastTalkerOutcome::Handled
        )
    }

    pub(in crate::plugins::voice) fn emit_notice(
        &self,
        gen_id: u64,
        tok: &CancellationToken,
        kind: VoiceTurnNoticeKind,
        message: &str,
    ) {
        if !self.cancel.is_stale(gen_id, tok) {
            let _ = self.events_tx.send(LiveTalkerEvent::TurnNotice {
                kind,
                message: message.to_owned(),
            });
        }
    }

    /// Arbitrates a spoken turn through [`Core::route_voice_turn`], emits non-fatal
    /// [`LiveTalkerEvent::TurnNotice`] updates, and returns the resolved run to stream from `cursor`.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn resolve_turn_run(
        &self,
        core: &Core,
        tid: &str,
        session_id: &str,
        text: String,
        locale: String,
        cursor: &mut i64,
        wake: &mut watch::Receiver<i64>,
        routing_guard: RoutingThreadGuard,
        gen_id: u64,
        tok: &CancellationToken,
    ) -> Option<ResolvedVoiceRun> {
        let prior = self.cancel.last_voice_turn();
        let notice = |kind, msg| self.emit_notice(gen_id, tok, kind, msg);
        notice(VoiceTurnNoticeKind::Thinking, "Thinking…");
        let spoken_prompt = text.clone();
        let tx = FinalTranscript {
            session_id: session_id.to_owned(),
            text,
            duration_ms: 0,
            engine: PipelineEngineKind::OsNative,
            locale,
        };
        let set_prior = |run_id: &str, prompt: String| {
            let turn = PriorVoiceTurn {
                run_id: run_id.to_owned(),
                thread_id: tid.to_owned(),
                prompt,
                admitted_at: Instant::now(),
            };
            self.cancel.set_last_voice_turn(gen_id, turn);
        };
        let finish = |run_id: String, is_steered: bool| {
            self.cancel.finish_routing(gen_id, Some(run_id.clone()));
            drop(routing_guard);
            Some(ResolvedVoiceRun { run_id, is_steered })
        };
        match core.route_voice_turn(tid, &tx, None, prior.as_ref()).await {
            Ok(VoiceTurnOutcome::Empty) => None,
            Ok(VoiceTurnOutcome::Admitted(run)) => {
                set_prior(&run.id, spoken_prompt);
                finish(run.id, false)
            }
            Ok(VoiceTurnOutcome::Coalesced {
                run, merged_prompt, ..
            }) => {
                set_prior(&run.id, merged_prompt);
                notice(
                    VoiceTurnNoticeKind::Merged,
                    "Merged with your previous thought.",
                );
                finish(run.id, false)
            }
            Ok(VoiceTurnOutcome::Steered { run_id, .. }) => {
                self.cancel.clear_last_voice_turn_if(&run_id);
                notice(VoiceTurnNoticeKind::Steered, "Added to the active turn.");
                finish(run_id, true)
            }
            Ok(VoiceTurnOutcome::Queued {
                queued_message_id, ..
            }) => {
                self.cancel.clear_last_voice_turn();
                notice(VoiceTurnNoticeKind::Queued, "Queued for Chief of Staff.");
                let (next_run_id, start_seq, promoted_prompt) = self
                    .wait_for_queued_run(core, tid, &queued_message_id, *cursor, wake, gen_id, tok)
                    .await?;
                *cursor = start_seq;
                if core
                    .store
                    .run(&next_run_id)
                    .is_ok_and(|r| matches!(r.state, RunState::Admitted | RunState::Starting))
                    && !core
                        .run_has_assistant_or_tool_output(tid, &next_run_id)
                        .unwrap_or(true)
                {
                    set_prior(&next_run_id, promoted_prompt.unwrap_or(spoken_prompt));
                }
                finish(next_run_id, false)
            }
            Err(err) => {
                self.emit_error(session_id, gen_id, tok, err.to_string());
                None
            }
        }
    }

    fn find_promoted(
        core: &Core,
        tid: &str,
        queued_id: &str,
        fallback_cursor: i64,
    ) -> Option<(String, i64, Option<String>)> {
        let run = core.store.run_for_queued_message(queued_id).ok()??;
        let events = core.store.run_events_after(tid, &run.id, 0, 4).ok();
        let seq = events
            .as_ref()
            .and_then(|e| e.first().map(|ev| ev.seq.saturating_sub(1)))
            .unwrap_or(fallback_cursor);
        let prompt_id = format!("{}:prompt", run.id);
        let prompt = events.into_iter().flatten().find_map(|ev| match ev.event {
            AgUiEvent::TextMessageContent { message_id, delta } if message_id == prompt_id => {
                Some(delta)
            }
            _ => None,
        });
        Some((run.id, seq, prompt))
    }

    #[allow(clippy::too_many_arguments)]
    async fn wait_for_queued_run(
        &self,
        core: &Core,
        tid: &str,
        queued_message_id: &str,
        fallback_cursor: i64,
        wake: &mut watch::Receiver<i64>,
        gen_id: u64,
        tok: &CancellationToken,
    ) -> Option<(String, i64, Option<String>)> {
        while !self.cancel.is_stale(gen_id, tok) {
            if let Some(hit) = Self::find_promoted(core, tid, queued_message_id, fallback_cursor) {
                return Some(hit);
            }
            match core.store.queued(queued_message_id) {
                Ok(msg) if msg.held => {
                    const HELD_MSG: &str = "Voice follow-up is held in queue — resume when ready.";
                    self.emit_notice(gen_id, tok, VoiceTurnNoticeKind::Queued, HELD_MSG);
                    return None;
                }
                Ok(_) => {}
                Err(CoreError::NotFound(_)) => {
                    return Self::find_promoted(core, tid, queued_message_id, fallback_cursor);
                }
                Err(_) => return None,
            }
            tokio::select! {
                biased;
                () = tok.cancelled() => return None,
                res = wake.changed() => if res.is_err() { return None; },
                () = tokio::time::sleep(QUEUED_RECHECK_INTERVAL) => {}
            }
        }
        None
    }

    pub(super) async fn drain_tts(
        self,
        mut rx: mpsc::Receiver<String>,
        opts: TtsSpeakOptions,
        gen_id: u64,
        tok: CancellationToken,
    ) {
        while let Some(next) = tokio::select! {
            biased;
            () = tok.cancelled() => None,
            v = rx.recv() => v,
        } {
            let text = next.trim().to_owned();
            if self.cancel.is_stale(gen_id, &tok) {
                break;
            }
            if text.is_empty() || !self.tts.is_available() {
                continue;
            }
            let mut comp_rx = self.tts.subscribe_completion();
            let (this, o, k) = (self.clone(), opts.clone(), tok.clone());
            let spoke = tokio::task::spawn_blocking(move || {
                if this.cancel.is_stale(gen_id, &k) {
                    return Ok(false);
                }
                this.tts.speak_with_options(
                    &text,
                    o.locale.as_deref(),
                    o.rate,
                    o.voice_name.as_deref(),
                )?;
                if this.cancel.is_stale(gen_id, &k) {
                    let _ = this.tts.stop();
                    return Ok(false);
                }
                Ok::<bool, orbyn_voice::VoiceError>(true)
            })
            .await;
            match spoke {
                Ok(Ok(true)) => {}
                Ok(Err(_)) => continue,
                _ => break,
            }
            if self.tts.supports_completion_callbacks()
                && let Some(ref mut crx) = comp_rx
            {
                while self.tts.is_speaking() && !self.cancel.is_stale(gen_id, &tok) {
                    tokio::select! {
                        biased;
                        () = tok.cancelled() => { let _ = self.tts.stop(); return; }
                        res = crx.changed() => if res.is_err() { break; },
                    }
                }
            }
            if self.cancel.is_stale(gen_id, &tok) {
                let _ = self.tts.stop();
                break;
            }
        }
    }
}

#[cfg(test)]
impl super::LocalHybridCancel {
    pub(super) fn is_turn_task_running(&self) -> bool {
        self.lock()
            .active
            .as_ref()
            .and_then(|(_, h)| h.as_ref())
            .is_some_and(|h| !h.is_finished())
    }

    pub(in crate::plugins::voice) fn set_fast_talker_override(
        &self,
        client: Option<Arc<dyn FastTalkerModelClient>>,
    ) {
        self.lock().fast_talker_override = client;
    }

    pub(super) fn fast_talker_override(&self) -> Option<Arc<dyn FastTalkerModelClient>> {
        self.lock().fast_talker_override.clone()
    }
}
