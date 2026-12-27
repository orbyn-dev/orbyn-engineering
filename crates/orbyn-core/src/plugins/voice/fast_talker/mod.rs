//! Dual-Brain Fast Voice Companion: `<1.5s` streaming conversational replies paired with
//! asynchronous Chief of Staff delegation via `delegate_task`, `steer_task`, `task_status`,
//! and `stop_task`.

pub(super) mod controls;
mod handoff;
mod prompt;
mod resolve;
#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use orbyn_harness::{ModelChunk, ToolOutcome, ToolProposal, ToolResult};
use orbyn_voice::live::{LiveToolSpec, VoiceTurnNoticeKind};
use serde_json::Value;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use self::prompt::{build_fast_talker_context, build_fast_talker_system_prompt};
pub(crate) use self::resolve::{resolve_chief_chat_client, resolve_fast_talker_client};

use super::live_hybrid_router::{LocalHybridRouter, SentenceChunker, TtsSpeakOptions};
use super::live_tools::{collapse_whitespace, execute_talker_tool, truncate_chars};
use crate::app::Core;
use crate::util::new_id;

pub const VOICE_MEMORY_MAX_TURNS: usize = 12;
pub const VOICE_MEMORY_MAX_TOTAL_CHARS: usize = 4_000;
pub const VOICE_MEMORY_MAX_TURN_CHARS: usize = 480;

const FAST_TALKER_STREAM_CAP: usize = 32;
const MAX_TOOL_CALLS_PER_TURN: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceTurnRole {
    User,
    Assistant,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceTurn {
    pub role: VoiceTurnRole,
    pub text: String,
}

/// Bounded in-session ring buffer for multi-turn Fast Companion memory.
#[derive(Default)]
pub struct VoiceMemory {
    turns: VecDeque<VoiceTurn>,
    total_chars: usize,
    account: Option<(String, u64)>,
    handoff: Option<orbyn_voice::live::ChiefHandoffReceipt>,
}

impl VoiceMemory {
    pub fn push(&mut self, role: VoiceTurnRole, text: &str) {
        let compact = collapse_whitespace(text);
        if compact.is_empty() {
            return;
        }
        let text = truncate_chars(&compact, VOICE_MEMORY_MAX_TURN_CHARS);
        self.total_chars += text.chars().count();
        self.turns.push_back(VoiceTurn { role, text });
        while self.turns.len() > VOICE_MEMORY_MAX_TURNS
            || self.total_chars > VOICE_MEMORY_MAX_TOTAL_CHARS
        {
            let Some(ev) = self.turns.pop_front() else {
                break;
            };
            self.total_chars = self.total_chars.saturating_sub(ev.text.chars().count());
        }
    }
    pub fn snapshot(&self) -> Vec<VoiceTurn> {
        self.turns.iter().cloned().collect()
    }
    pub fn clear(&mut self) {
        self.account = None;
        self.handoff = None;
        self.turns.clear();
        self.total_chars = 0;
    }
}

#[derive(Clone, Debug)]
pub struct FastTalkerRequest {
    pub turn_id: String,
    pub system_prompt: String,
    pub history: Vec<VoiceTurn>,
    pub user_prompt: String,
    pub tools: Vec<LiveToolSpec>,
    pub tool_results: Vec<ToolResult>,
}

/// Outcome of one [`FastTalkerBrain::run_turn`] attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FastTalkerOutcome {
    Handled,
    FallbackToDirectThread,
}

/// Testable streaming model boundary for [`FastTalkerBrain`].
#[async_trait]
pub trait FastTalkerModelClient: Send + Sync {
    fn model_id(&self) -> &str;
    fn account(&self) -> Option<(String, u64)> {
        None
    }
    async fn stream_turn(
        &self,
        request: &FastTalkerRequest,
        chunks: mpsc::Sender<ModelChunk>,
        cancel: CancellationToken,
    ) -> Result<(), String>;
}

struct TurnSink<'a> {
    router: &'a LocalHybridRouter,
    gen_id: u64,
    tok: &'a CancellationToken,
    tts_tx: mpsc::Sender<String>,
    chunker: SentenceChunker,
    full: String,
}

impl<'a> TurnSink<'a> {
    fn is_stale(&self) -> bool {
        self.router.is_stale(self.gen_id, self.tok)
    }

    async fn emit_delta(&mut self, delta: &str) -> bool {
        if delta.is_empty() || self.is_stale() {
            return false;
        }
        self.full.push_str(delta);
        self.router.emit_assistant_text(delta.to_owned(), false);
        for part in self.chunker.push_delta(delta) {
            if !self
                .router
                .send_tts_sentence(&self.tts_tx, self.tok, part)
                .await
            {
                return false;
            }
        }
        true
    }

    async fn stream_round(
        &mut self,
        client: &Arc<dyn FastTalkerModelClient>,
        req: FastTalkerRequest,
    ) -> (Vec<ToolProposal>, Option<String>, bool) {
        let (tx, mut rx) = mpsc::channel::<ModelChunk>(FAST_TALKER_STREAM_CAP);
        let (c_ref, c_tok) = (Arc::clone(client), self.tok.clone());
        let handle = tokio::spawn(async move { c_ref.stream_turn(&req, tx, c_tok).await });
        let (mut calls, mut error, mut cancelled) = (Vec::new(), None, false);
        let mut sep = !self.full.is_empty() && !self.full.ends_with(char::is_whitespace);
        loop {
            let chunk = tokio::select! {
                biased;
                () = self.tok.cancelled() => { cancelled = true; break; }
                c = rx.recv() => c,
            };
            let Some(chunk) = chunk else { break };
            if self.is_stale() {
                cancelled = true;
                break;
            }
            match chunk {
                ModelChunk::TextDelta(d) | ModelChunk::LeftoverText(d) if !d.is_empty() => {
                    let s = if sep && !d.starts_with(char::is_whitespace) {
                        format!(" {d}")
                    } else {
                        d
                    };
                    sep = false;
                    if !self.emit_delta(&s).await {
                        cancelled = true;
                        break;
                    }
                }
                ModelChunk::ToolCall(p) => calls.push(p),
                ModelChunk::Error(m) => {
                    error = Some(m);
                    break;
                }
                _ => {}
            }
        }
        if cancelled || self.is_stale() {
            handle.abort();
            return (Vec::new(), None, true);
        }
        if let Ok(Err(e)) = handle.await
            && error.is_none()
        {
            error = Some(e);
        }
        (calls, error, false)
    }
}

fn chief_turn_id(session: &str, generation: u64) -> String {
    format!("voice-{session}-{generation}")
}

pub(super) struct FastTalkerBrain;

impl FastTalkerBrain {
    /// Executes one conversational voice turn via `client`, streaming text deltas to captions and
    /// sentence-chunked TTS, running Talker tools via `execute_talker_tool` (without marking
    /// delegated runs as router-owned so proactive announcements stay enabled), and updating `memory`.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn run_turn(
        router: &LocalHybridRouter,
        core: &Arc<Core>,
        tid: &str,
        user_text: String,
        client: Arc<dyn FastTalkerModelClient>,
        tools: Vec<LiveToolSpec>,
        opts: TtsSpeakOptions,
        memory: &Arc<Mutex<VoiceMemory>>,
        gen_id: u64,
        tok: &CancellationToken,
    ) -> FastTalkerOutcome {
        if router.is_stale(gen_id, tok) {
            return FastTalkerOutcome::Handled;
        }
        router.emit_notice(gen_id, tok, VoiceTurnNoticeKind::Thinking, "Thinking…");
        let session_id = if router.chief_chat {
            let Some(session) = core.voice.inner.live.active_session_snapshot() else {
                return FastTalkerOutcome::Handled;
            };
            Some(session.session_id)
        } else {
            None
        };
        let turn_id = session_id.as_ref().map_or_else(
            || format!("voice-fast-{}", new_id()),
            |session| chief_turn_id(session, gen_id),
        );
        let system_prompt = if tools.is_empty() {
            "You are Orbyn’s voice companion. Give short conversational answers. You cannot inspect a repository, run tasks or control the computer. Direct action requests to the Chief chat.".to_owned()
        } else if router.chief_chat {
            handoff::PROMPT.to_owned()
        } else {
            build_fast_talker_system_prompt(&build_fast_talker_context(
                core,
                tid,
                opts.locale.as_deref(),
            ))
        };
        let lock_mem = || {
            memory
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        let account = client.account();
        let (history, mut previous) = {
            let mut mem = lock_mem();
            if router.is_stale(gen_id, tok) {
                return FastTalkerOutcome::Handled;
            }
            if mem.account != account {
                if let Some(session) = session_id.as_deref() {
                    core.voice.inner.live.clear_handoff(session);
                }
                mem.clear();
                mem.account = account.clone();
            }
            // Disarm the old target before a new request can fail or be interrupted.
            if router.chief_chat && handoff::task(&user_text).is_some() {
                mem.handoff = None;
            }
            (mem.snapshot(), mem.handoff.clone())
        };
        let mut sink = TurnSink {
            router,
            gen_id,
            tok,
            tts_tx: router.spawn_tts_drain(opts, gen_id, tok.clone()),
            chunker: SentenceChunker::default(),
            full: String::new(),
        };
        let mut req = FastTalkerRequest {
            turn_id,
            system_prompt,
            history,
            user_prompt: user_text.clone(),
            tools,
            tool_results: Vec::new(),
        };
        tracing::debug!(model = %client.model_id(), tools = req.tools.len(), history = req.history.len(), "fast voice companion turn");
        let (calls, err, cancelled) = if let Some(session) = session_id.as_deref()
            && let Some(action) = controls::parse(&user_text, previous.as_ref(), gen_id)
        {
            if sink.is_stale() {
                return FastTalkerOutcome::Handled;
            }
            let summary = controls::apply(
                core,
                tid,
                session,
                client.as_ref(),
                previous.as_mut(),
                action,
            );
            if let Some(receipt) = previous {
                let mut mem = lock_mem();
                if mem.account == account && !sink.is_stale() {
                    mem.handoff = Some(receipt);
                }
            }
            if !sink.emit_delta(summary).await {
                return FastTalkerOutcome::Handled;
            }
            (vec![], None, false)
        } else {
            sink.stream_round(&client, req.clone()).await
        };
        if cancelled || sink.is_stale() {
            return FastTalkerOutcome::Handled;
        }
        if req.tools.is_empty()
            && (err.is_some() || !calls.is_empty() || sink.full.trim().is_empty())
        {
            return FastTalkerOutcome::FallbackToDirectThread;
        }
        if let Some(session_id) = session_id {
            if err.is_some() {
                return FastTalkerOutcome::FallbackToDirectThread;
            }
            if !calls.is_empty() {
                // A failed or ambiguous newer handoff must not retarget the previous run.
                {
                    let mut mem = lock_mem();
                    if mem.account != account || sink.is_stale() {
                        return FastTalkerOutcome::Handled;
                    }
                    mem.handoff = None;
                }
                let valid = matches!(calls.as_slice(), [call] if call.name == "delegate_task" && call.arguments.as_object().is_some_and(|args| args.is_empty()));
                let summary =
                    if !valid || !sink.full.is_empty() || handoff::task(&user_text).is_none() {
                        "What specific task should I send to Chief?"
                    } else if let Ok(receipt) =
                        handoff::dispatch(core, tid, &session_id, &req, client.as_ref())
                    {
                        if sink.is_stale() {
                            return FastTalkerOutcome::Handled;
                        }
                        let status = match receipt.state.as_str() {
                            "held" => "The task is on hold in the Chief chat.",
                            "queued" => "The task is queued in the Chief chat.",
                            "unavailable" => "Check the Chief chat for the status of that request.",
                            _ => "Chief received that request.",
                        };
                        if let Some(owner) = account.clone()
                            && core.voice.inner.live.follow_handoff(
                                core,
                                receipt.clone(),
                                owner,
                                gen_id,
                            )
                        {
                            let mut mem = lock_mem();
                            if mem.account == account && !sink.is_stale() {
                                mem.handoff = Some(receipt);
                            }
                        }
                        status
                    } else {
                        "I couldn't confirm the handoff. Check the Chief chat before trying again."
                    };
                if !sink.emit_delta(summary).await {
                    return FastTalkerOutcome::Handled;
                }
            }
        }
        let mut save_to_memory = true;
        if let Some(err) = err {
            if sink.full.trim().is_empty() && calls.is_empty() {
                tracing::warn!(model = %client.model_id(), error = %err, "fast voice companion failed before output; falling back");
                return FastTalkerOutcome::FallbackToDirectThread;
            }
            tracing::warn!(model = %client.model_id(), error = %err, "fast voice companion errored mid-stream; skipping memory");
            save_to_memory = false;
        }

        if !router.chief_chat && !calls.is_empty() {
            let (mut results, mut fallbacks) = (Vec::new(), Vec::new());
            for p in calls.into_iter().take(MAX_TOOL_CALLS_PER_TURN) {
                if sink.is_stale() {
                    return FastTalkerOutcome::Handled;
                }
                let out = execute_talker_tool(core, Some(tid), &p.name, &p.arguments).await;
                if sink.is_stale() {
                    return FastTalkerOutcome::Handled;
                }
                let ok = out.get("ok").and_then(Value::as_bool).unwrap_or(false);
                let summary = out
                    .get("spoken_summary")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                if ok && matches!(p.name.as_str(), "delegate_task" | "steer_task") {
                    let msg = summary
                        .as_deref()
                        .unwrap_or("Started working in the background.");
                    router.emit_notice(gen_id, tok, VoiceTurnNoticeKind::WorkingInBackground, msg);
                }
                if let Some(s) = summary {
                    fallbacks.push(s);
                }
                let content = serde_json::to_string(&out).unwrap_or_else(|_| out.to_string());
                results.push(ToolResult {
                    call_id: p.call_id,
                    name: p.name,
                    arguments: Some(p.arguments),
                    outcome: ToolOutcome::Completed {
                        content,
                        truncated: false,
                    },
                });
            }
            let before = sink.full.len();
            req.tool_results = results;
            let (_, err2, cancelled2) = sink.stream_round(&client, req).await;
            if cancelled2 || sink.is_stale() {
                return FastTalkerOutcome::Handled;
            }
            if let Some(err2) = err2 {
                tracing::warn!(model = %client.model_id(), error = %err2, "fast voice companion round 2 errored");
                if !sink.full[before..].trim().is_empty() {
                    save_to_memory = false;
                }
            }
            if sink.full[before..].trim().is_empty()
                && !fallbacks.is_empty()
                && !sink.emit_delta(&fallbacks.join(" ")).await
            {
                return FastTalkerOutcome::Handled;
            }
        }

        if sink.is_stale() {
            return FastTalkerOutcome::Handled;
        }
        if let Some(tail) = sink.chunker.flush()
            && !router.send_tts_sentence(&sink.tts_tx, tok, tail).await
        {
            return FastTalkerOutcome::Handled;
        }
        let done = sink.full.trim().to_owned();
        if !done.is_empty() && !sink.is_stale() {
            if save_to_memory {
                let mut mem = lock_mem();
                if mem.account != account || sink.is_stale() {
                    return FastTalkerOutcome::Handled;
                }
                mem.push(VoiceTurnRole::User, &user_text);
                mem.push(VoiceTurnRole::Assistant, &done);
            }
            router.emit_assistant_text(done, true);
        }
        FastTalkerOutcome::Handled
    }
}
