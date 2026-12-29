//! Async TTS sentence drain loop, turn arbitration resolution, and queued-run waiting.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;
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
            // Output failure closes the drain, but captions and conversation history
            // must still reach their final state.
            _ = tx.send(sentence) => !tok.is_cancelled(),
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
        let (tools, client) = if self.chief_chat {
            if mode != VoiceRoutingMode::ChiefChat || !voice_cfg.is_some_and(|cfg| cfg.enabled) {
                return false;
            }
            let Some((tools, client)) =
                super::super::fast_talker::resolve_chief_chat_client(core, tid)
            else {
                return false;
            };
            (tools, Some(client))
        } else {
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

            (tools, client)
        };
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

    // A muted sentence may have been dequeued before microphone loss or
    // interruption. Serialize its last state update with turn cancellation.
    pub(super) fn muted_listening(&self, gen_id: u64, tok: &CancellationToken) {
        let _playback = self.cancel.playback_guard();
        if !self.is_stale(gen_id, tok) {
            let _ = self.events_tx.send(LiveTalkerEvent::Listening);
        }
    }

    pub(super) async fn drain_tts(
        self,
        mut rx: mpsc::Receiver<String>,
        opts: TtsSpeakOptions,
        gen_id: u64,
        tok: CancellationToken,
    ) {
        let mut utterance = 0_u64;
        while let Some(next) = tokio::select! {
            biased;
            () = tok.cancelled() => None,
            v = rx.recv() => v,
        } {
            if self.is_stale(gen_id, &tok) {
                return;
            }
            if next.trim().is_empty() {
                continue;
            }
            // Runtime mute is independent of device capability. Keep draining
            // captions without probing or starting the audio backend.
            if self.cancel.tts_muted.load(Ordering::Acquire) {
                self.muted_listening(gen_id, &tok);
                continue;
            }
            utterance += 1;
            tracing::debug!(turn = gen_id, utterance, "voice playback dequeued");
            if !self.tts.is_available() {
                self.fail_playback(gen_id, &tok, "Speech output is unavailable.");
                return;
            }
            let budget = speech_budget(&next, opts.rate);
            let completion = self.tts.subscribe_completion();
            let (this, o, k) = (self.clone(), opts.clone(), tok.clone());
            let spoke = tokio::task::spawn_blocking(move || {
                let _playback = this.cancel.playback_guard();
                if this.is_stale(gen_id, &k) {
                    return Ok(());
                }
                this.tts.speak_with_options(
                    next.trim(),
                    o.locale.as_deref(),
                    o.rate,
                    o.voice_name.as_deref(),
                )?;
                // An external interrupt may race the blocking native submission.
                // A replacement drain cannot start until this guard is released.
                if this.is_stale(gen_id, &k) {
                    let _ = this.tts.stop();
                }
                Ok::<(), orbyn_voice::VoiceError>(())
            })
            .await;
            if self.is_stale(gen_id, &tok) {
                return;
            }
            if !matches!(spoke, Ok(Ok(()))) {
                self.fail_playback(gen_id, &tok, "Speech output could not start.");
                return;
            }
            if let Err(message) = self.wait_for_speech(completion, budget, gen_id, &tok).await {
                self.fail_playback(gen_id, &tok, message);
                return;
            }
            if self.is_stale(gen_id, &tok) {
                tracing::debug!(turn = gen_id, utterance, "voice playback cancelled");
                return;
            }
            tracing::debug!(turn = gen_id, utterance, "voice playback finished");
        }
    }

    fn fail_playback(&self, gen_id: u64, tok: &CancellationToken, message: &'static str) {
        let _playback = self.cancel.playback_guard();
        if self.is_stale(gen_id, tok) {
            return;
        }
        // Mute may have raced a capability check or native submission.
        if self.cancel.tts_muted.load(Ordering::Acquire) {
            let _ = self.events_tx.send(LiveTalkerEvent::Listening);
            return;
        }
        // Never retry or advance to the next sentence when delivery is uncertain.
        let _ = self.tts.stop();
        tracing::warn!(turn = gen_id, message, "voice playback failed");
        let _ = self.events_tx.send(LiveTalkerEvent::Error {
            message: message.into(),
        });
    }

    pub(super) async fn wait_for_speech(
        &self,
        mut completion: Option<watch::Receiver<u64>>,
        mut remaining: Duration,
        gen_id: u64,
        tok: &CancellationToken,
    ) -> Result<(), &'static str> {
        // Notifications are wakeups only. A delayed callback for an older
        // utterance cannot release the queue while the current one is active.
        let mut last = None;
        loop {
            let paused = {
                let _playback = self.cancel.playback_guard();
                if self.is_stale(gen_id, tok) {
                    return Ok(());
                }
                if !self.tts.is_speaking() {
                    if last != Some(LiveTalkerEvent::Listening) {
                        let _ = self.events_tx.send(LiveTalkerEvent::Listening);
                    }
                    return Ok(());
                }
                let paused = self.tts.is_paused();
                if !paused && remaining.is_zero() {
                    return Err("Speech completion timed out.");
                }
                if paused && last == Some(LiveTalkerEvent::Speaking) {
                    let _ = self.events_tx.send(LiveTalkerEvent::Listening);
                    last = Some(LiveTalkerEvent::Listening);
                } else if !paused
                    && last != Some(LiveTalkerEvent::Speaking)
                    && self.tts.playback_started()
                {
                    let _ = self.events_tx.send(LiveTalkerEvent::Speaking);
                    last = Some(LiveTalkerEvent::Speaking);
                    tracing::debug!(turn = gen_id, "voice playback started");
                }
                paused
            };
            let started = tokio::time::Instant::now();
            // Completion has a wakeup. Sample only the startup window at low latency.
            let tick =
                Duration::from_millis(if last == Some(LiveTalkerEvent::Speaking) || paused {
                    250
                } else {
                    20
                });
            tokio::select! {
                biased;
                () = tok.cancelled() => return Ok(()),
                () = self.cancel.playback_changed.notified() => {},
                result = async {
                    match &mut completion {
                        Some(rx) => rx.changed().await,
                        None => std::future::pending().await,
                    }
                } => {
                    if result.is_err() && self.tts.is_speaking() {
                        return Err("Speech completion was disconnected.");
                    }
                }
                () = tokio::time::sleep(if paused { tick } else { remaining.min(tick) }) => {}
            }
            if !paused && !self.tts.is_paused() {
                remaining = remaining.saturating_sub(started.elapsed());
            }
        }
    }
}

// Leave room for engine startup, spelled-out tokens and scripts without word
// separators. Even a pathological unpunctuated reply has a finite active limit.
pub(super) fn speech_budget(text: &str, rate: Option<f32>) -> Duration {
    let speed = orbyn_voice::tts::clamp_tts_rate(rate.unwrap_or(1.0));
    let seconds = 10.0 + text.chars().count() as f64 * 0.5 / f64::from(speed);
    Duration::from_secs_f64(seconds.min(600.0))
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
