//! TTS speaking options, async sentence drain loop, turn arbitration resolution, and queued wait.

use std::time::Instant;

use orbyn_contracts::{AgUiEvent, LiveTalkerProvider, VoiceConfig};
use orbyn_voice::live::{LiveTalkerConfig, LiveTalkerEvent, VoiceTurnNoticeKind};
use orbyn_voice::tts::{clamp_tts_rate, normalize_locale_hint};
use orbyn_voice::{FinalTranscript, VoiceEngineKind as PipelineEngineKind};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

use super::super::catalog::{normalize_language_to_locale, resolve_provider_voice};
use super::super::turn_arbitration::{PriorVoiceTurn, VoiceTurnOutcome};
use super::{EVENT_BATCH_LIMIT, LocalHybridRouter, RoutingThreadGuard};
use crate::app::Core;
use crate::error::CoreError;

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

fn scan_for_next_run(
    core: &Core,
    tid: &str,
    active_run_id: Option<&str>,
    cursor: &mut i64,
    candidate: &mut Option<(String, i64)>,
) {
    loop {
        let Ok(batch) = core.thread_events_after(tid, *cursor, EVENT_BATCH_LIMIT) else {
            return;
        };
        if batch.is_empty() {
            return;
        }
        let full_page = batch.len() == EVENT_BATCH_LIMIT as usize;
        for ev in batch {
            *cursor = ev.seq;
            if let AgUiEvent::RunStarted { run_id, .. } = ev.event
                && active_run_id != Some(run_id.as_str())
            {
                *candidate = Some((run_id, ev.seq));
            }
        }
        if !full_page {
            return;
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
    /// [`LiveTalkerEvent::TurnNotice`] updates, and returns the `run_id` to stream from `cursor`.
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
    ) -> Option<String> {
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
        match core.route_voice_turn(tid, &tx, None, prior.as_ref()).await {
            Ok(VoiceTurnOutcome::Empty) => None,
            Ok(VoiceTurnOutcome::Admitted(run)) => {
                self.cancel.set_last_voice_turn(
                    gen_id,
                    PriorVoiceTurn {
                        run_id: run.id.clone(),
                        thread_id: tid.to_owned(),
                        prompt: spoken_prompt,
                        admitted_at: Instant::now(),
                    },
                );
                self.cancel.finish_routing(gen_id, Some(run.id.clone()));
                drop(routing_guard);
                Some(run.id)
            }
            Ok(VoiceTurnOutcome::Coalesced {
                run, merged_prompt, ..
            }) => {
                self.cancel.set_last_voice_turn(
                    gen_id,
                    PriorVoiceTurn {
                        run_id: run.id.clone(),
                        thread_id: tid.to_owned(),
                        prompt: merged_prompt,
                        admitted_at: Instant::now(),
                    },
                );
                self.cancel.finish_routing(gen_id, Some(run.id.clone()));
                drop(routing_guard);
                self.emit_notice(
                    gen_id,
                    tok,
                    VoiceTurnNoticeKind::Merged,
                    "Merged with your previous thought.".into(),
                );
                Some(run.id)
            }
            Ok(VoiceTurnOutcome::Steered { run_id, .. }) => {
                self.cancel.clear_last_voice_turn_if(&run_id);
                self.cancel.finish_routing(gen_id, Some(run_id.clone()));
                drop(routing_guard);
                self.emit_notice(
                    gen_id,
                    tok,
                    VoiceTurnNoticeKind::Steered,
                    "Added to the active turn.".into(),
                );
                Some(run_id)
            }
            Ok(VoiceTurnOutcome::Queued {
                queued_message_id,
                active_run_id,
            }) => {
                self.emit_notice(
                    gen_id,
                    tok,
                    VoiceTurnNoticeKind::Queued,
                    "Queued for Chief of Staff.".into(),
                );
                let (next_run_id, start_seq) = self
                    .wait_for_queued_run(
                        core,
                        tid,
                        &queued_message_id,
                        active_run_id.as_deref(),
                        *cursor,
                        wake,
                        gen_id,
                        tok,
                    )
                    .await?;
                *cursor = start_seq;
                self.cancel
                    .finish_routing(gen_id, Some(next_run_id.clone()));
                drop(routing_guard);
                Some(next_run_id)
            }
            Err(err) => {
                self.emit_error(session_id, gen_id, tok, err.to_string());
                None
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn wait_for_queued_run(
        &self,
        core: &Core,
        tid: &str,
        queued_message_id: &str,
        active_run_id: Option<&str>,
        mut scan_cursor: i64,
        wake: &mut watch::Receiver<i64>,
        gen_id: u64,
        tok: &CancellationToken,
    ) -> Option<(String, i64)> {
        while !self.cancel.is_stale(gen_id, tok) {
            // Snapshot latest seq BEFORE checking queue existence: if still queued after
            // `seq_snapshot`, atomic promotion (`admit_next`) writes `RunStarted` strictly after.
            let seq_snapshot = core.thread_latest_seq(tid).ok()?;
            match core.store.queued(queued_message_id) {
                Ok(_) => scan_cursor = scan_cursor.max(seq_snapshot),
                Err(CoreError::NotFound(_)) => {
                    let mut candidate = None;
                    scan_for_next_run(core, tid, active_run_id, &mut scan_cursor, &mut candidate);
                    return candidate;
                }
                Err(_) => return None,
            }
            tokio::select! {
                biased;
                () = tok.cancelled() => return None,
                res = wake.changed() => if res.is_err() { return None; },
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
