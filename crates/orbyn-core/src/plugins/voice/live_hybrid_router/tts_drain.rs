//! TTS speaking options, async sentence drain loop, turn arbitration resolution, and queued wait.

use std::time::{Duration, Instant};

use orbyn_contracts::{AgUiEvent, LiveTalkerProvider, RunState, VoiceConfig};
use orbyn_voice::live::{LiveTalkerConfig, LiveTalkerEvent, VoiceTurnNoticeKind};
use orbyn_voice::tts::{clamp_tts_rate, normalize_locale_hint};
use orbyn_voice::{FinalTranscript, VoiceEngineKind as PipelineEngineKind};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

use super::super::catalog::{normalize_language_to_locale, resolve_provider_voice};
use super::super::turn_arbitration::{PriorVoiceTurn, VoiceTurnOutcome};
use super::{LocalHybridRouter, RoutingThreadGuard};
use crate::app::Core;
use crate::error::CoreError;

const QUEUED_RECHECK_INTERVAL: Duration = Duration::from_millis(250);

pub(super) struct ResolvedVoiceRun {
    pub(super) run_id: String,
    pub(super) is_steered: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(in crate::plugins::voice) struct TtsSpeakOptions {
    pub(super) locale: Option<String>,
    rate: Option<f32>,
    voice_name: Option<String>,
}

impl TtsSpeakOptions {
    fn build(locale: &str, rate: Option<f32>, voice: Option<&str>) -> Self {
        let loc = normalize_language_to_locale(locale);
        let voice_name =
            voice.and_then(|v| resolve_provider_voice(v, LiveTalkerProvider::LocalHybrid));
        Self {
            locale: normalize_locale_hint(Some(&loc)).map(str::to_owned),
            rate: rate.map(clamp_tts_rate),
            voice_name,
        }
    }

    pub(in crate::plugins::voice) fn from_live_config(cfg: &LiveTalkerConfig) -> Self {
        Self::build(&cfg.locale, cfg.tts_rate, cfg.voice_name.as_deref())
    }

    pub(super) fn or_config(&self, cfg: &VoiceConfig) -> Self {
        let fb = Self::build(
            cfg.effective_locale(),
            cfg.tts_rate,
            cfg.voice_name.as_deref(),
        );
        Self {
            locale: self.locale.clone().or(fb.locale),
            rate: self.rate.or(fb.rate),
            voice_name: self.voice_name.clone().or(fb.voice_name),
        }
    }
}

impl LocalHybridRouter {
    pub(super) fn emit_notice(
        &self,
        gen_id: u64,
        tok: &CancellationToken,
        kind: VoiceTurnNoticeKind,
        message: String,
    ) {
        if !self.cancel.is_stale(gen_id, tok) {
            let _ = self
                .events_tx
                .send(LiveTalkerEvent::TurnNotice { kind, message });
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
        self.emit_notice(
            gen_id,
            tok,
            VoiceTurnNoticeKind::Thinking,
            "Thinking…".into(),
        );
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
                self.emit_notice(
                    gen_id,
                    tok,
                    VoiceTurnNoticeKind::Merged,
                    "Merged with your previous thought.".into(),
                );
                finish(run.id, false)
            }
            Ok(VoiceTurnOutcome::Steered { run_id, .. }) => {
                self.cancel.clear_last_voice_turn_if(&run_id);
                self.emit_notice(
                    gen_id,
                    tok,
                    VoiceTurnNoticeKind::Steered,
                    "Added to the active turn.".into(),
                );
                finish(run_id, true)
            }
            Ok(VoiceTurnOutcome::Queued {
                queued_message_id, ..
            }) => {
                self.cancel.clear_last_voice_turn();
                self.emit_notice(
                    gen_id,
                    tok,
                    VoiceTurnNoticeKind::Queued,
                    "Queued for Chief of Staff.".into(),
                );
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

    fn promoted_run_info(
        core: &Core,
        tid: &str,
        run_id: &str,
        fallback_cursor: i64,
    ) -> (i64, Option<String>) {
        let Ok(events) = core.store.run_events_after(tid, run_id, 0, 4) else {
            return (fallback_cursor, None);
        };
        let start_seq = events
            .first()
            .map_or(fallback_cursor, |ev| ev.seq.saturating_sub(1));
        let prompt_msg_id = format!("{run_id}:prompt");
        let prompt = events.into_iter().find_map(|ev| match ev.event {
            AgUiEvent::TextMessageContent { message_id, delta } if message_id == prompt_msg_id => {
                Some(delta)
            }
            _ => None,
        });
        (start_seq, prompt)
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
            if let Ok(Some(run)) = core.store.run_for_queued_message(queued_message_id) {
                let (seq, prompt) = Self::promoted_run_info(core, tid, &run.id, fallback_cursor);
                return Some((run.id, seq, prompt));
            }
            match core.store.queued(queued_message_id) {
                Ok(msg) if msg.held => {
                    self.emit_notice(
                        gen_id,
                        tok,
                        VoiceTurnNoticeKind::Queued,
                        "Voice follow-up is held in queue — resume when ready.".into(),
                    );
                    return None;
                }
                Ok(_) => {}
                Err(CoreError::NotFound(_)) => {
                    // Re-check once after observing deletion: `admit_next` commits deletion and
                    // `runs.queued_message_id` inside the same SQLite transaction.
                    if let Ok(Some(run)) = core.store.run_for_queued_message(queued_message_id) {
                        let (seq, prompt) =
                            Self::promoted_run_info(core, tid, &run.id, fallback_cursor);
                        return Some((run.id, seq, prompt));
                    }
                    return None;
                }
                Err(_) => return None,
            }
            tokio::select! {
                biased;
                () = tok.cancelled() => return None,
                res = wake.changed() => if res.is_err() { return None; },
                // `remove_queued` does not emit a thread event; periodic re-check ensures a
                // deleted or held queued row never strands `routing_guard`.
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
