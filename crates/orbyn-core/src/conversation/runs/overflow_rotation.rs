//! Automatic context-overflow session rotation (`OverflowRotation`).

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

use orbyn_contracts::{
    AgUiEvent, ContextHandoff, ContextHandoffStrategy, HandoffStatus, HistoricalItem,
    HistoricalItemKind, ModelSelection, Thread,
};
use serde_json::{Value, json};

use crate::{
    agents::{
        context_recovery::{CompactionRoute, record_handoff_saved, route_for},
        driver::{EngineDriver, GoalAction, RunKind},
        engines::warm::WarmEntry,
        selection,
    },
    crew::channel_runner::restore::{extract_thread_items, truncate_utf8_prefix},
    error::{CoreError, Result},
    store::Store,
    util::{new_id, now},
};

use super::RunManager;

pub const FALLBACK_MODEL_WINDOW_TOKENS: u64 = 128_000;
pub const IMAGE_ATTACHMENT_TOKENS: u64 = 8_192;
pub const OTHER_ATTACHMENT_TOKENS: u64 = 4_096;
pub const MIN_WORK_RESERVE_TOKENS: u64 = 16_000;
pub const CONSERVATIVE_BYTES_PER_TOKEN: usize = 2;

const IMAGE_EXTS: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "gif", "bmp", "svg", "avif", "heic", "tiff", "tif",
];
pub(super) const BG_WAIT_MSG: &str = "Background work is still running in this session, so it cannot rotate to a fresh context yet. Wait for it to finish or stop the background task before retrying.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OverflowCheckInput<'a> {
    pub model_window_tokens: Option<u64>,
    pub native_used_tokens: Option<u64>,
    pub prompt_text: &'a str,
    pub image_attachments: usize,
    pub other_attachments: usize,
    pub has_active_background_work: bool,
    pub auto_rotate_enabled: bool,
    pub token_cap_override: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OverflowDecision {
    ProceedInCurrentSession,
    RotateWithHandoff {
        fresh_budget_tokens: u64,
        fresh_budget_bytes: usize,
    },
    WaitForBackgroundWork {
        message: String,
    },
    RejectPromptTooLarge {
        required_tokens: u64,
        model_window_tokens: u64,
        message: String,
    },
}

pub fn estimate_text_tokens(text: &str) -> u64 {
    (text.len() as u64).div_ceil(CONSERVATIVE_BYTES_PER_TOKEN as u64)
}

pub fn estimate_prompt_tokens(prompt: &str, images: usize, others: usize) -> u64 {
    let i = (images as u64).saturating_mul(IMAGE_ATTACHMENT_TOKENS);
    let o = (others as u64).saturating_mul(OTHER_ATTACHMENT_TOKENS);
    estimate_text_tokens(prompt)
        .saturating_add(i)
        .saturating_add(o)
}

pub fn effective_model_window(model_window: Option<u64>, cap_override: Option<u64>) -> u64 {
    let real = model_window.filter(|&w| w > 0);
    let cap = cap_override
        .filter(|&c| c > 0)
        .map(|c| real.map_or(c, |w| c.min(w)));
    cap.or(real).unwrap_or(FALLBACK_MODEL_WINDOW_TOKENS)
}

/// Work reserve: `min(max(16_000, ceil(window/4) if unmeasured else 0), ceil(window/2))`.
pub fn work_reserve_tokens(window: u64, native_used_tokens: Option<u64>) -> u64 {
    let unmeasured = if native_used_tokens.is_none() {
        window.div_ceil(4)
    } else {
        0
    };
    MIN_WORK_RESERVE_TOKENS
        .max(unmeasured)
        .min(window.div_ceil(2))
}

pub fn fresh_handoff_budget(window: u64, prompt_tokens: u64) -> (u64, usize) {
    let tokens = window
        .saturating_sub(prompt_tokens)
        .saturating_sub(work_reserve_tokens(window, None));
    let bytes = usize::try_from(tokens.saturating_mul(CONSERVATIVE_BYTES_PER_TOKEN as u64))
        .unwrap_or(usize::MAX);
    (tokens, bytes)
}

pub fn evaluate_overflow(input: &OverflowCheckInput<'_>) -> OverflowDecision {
    let win = effective_model_window(input.model_window_tokens, input.token_cap_override);
    let req = estimate_prompt_tokens(
        input.prompt_text,
        input.image_attachments,
        input.other_attachments,
    );
    if req > win {
        let message = format!(
            "Message and attachments (~{req} tokens) exceed this model's context window ({win} tokens). Shorten the message or choose a larger-context model."
        );
        return OverflowDecision::RejectPromptTooLarge {
            required_tokens: req,
            model_window_tokens: win,
            message,
        };
    }
    let used = input.native_used_tokens.unwrap_or(0);
    if used
        .saturating_add(req)
        .saturating_add(work_reserve_tokens(win, input.native_used_tokens))
        <= win
    {
        return OverflowDecision::ProceedInCurrentSession;
    }
    if input.has_active_background_work {
        return OverflowDecision::WaitForBackgroundWork {
            message: BG_WAIT_MSG.to_owned(),
        };
    }
    if !input.auto_rotate_enabled {
        return OverflowDecision::ProceedInCurrentSession;
    }
    let (fresh_budget_tokens, fresh_budget_bytes) = fresh_handoff_budget(win, req);
    OverflowDecision::RotateWithHandoff {
        fresh_budget_tokens,
        fresh_budget_bytes,
    }
}

/// True when the current session still has active background tasks or workflows.
pub(crate) fn has_active_background_work(store: &Store, tid: &str) -> Result<bool> {
    let mut b = 0;
    for n in [
        "thread.cleared",
        "engine.session_rotated",
        "engine.session_lost",
        "engine.session_restarted",
        "engine.switched",
    ] {
        if let Some(seq) = store.latest_custom_event_seq(tid, n)? {
            b = b.max(seq);
        }
    }
    let mut active = HashSet::new();
    for r in store.events_after(tid, b, u32::MAX)? {
        let AgUiEvent::Custom { name, value: v } = r.event else {
            continue;
        };
        let wf = name == "workflow.state";
        if !wf
            && !matches!(
                name.as_str(),
                "background.task.started" | "background.task.ended" | "background.stopped"
            )
        {
            continue;
        }
        let id = v
            .get(if wf { "toolCallId" } else { "taskId" })
            .or_else(|| v.get("taskId"))
            .and_then(Value::as_str);
        let Some(id) = id.filter(|s| !s.is_empty()) else {
            continue;
        };
        let add =
            name == "background.task.started" || (wf && v.get("state") == Some(&json!("running")));
        let k = format!("{}:{id}", if wf { 'w' } else { 't' });
        if add {
            active.insert(k);
        } else {
            active.remove(&k);
        }
    }
    Ok(!active.is_empty())
}

pub(crate) fn count_attachment_kinds(
    store: &Store,
    tid: &str,
    files: &[PathBuf],
) -> (usize, usize) {
    let stored: HashMap<_, _> = store
        .list_attachments(tid)
        .unwrap_or_default()
        .into_iter()
        .map(|(a, p)| (PathBuf::from(p), a.mime.starts_with("image/")))
        .collect();
    let is_img = |p: &PathBuf| {
        stored.get(p).copied().unwrap_or_else(|| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| IMAGE_EXTS.contains(&e.to_ascii_lowercase().as_str()))
        })
    };
    let imgs = files.iter().filter(|p| is_img(p)).count();
    (imgs, files.len() - imgs)
}

pub(crate) fn pack_handoff_items(
    pinned: Vec<HistoricalItem>,
    timeline: Vec<HistoricalItem>,
    max_bytes: usize,
) -> (Vec<HistoricalItem>, Vec<String>, u64, String) {
    use HistoricalItemKind::*;
    let (mut kept, mut om, mut used) = (Vec::new(), Vec::new(), 0usize);
    let mut take = |mut it: HistoricalItem, fb, dst: &mut Vec<HistoricalItem>, tr| {
        let need =
            it.role.as_deref().unwrap_or(fb).len() + 2 + it.text.len() + usize::from(used > 0);
        if used.saturating_add(need) <= max_bytes {
            used += need;
            dst.push(it);
            None
        } else if tr && dst.is_empty() && max_bytes > 16 {
            it.text = truncate_utf8_prefix(&it.text, max_bytes - 16).to_owned();
            it.truncated = true;
            used = 12 + it.text.len();
            dst.push(it);
            None
        } else {
            Some(it.id)
        }
    };
    for it in pinned {
        om.extend(take(it, "context", &mut kept, true));
    }
    let (mut rec, mut om_rec) = (Vec::new(), Vec::new());
    for it in timeline.into_iter().rev() {
        om_rec.extend(take(it, "event", &mut rec, false));
    }
    om.extend(om_rec.into_iter().rev());
    kept.extend(rec.into_iter().rev());
    let mut buf = String::new();
    for i in &kept {
        let tag = match i.kind {
            PinnedConstraint => i.role.as_deref().unwrap_or("constraint"),
            ActivePlan => "active_plan",
            CommandExecution => "outcome",
            FileChange => "file_change",
            Error => "error",
            UserMessage => "user",
            AssistantMessage => "assistant",
            ProposedPlan => "proposed_plan",
            RunInterruptResult => "interrupt",
        };
        if !buf.is_empty() {
            buf.push('\n');
        }
        buf.push_str(&format!("{tag}: {}", i.text));
    }
    let sum = truncate_utf8_prefix(&buf, max_bytes).to_owned();
    let n = om.len() as u64;
    (kept, om, n, sum)
}

pub(crate) fn pack_and_save_handoff(
    store: &Store,
    thread_id: &str,
    engines: (Option<String>, Option<String>),
    strategy: ContextHandoffStrategy,
    through_seq: i64,
    budget: (u64, usize),
    items: (Vec<HistoricalItem>, Vec<HistoricalItem>),
) -> Result<ContextHandoff> {
    let (included_items, omitted_item_ids, omitted_count, summary_text) =
        pack_handoff_items(items.0, items.1, budget.1);
    let handoff = ContextHandoff {
        id: new_id(),
        thread_id: thread_id.to_owned(),
        source_engine: engines.0,
        target_engine: engines.1,
        strategy,
        status: HandoffStatus::Ready,
        through_seq,
        estimated_tokens: estimate_text_tokens(&summary_text),
        summary_text,
        included_items,
        omitted_item_ids,
        omitted_count,
        token_budget: budget.0,
        created_at: now(),
        consumed_at: None,
        consumed_by_run_id: None,
    };
    store.create_context_handoff(&handoff)?;
    Ok(handoff)
}

impl RunManager {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn prepare_pre_turn_rotation(
        &self,
        thread: &Thread,
        run_id: &str,
        kind: &RunKind,
        retry: bool,
        driver: &dyn EngineDriver,
        chosen: &ModelSelection,
        prompt_text: &str,
        files: &[PathBuf],
        warm: &mut Option<WarmEntry>,
        resume: &mut Option<String>,
        handoff: &mut Option<String>,
    ) -> Result<()> {
        if retry {
            return Ok(());
        }
        let owns = || self.store.run_owns_engine(run_id);
        if *kind == RunKind::Turn
            && driver.family() == "codex"
            && resume.is_some()
            && let Some(prev) = self.store.last_session_model(&thread.id)?
            && selection::explicit_model(prev.as_deref())
                != selection::explicit_model(chosen.model.as_deref())
            && owns()?
        {
            let rot = self.reset_session_with_handoff(
                thread,
                run_id,
                "engine.session_rotated",
                json!({ "reason": "model_changed", "from": prev, "to": chosen.model }),
            )?;
            (*warm, *resume, *handoff) = (None, None, Some(rot));
        }
        if !matches!(kind, RunKind::Turn | RunKind::Goal(GoalAction::Set(_))) {
            return Ok(());
        }
        let (win, used, cap) = self
            .resolve_overflow_window(thread, chosen.model.as_deref())
            .await;
        let (imgs, other) = count_attachment_kinds(&self.store, &thread.id, files);
        let active = resume.is_some() && owns()?;
        let has_bg = if active {
            has_active_background_work(&self.store, &thread.id)?
        } else {
            false
        };
        let input = OverflowCheckInput {
            model_window_tokens: win,
            native_used_tokens: active.then_some(used).flatten(),
            prompt_text,
            image_attachments: imgs,
            other_attachments: other,
            has_active_background_work: has_bg,
            auto_rotate_enabled: !self.is_channel_bot(thread),
            token_cap_override: cap,
        };
        match evaluate_overflow(&input) {
            OverflowDecision::RejectPromptTooLarge { message, .. }
            | OverflowDecision::WaitForBackgroundWork { message } => {
                Err(CoreError::Invalid(message))
            }
            OverflowDecision::RotateWithHandoff {
                fresh_budget_tokens: t,
                fresh_budget_bytes: b,
            } if active => {
                let rec = self.commit_overflow_rotation(thread, Some(run_id), t, b)?;
                (*warm, *resume, *handoff) = (
                    None,
                    None,
                    (!rec.summary_text.is_empty()).then_some(rec.summary_text),
                );
                Ok(())
            }
            OverflowDecision::ProceedInCurrentSession
            | OverflowDecision::RotateWithHandoff { .. } => Ok(()),
        }
    }

    pub(super) fn commit_overflow_rotation(
        &self,
        thread: &Thread,
        run_id: Option<&str>,
        tokens: u64,
        bytes: usize,
    ) -> Result<ContextHandoff> {
        let (s, tid) = (&self.store, &thread.id);
        let seq = s.latest_seq(tid)?;
        let items = extract_thread_items(s, tid, Some(&thread.project_id), seq);
        let eng = (Some(thread.engine.clone()), Some(thread.engine.clone()));
        let strat = ContextHandoffStrategy::OverflowRotation;
        let h = pack_and_save_handoff(s, tid, eng, strat, seq, (tokens, bytes), items)?;
        match run_id {
            Some(rid) => s.set_run_handoff(rid, &h.summary_text)?,
            None => {
                s.set_handoff(tid, &h.summary_text)?;
                s.clear_engine_session(tid)?;
            }
        }
        let rot = json!({"reason": "context_overflow", "handoffId": h.id, "strategy": "overflow_rotation", "freshBudgetTokens": h.token_budget});
        s.note_thread_event(tid, "engine.session_rotated", rot)?;
        let ch = json!({"id": h.id, "threadId": h.thread_id, "strategy": "overflow_rotation", "status": "ready", "throughSeq": h.through_seq, "includedCount": h.included_items.len(), "omittedCount": h.omitted_count, "estimatedTokens": h.estimated_tokens, "tokenBudget": h.token_budget});
        s.note_thread_event(tid, "context.handoff", ch)?;
        let drv = self.engines.driver(&thread.engine);
        let route = drv.map_or_else(
            |_| CompactionRoute::unsupported(),
            |d| route_for(s, &thread.engine, d.as_ref()),
        );
        if let Err(error) = record_handoff_saved(s, thread, run_id, &route, &h.summary_text, None) {
            tracing::warn!(%error, thread = %tid, "could not record overflow rotation handoff");
        }
        Ok(h)
    }
}

#[cfg(test)]
pub(super) mod tests;
