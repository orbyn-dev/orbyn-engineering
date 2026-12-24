//! Full-duplex `LocalHybridBackend` router: routes finalized spoken turns to Chief of Staff,
//! streams `AssistantText` captions, speaks sentence-chunked TTS, and cancels on barge-in.

mod chunker;
#[cfg(test)]
mod tests;

use self::chunker::SentenceChunker;

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use orbyn_contracts::{AgUiEvent, LiveTalkerProvider, RunState, VoiceConfig};
use orbyn_voice::live::{LiveTalkerConfig, LiveTalkerEvent};
use orbyn_voice::tts::{TtsEngine, clamp_tts_rate, normalize_locale_hint};
use orbyn_voice::{FinalTranscript, VoiceEngineKind as PipelineEngineKind};
use tokio::sync::{broadcast, mpsc};
use tokio::task::AbortHandle;
use tokio_util::sync::CancellationToken;

use super::catalog::{normalize_language_to_locale, resolve_provider_voice};
use super::live::LiveTalkerController;
use crate::app::Core;

const EVENT_BATCH_LIMIT: u32 = 500;
const TTS_QUEUE_CAPACITY: usize = 64;
const ROUTED_RUN_HISTORY_CAP: usize = 32;

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct TtsSpeakOptions {
    locale: Option<String>,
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
}

/// Shared cancellation & run-tracking state bridging [`LiveTalkerController`] controls
/// (`interrupt`, `stop`, `deactivate_now`) with [`LocalHybridRouter`].
#[derive(Default)]
pub(super) struct LocalHybridCancel {
    generation: AtomicU64,
    state: Mutex<CancelState>,
}

impl LocalHybridCancel {
    pub(super) fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, CancelState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn is_stale(&self, gen_id: u64, tok: &CancellationToken) -> bool {
        tok.is_cancelled() || self.generation.load(Ordering::Acquire) != gen_id
    }

    fn swap_active(&self, next: Option<CancellationToken>) -> (u64, bool) {
        let g = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        let prev = {
            let mut st = self.lock();
            st.routing_thread = None;
            std::mem::replace(&mut st.active, next.map(|t| (t, None)))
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

    fn finish_routing(&self, gen_id: u64, run_id: Option<String>) {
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

/// RAII guard clearing `routing_thread` even if `run_turn` is aborted mid-`route_voice_transcript`.
struct RoutingThreadGuard {
    cancel: Arc<LocalHybridCancel>,
    gen_id: u64,
}

impl Drop for RoutingThreadGuard {
    fn drop(&mut self) {
        self.cancel.finish_routing(self.gen_id, None);
    }
}

async fn send_tts(tx: &mpsc::Sender<String>, tok: &CancellationToken, sentence: String) -> bool {
    tokio::select! {
        biased;
        () = tok.cancelled() => false,
        res = tx.send(sentence) => res.is_ok(),
    }
}

enum BatchOutcome {
    Empty,
    Continue,
    Finished { cancelled: bool },
    Error(String),
    Stale,
}

struct TurnStreamState {
    other_ids: HashSet<String>,
    last_asst_msg_id: Option<String>,
    chunker: SentenceChunker,
    full: String,
}

impl TurnStreamState {
    fn new() -> Self {
        Self {
            other_ids: HashSet::new(),
            last_asst_msg_id: None,
            chunker: SentenceChunker::default(),
            full: String::new(),
        }
    }
}

#[derive(Clone)]
pub(super) struct LocalHybridRouter {
    controller: Weak<LiveTalkerController>,
    cancel: Arc<LocalHybridCancel>,
    events_tx: broadcast::Sender<LiveTalkerEvent>,
    tts: Arc<dyn TtsEngine>,
    tts_options: TtsSpeakOptions,
}

impl LocalHybridRouter {
    pub(super) fn new(
        controller: Weak<LiveTalkerController>,
        cancel: Arc<LocalHybridCancel>,
        events_tx: broadcast::Sender<LiveTalkerEvent>,
        tts: Arc<dyn TtsEngine>,
        tts_options: TtsSpeakOptions,
    ) -> Self {
        Self {
            controller,
            cancel,
            events_tx,
            tts,
            tts_options,
        }
    }

    pub(super) fn cancel_active_turn(&self) {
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
        let (gen_id, had_prev) = self.cancel.swap_active(Some(tok.clone()));
        if had_prev || self.tts.is_speaking() {
            let _ = self.tts.stop();
        }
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

    fn emit_error(&self, session_id: &str, gen_id: u64, tok: &CancellationToken, message: String) {
        if self.cancel.is_stale(gen_id, tok) {
            return;
        }
        if let Some(ctrl) = self.controller.upgrade() {
            ctrl.record_session_error(session_id, message.clone());
        }
        let _ = self.events_tx.send(LiveTalkerEvent::Error { message });
    }

    #[allow(clippy::too_many_arguments)]
    async fn drain_batch(
        &self,
        core: &Core,
        tid: &str,
        run_id: &str,
        cursor: &mut i64,
        st: &mut TurnStreamState,
        tts_tx: &mpsc::Sender<String>,
        gen_id: u64,
        tok: &CancellationToken,
    ) -> BatchOutcome {
        if self.cancel.is_stale(gen_id, tok) {
            return BatchOutcome::Stale;
        }
        let batch = match core.thread_events_after(tid, *cursor, EVENT_BATCH_LIMIT) {
            Ok(b) => b,
            Err(err) => return BatchOutcome::Error(err.to_string()),
        };
        if batch.is_empty() {
            return BatchOutcome::Empty;
        }
        for ev in batch {
            *cursor = ev.seq;
            if self.cancel.is_stale(gen_id, tok) {
                return BatchOutcome::Stale;
            }
            if ev.run_id.as_deref() != Some(run_id) {
                continue;
            }
            match ev.event {
                AgUiEvent::TextMessageStart { message_id, role }
                    if !role.eq_ignore_ascii_case("assistant") =>
                {
                    st.other_ids.insert(message_id);
                }
                AgUiEvent::TextMessageContent { message_id, delta }
                    if !st.other_ids.contains(&message_id) && !delta.is_empty() =>
                {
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
                        if !send_tts(tts_tx, tok, part).await {
                            return BatchOutcome::Stale;
                        }
                    }
                }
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

    #[allow(clippy::too_many_arguments)]
    async fn flush_turn(
        &self,
        core: &Core,
        tid: &str,
        run_id: &str,
        st: &mut TurnStreamState,
        tts_tx: &mpsc::Sender<String>,
        gen_id: u64,
        tok: &CancellationToken,
    ) {
        if self.cancel.is_stale(gen_id, tok) {
            return;
        }
        if st.full.trim().is_empty()
            && let Ok(Some(reply)) = core.store.run_assistant_reply(tid, run_id)
            && !reply.trim().is_empty()
        {
            for part in st.chunker.push_delta(&reply) {
                if !send_tts(tts_tx, tok, part).await {
                    return;
                }
            }
            st.full = reply;
        }
        if let Some(tail) = st.chunker.flush()
            && !send_tts(tts_tx, tok, tail).await
        {
            return;
        }
        let done = st.full.trim();
        if !done.is_empty() && !self.cancel.is_stale(gen_id, tok) {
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
        let opts = core
            .voice_config()
            .map(|c| self.tts_options.or_config(&c))
            .unwrap_or_else(|_| self.tts_options.clone());

        let mut cursor = match core.thread_latest_seq(&tid) {
            Ok(seq) => seq,
            Err(err) => return self.emit_error(&session_id, gen_id, &tok, err.to_string()),
        };
        let mut wake = core.subscribe_thread_events(&tid);
        let routing_guard = self.cancel.begin_routing(gen_id, &tid);
        let locale = opts.locale.clone().unwrap_or_else(|| "en-US".into());
        let tx = FinalTranscript {
            session_id: session_id.clone(),
            text,
            duration_ms: 0,
            engine: PipelineEngineKind::OsNative,
            locale,
        };
        let run = match core.route_voice_transcript(&tid, &tx, None).await {
            Ok(Some(run)) => {
                self.cancel.finish_routing(gen_id, Some(run.id.clone()));
                drop(routing_guard);
                run
            }
            Ok(None) => return,
            Err(err) => return self.emit_error(&session_id, gen_id, &tok, err.to_string()),
        };
        if self.cancel.is_stale(gen_id, &tok) {
            return;
        }

        let (tts_tx, tts_rx) = mpsc::channel::<String>(TTS_QUEUE_CAPACITY);
        tokio::spawn(self.clone().drain_tts(tts_rx, opts, gen_id, tok.clone()));

        let mut st = TurnStreamState::new();
        while !self.cancel.is_stale(gen_id, &tok) {
            match self
                .drain_batch(
                    &core,
                    &tid,
                    &run.id,
                    &mut cursor,
                    &mut st,
                    &tts_tx,
                    gen_id,
                    &tok,
                )
                .await
            {
                BatchOutcome::Continue => continue,
                BatchOutcome::Stale => return,
                BatchOutcome::Error(msg) => return self.emit_error(&session_id, gen_id, &tok, msg),
                BatchOutcome::Finished { cancelled } => {
                    if !cancelled {
                        self.flush_turn(&core, &tid, &run.id, &mut st, &tts_tx, gen_id, &tok)
                            .await;
                    }
                    return;
                }
                BatchOutcome::Empty => {}
            }
            if let Ok(latest) = core.store.run(&run.id)
                && matches!(
                    latest.state,
                    RunState::Completed | RunState::Failed | RunState::Cancelled
                )
            {
                // Final drain before terminal handling so tail deltas persisted right before
                // completion/failure are never lost in a poll race.
                loop {
                    match self
                        .drain_batch(
                            &core,
                            &tid,
                            &run.id,
                            &mut cursor,
                            &mut st,
                            &tts_tx,
                            gen_id,
                            &tok,
                        )
                        .await
                    {
                        BatchOutcome::Continue => continue,
                        BatchOutcome::Stale => return,
                        BatchOutcome::Error(msg) => {
                            return self.emit_error(&session_id, gen_id, &tok, msg);
                        }
                        BatchOutcome::Finished { cancelled } => {
                            if !cancelled {
                                self.flush_turn(
                                    &core, &tid, &run.id, &mut st, &tts_tx, gen_id, &tok,
                                )
                                .await;
                            }
                            return;
                        }
                        BatchOutcome::Empty => break,
                    }
                }
                match latest.state {
                    RunState::Completed => {
                        self.flush_turn(&core, &tid, &run.id, &mut st, &tts_tx, gen_id, &tok)
                            .await;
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

    async fn drain_tts(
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
