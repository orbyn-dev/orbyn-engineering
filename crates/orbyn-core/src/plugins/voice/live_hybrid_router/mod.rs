//! Full-duplex `LocalHybridBackend` router: routes finalized spoken turns to Chief of Staff,
//! streams `AssistantText` captions, speaks sentence-chunked TTS, and cancels on barge-in.

#[cfg(test)]
mod arbitration_tests;
mod chunker;
#[cfg(test)]
mod playback_tests;
#[cfg(test)]
mod tests;
mod tts_drain;

pub(super) use self::chunker::SentenceChunker;
use self::tts_drain::TurnStreamState;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use orbyn_contracts::{AgUiEvent, LiveTalkerProvider, RunState, VoiceConfig};
use orbyn_voice::live::{LiveTalkerConfig, LiveTalkerEvent};
use orbyn_voice::tts::{TtsEngine, clamp_tts_rate, normalize_locale_hint};
use tokio::sync::{broadcast, mpsc};
use tokio::task::AbortHandle;
use tokio_util::sync::CancellationToken;

use super::catalog::{normalize_language_to_locale, resolve_provider_voice};
#[cfg(test)]
use super::fast_talker::FastTalkerModelClient;
use super::fast_talker::VoiceMemory;
use super::live::LiveTalkerController;
use super::turn_arbitration::PriorVoiceTurn;
use crate::app::Core;

const EVENT_BATCH_LIMIT: u32 = 500;
const TTS_QUEUE_CAPACITY: usize = 64;
const ROUTED_RUN_HISTORY_CAP: usize = 32;

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct TtsSpeakOptions {
    pub(super) locale: Option<String>,
    pub(super) rate: Option<f32>,
    pub(super) voice_name: Option<String>,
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

    pub(super) fn from_live_config(cfg: &LiveTalkerConfig) -> Self {
        Self::build(&cfg.locale, cfg.tts_rate, cfg.voice_name.as_deref())
    }

    fn or_config(&self, cfg: &VoiceConfig) -> Self {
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

#[derive(Default)]
struct CancelState {
    active: Option<(CancellationToken, Option<AbortHandle>)>,
    routing_thread: Option<(u64, String)>,
    routed_runs: VecDeque<String>,
    last_voice_turn: Option<PriorVoiceTurn>,
    #[cfg(test)]
    fast_talker_override: Option<Arc<dyn FastTalkerModelClient>>,
}

/// Shared cancellation & run-tracking state bridging [`LiveTalkerController`] controls
/// (`interrupt`, `stop`, `deactivate_now`) with [`LocalHybridRouter`].
#[derive(Default)]
pub(super) struct LocalHybridCancel {
    generation: AtomicU64,
    state: Mutex<CancelState>,
    // Serialize speech submission and stop across all routers sharing this controller.
    playback: Mutex<()>,
    pub(super) playback_changed: tokio::sync::Notify,
}

impl LocalHybridCancel {
    pub(super) fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, CancelState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn playback_guard(&self) -> MutexGuard<'_, ()> {
        self.playback
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn is_stale(&self, gen_id: u64, tok: &CancellationToken) -> bool {
        tok.is_cancelled() || self.generation.load(Ordering::Acquire) != gen_id
    }

    fn swap_active(&self, next: Option<CancellationToken>) -> (u64, bool) {
        let clear_prior = next.is_none();
        let (g, prev) = {
            let mut st = self.lock();
            let g = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
            st.routing_thread = None;
            if clear_prior {
                st.last_voice_turn = None;
            }
            (
                g,
                std::mem::replace(&mut st.active, next.map(|t| (t, None))),
            )
        };
        let had = prev.is_some_and(|(t, a)| {
            t.cancel();
            if let Some(h) = a {
                h.abort();
            }
            true
        });
        (g, had)
    }

    pub(super) fn cancel_active_turn(&self) -> bool {
        self.swap_active(None).1
    }

    pub(super) fn last_voice_turn(&self) -> Option<PriorVoiceTurn> {
        self.lock().last_voice_turn.clone()
    }

    pub(super) fn set_last_voice_turn(&self, gen_id: u64, turn: PriorVoiceTurn) {
        let mut st = self.lock();
        if self.generation.load(Ordering::Acquire) == gen_id {
            st.last_voice_turn = Some(turn);
        }
    }

    pub(super) fn clear_last_voice_turn(&self) {
        self.lock().last_voice_turn = None;
    }

    pub(super) fn clear_last_voice_turn_if(&self, run_id: &str) {
        let mut st = self.lock();
        if st
            .last_voice_turn
            .as_ref()
            .is_some_and(|prior| prior.run_id == run_id)
        {
            st.last_voice_turn = None;
        }
    }

    pub(super) fn is_routed_run(&self, thread_id: &str, run_id: &str) -> bool {
        let st = self.lock();
        st.routing_thread
            .as_ref()
            .is_some_and(|(_, tid)| tid == thread_id)
            || st.routed_runs.iter().any(|id| id == run_id)
    }

    fn begin_routing(self: &Arc<Self>, gen_id: u64, thread_id: &str) -> RoutingThreadGuard {
        let mut st = self.lock();
        if self.generation.load(Ordering::Acquire) == gen_id {
            st.routing_thread = Some((gen_id, thread_id.to_owned()));
        }
        RoutingThreadGuard {
            cancel: Arc::clone(self),
            gen_id,
        }
    }

    pub(super) fn finish_routing(&self, gen_id: u64, run_id: Option<String>) {
        let mut st = self.lock();
        if st
            .routing_thread
            .as_ref()
            .is_some_and(|(g, _)| *g == gen_id)
        {
            st.routing_thread = None;
        }
        if let Some(id) = run_id {
            if st.routed_runs.len() >= ROUTED_RUN_HISTORY_CAP {
                st.routed_runs.pop_front();
            }
            st.routed_runs.push_back(id);
        }
    }
}

/// RAII guard clearing `routing_thread` even if `run_turn` is aborted mid-`route_voice_turn`.
pub(super) struct RoutingThreadGuard {
    cancel: Arc<LocalHybridCancel>,
    gen_id: u64,
}

impl Drop for RoutingThreadGuard {
    fn drop(&mut self) {
        self.cancel.finish_routing(self.gen_id, None);
    }
}

enum BatchOutcome {
    Empty,
    Continue,
    Finished { cancelled: bool },
    Error(String),
    Stale,
}

struct TurnDrainCtx<'a> {
    core: &'a Core,
    tid: &'a str,
    run_id: &'a str,
    tts_tx: &'a mpsc::Sender<String>,
    gen_id: u64,
    tok: &'a CancellationToken,
}
#[derive(Clone)]
pub(super) struct LocalHybridRouter {
    controller: Weak<LiveTalkerController>,
    cancel: Arc<LocalHybridCancel>,
    events_tx: broadcast::Sender<LiveTalkerEvent>,
    tts: Arc<dyn TtsEngine>,
    tts_options: TtsSpeakOptions,
    memory: Arc<Mutex<VoiceMemory>>,
    pub(in crate::plugins::voice) chief_chat: bool,
}

impl LocalHybridRouter {
    pub(super) fn new(
        controller: Weak<LiveTalkerController>,
        cancel: Arc<LocalHybridCancel>,
        events_tx: broadcast::Sender<LiveTalkerEvent>,
        tts: Arc<dyn TtsEngine>,
        tts_options: TtsSpeakOptions,
        chief_chat: bool,
    ) -> Self {
        Self {
            controller,
            cancel,
            events_tx,
            tts,
            tts_options,
            memory: Arc::new(Mutex::new(VoiceMemory::default())),
            chief_chat,
        }
    }

    pub(super) fn cancel_active_turn(&self) {
        let _playback = self.cancel.playback_guard();
        if self.cancel.cancel_active_turn() || self.tts.is_speaking() {
            let _ = self.tts.stop();
        }
    }

    pub(super) fn route_user_turn(
        &self,
        core: Option<Arc<Core>>,
        thread_id: Option<String>,
        session_id: String,
        text: String,
    ) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        let tok = CancellationToken::new();
        let playback = self.cancel.playback_guard();
        let (gen_id, had_prev) = self.cancel.swap_active(Some(tok.clone()));
        if had_prev || self.tts.is_speaking() {
            let _ = self.tts.stop();
        }
        drop(playback);
        let (router, spoken) = (self.clone(), trimmed.to_owned());
        let handle = tokio::spawn(async move {
            router
                .run_turn(core, thread_id, session_id, spoken, gen_id, tok)
                .await;
        });
        let mut st = self.cancel.lock();
        if self.cancel.generation.load(Ordering::Acquire) != gen_id {
            handle.abort();
        } else if let Some((_, slot)) = st.active.as_mut() {
            *slot = Some(handle.abort_handle());
        }
    }

    pub(super) fn emit_error(
        &self,
        session_id: &str,
        gen_id: u64,
        tok: &CancellationToken,
        message: String,
    ) {
        if self.cancel.is_stale(gen_id, tok) {
            return;
        }
        if let Some(ctrl) = self.controller.upgrade() {
            ctrl.record_session_error(session_id, message.clone());
        }
        let _ = self.events_tx.send(LiveTalkerEvent::Error { message });
    }

    async fn drain_batch(
        &self,
        ctx: &TurnDrainCtx<'_>,
        cursor: &mut i64,
        st: &mut TurnStreamState,
    ) -> BatchOutcome {
        if self.cancel.is_stale(ctx.gen_id, ctx.tok) {
            return BatchOutcome::Stale;
        }
        let batch = match ctx
            .core
            .thread_events_after(ctx.tid, *cursor, EVENT_BATCH_LIMIT)
        {
            Ok(b) => b,
            Err(err) => return BatchOutcome::Error(err.to_string()),
        };
        if batch.is_empty() {
            return BatchOutcome::Empty;
        }
        for ev in batch {
            *cursor = ev.seq;
            if self.cancel.is_stale(ctx.gen_id, ctx.tok) {
                return BatchOutcome::Stale;
            }
            if ev.run_id.as_deref() != Some(ctx.run_id) {
                continue;
            }
            match ev.event {
                AgUiEvent::TextMessageStart { message_id, role } => {
                    if role.eq_ignore_ascii_case("assistant") {
                        self.cancel.clear_last_voice_turn_if(ctx.run_id);
                    } else {
                        st.other_ids.insert(message_id);
                    }
                }
                AgUiEvent::TextMessageContent { message_id, delta }
                    if !st.other_ids.contains(&message_id) && !delta.is_empty() =>
                {
                    self.cancel.clear_last_voice_turn_if(ctx.run_id);
                    let new_msg = st.last_asst_msg_id.as_deref() != Some(message_id.as_str());
                    let sep = new_msg
                        && !st.full.is_empty()
                        && !st.full.ends_with(char::is_whitespace)
                        && !delta.starts_with(char::is_whitespace);
                    st.last_asst_msg_id = Some(message_id);
                    let chunk = if sep { format!(" {delta}") } else { delta };
                    st.full.push_str(&chunk);
                    let _ = self.events_tx.send(LiveTalkerEvent::AssistantText {
                        text: chunk.clone(),
                        is_final: false,
                    });
                    for part in st.chunker.push_delta(&chunk) {
                        if !self.send_tts_sentence(ctx.tts_tx, ctx.tok, part).await {
                            return BatchOutcome::Stale;
                        }
                    }
                }
                AgUiEvent::ToolCallStart { .. } => self.cancel.clear_last_voice_turn_if(ctx.run_id),
                AgUiEvent::RunError { message, .. } => return BatchOutcome::Error(message),
                AgUiEvent::RunFinished { outcome, .. } => {
                    let cancelled =
                        outcome.as_ref().and_then(|v| v.get("type")?.as_str()) == Some("cancelled");
                    return BatchOutcome::Finished { cancelled };
                }
                _ => {}
            }
        }
        BatchOutcome::Continue
    }

    async fn flush_turn(&self, ctx: &TurnDrainCtx<'_>, is_steered: bool, st: &mut TurnStreamState) {
        if self.cancel.is_stale(ctx.gen_id, ctx.tok) {
            return;
        }
        // Skip the full-run stored reply fallback on `Steered` turns so a run finishing with zero
        // post-steer deltas never replays and re-speaks the already-spoken pre-steer reply.
        if !is_steered
            && st.full.trim().is_empty()
            && let Ok(Some(reply)) = ctx.core.store.run_assistant_reply(ctx.tid, ctx.run_id)
            && !reply.trim().is_empty()
        {
            for part in st.chunker.push_delta(&reply) {
                if !self.send_tts_sentence(ctx.tts_tx, ctx.tok, part).await {
                    return;
                }
            }
            st.full = reply;
        }
        if let Some(tail) = st.chunker.flush()
            && !self.send_tts_sentence(ctx.tts_tx, ctx.tok, tail).await
        {
            return;
        }
        let done = st.full.trim();
        if !done.is_empty() && !self.cancel.is_stale(ctx.gen_id, ctx.tok) {
            let _ = self.events_tx.send(LiveTalkerEvent::AssistantText {
                text: done.into(),
                is_final: true,
            });
        }
    }

    async fn run_turn(
        self,
        core: Option<Arc<Core>>,
        thread_id: Option<String>,
        session_id: String,
        text: String,
        gen_id: u64,
        tok: CancellationToken,
    ) {
        if self.cancel.is_stale(gen_id, &tok) {
            return;
        }
        let Some(core) = core else {
            return self.emit_error(
                &session_id,
                gen_id,
                &tok,
                "Core runtime is unavailable for live voice routing.".into(),
            );
        };
        let tid = thread_id
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned);
        let Some(tid) = tid else {
            return self.emit_error(
                &session_id,
                gen_id,
                &tok,
                "No active conversation thread is bound to this live voice session.".into(),
            );
        };
        let voice_cfg = core.voice_config().ok();
        let opts = voice_cfg.as_ref().map_or_else(
            || self.tts_options.clone(),
            |c| self.tts_options.or_config(c),
        );
        if self
            .try_fast_companion_turn(
                &core,
                &tid,
                &text,
                voice_cfg.as_ref(),
                opts.clone(),
                gen_id,
                &tok,
            )
            .await
        {
            return;
        }

        // Never interpret a failed Chief conversation as permission to start work.
        if self.chief_chat
            || voice_cfg.as_ref().is_some_and(|cfg| {
                cfg.effective_routing_mode() == orbyn_contracts::VoiceRoutingMode::ChiefChat
            })
        {
            {
                let mut memory = self
                    .memory
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if !self.is_stale(gen_id, &tok) {
                    memory.clear();
                }
            }
            return self.emit_error(
                &session_id,
                gen_id,
                &tok,
                "Chief chat model unavailable. Check the model in chat and retry.".into(),
            );
        }

        let mut cursor = match core.thread_latest_seq(&tid) {
            Ok(seq) => seq,
            Err(err) => return self.emit_error(&session_id, gen_id, &tok, err.to_string()),
        };
        let mut wake = core.subscribe_thread_events(&tid);
        let routing_guard = self.cancel.begin_routing(gen_id, &tid);
        let locale = opts.locale.clone().unwrap_or_else(|| "en-US".into());
        let Some(resolved) = self
            .resolve_turn_run(
                &core,
                &tid,
                &session_id,
                text,
                locale,
                &mut cursor,
                &mut wake,
                routing_guard,
                gen_id,
                &tok,
            )
            .await
        else {
            return;
        };
        let run_id = resolved.run_id;
        let is_steered = resolved.is_steered;
        if self.cancel.is_stale(gen_id, &tok) {
            return;
        }

        let tts_tx = self.spawn_tts_drain(opts, gen_id, tok.clone());

        let drain_ctx = TurnDrainCtx {
            core: &core,
            tid: &tid,
            run_id: &run_id,
            tts_tx: &tts_tx,
            gen_id,
            tok: &tok,
        };
        let mut st = TurnStreamState::new();
        while !self.cancel.is_stale(gen_id, &tok) {
            match self.drain_batch(&drain_ctx, &mut cursor, &mut st).await {
                BatchOutcome::Continue => continue,
                BatchOutcome::Stale => return,
                BatchOutcome::Error(msg) => {
                    self.cancel.clear_last_voice_turn_if(&run_id);
                    return self.emit_error(&session_id, gen_id, &tok, msg);
                }
                BatchOutcome::Finished { cancelled } => {
                    self.cancel.clear_last_voice_turn_if(&run_id);
                    if !cancelled {
                        self.flush_turn(&drain_ctx, is_steered, &mut st).await;
                    }
                    return;
                }
                BatchOutcome::Empty => {}
            }
            if let Ok(latest) = core.store.run(&run_id)
                && latest.state.is_terminal()
            {
                // Final drain before terminal handling so tail deltas persisted right before
                // completion/failure are never lost in a poll race.
                loop {
                    match self.drain_batch(&drain_ctx, &mut cursor, &mut st).await {
                        BatchOutcome::Continue => continue,
                        BatchOutcome::Stale => return,
                        BatchOutcome::Error(msg) => {
                            self.cancel.clear_last_voice_turn_if(&run_id);
                            return self.emit_error(&session_id, gen_id, &tok, msg);
                        }
                        BatchOutcome::Finished { cancelled } => {
                            self.cancel.clear_last_voice_turn_if(&run_id);
                            if !cancelled {
                                self.flush_turn(&drain_ctx, is_steered, &mut st).await;
                            }
                            return;
                        }
                        BatchOutcome::Empty => break,
                    }
                }
                self.cancel.clear_last_voice_turn_if(&run_id);
                match latest.state {
                    RunState::Completed => {
                        self.flush_turn(&drain_ctx, is_steered, &mut st).await;
                    }
                    RunState::Failed => {
                        let msg = latest.error.unwrap_or_else(|| "Run failed.".into());
                        self.emit_error(&session_id, gen_id, &tok, msg);
                    }
                    _ => {}
                }
                return;
            }
            tokio::select! {
                biased;
                () = tok.cancelled() => return,
                res = wake.changed() => if res.is_err() { return; },
            }
        }
    }
}
