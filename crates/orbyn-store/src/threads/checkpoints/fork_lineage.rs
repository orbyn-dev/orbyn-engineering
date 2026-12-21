//! Ancestor-chain fork history walker, merge-back delta summaries, and live-aware side-chat handoffs.

use std::collections::{HashMap, HashSet};

use orbyn_contracts::{
    AgUiEvent, ContextHandoff, ContextHandoffStrategy, HandoffStatus, HistoricalItem,
    HistoricalItemKind, ThreadEvent,
};
use rusqlite::{OptionalExtension, params};

use super::HANDOFF_BUDGET_CHARS;
use crate::{
    Store,
    error::{CoreError, Result},
    util::{new_id, now},
};

/// Maximum characters allowed in a `SideChatContext` framing + activity digest handoff.
pub const SIDE_CHAT_FRAMING_MAX_CHARS: usize = 8_000;
const MAX_FORK_LINEAGE_DEPTH: usize = 32;
const MAX_TOOL_TEXT_CHARS: usize = 240;

fn classify_tool_kind(name: &str) -> Option<HistoricalItemKind> {
    let l = name.to_ascii_lowercase();
    const FILE: &str = "write,edit,multiedit,multi_edit,notebookedit,apply_patch,patch,filechange,file_change,write_file,write_to_file,replace_file_content,multi_replace_file_content,create_file,delete_file,str_replace_editor";
    const CMD: &str =
        "bash,shell,sh,zsh,exec,command,commandexecution,command_execution,run_command,terminal";
    if FILE.split(',').any(|t| t == l) {
        return Some(HistoricalItemKind::FileChange);
    }
    (CMD.split(',').any(|t| t == l)
        || ["bash", "shell", "command", "test"]
            .iter()
            .any(|k| l.contains(k)))
    .then_some(HistoricalItemKind::CommandExecution)
}

fn truncate_chars(input: &str, max: usize, keep_tail: bool) -> (String, bool) {
    let n = input.chars().count();
    if n <= max {
        return (input.to_owned(), false);
    }
    if max <= 1 {
        return (
            if max == 1 {
                "…".into()
            } else {
                String::new()
            },
            true,
        );
    }
    let out = if keep_tail {
        std::iter::once('…')
            .chain(input.chars().skip(n - max + 1))
            .collect()
    } else {
        input
            .chars()
            .take(max - 1)
            .chain(std::iter::once('…'))
            .collect()
    };
    (out, true)
}

fn format_item_line(item: &HistoricalItem) -> String {
    let tag = match item.kind {
        HistoricalItemKind::UserMessage => "user:",
        HistoricalItemKind::AssistantMessage => "assistant:",
        HistoricalItemKind::CommandExecution => "[command]",
        HistoricalItemKind::FileChange => "[file]",
        HistoricalItemKind::Error => "[error]",
        HistoricalItemKind::ActivePlan | HistoricalItemKind::ProposedPlan => "[plan]",
        HistoricalItemKind::RunInterruptResult => "[interrupt]",
        HistoricalItemKind::PinnedConstraint => "[constraint]",
    };
    format!("{tag} {}", item.text)
}

pub(crate) fn pack_handoff_items(
    items: Vec<HistoricalItem>,
    max_chars: usize,
) -> (String, Vec<HistoricalItem>, Vec<String>, u64) {
    if items.is_empty() || max_chars == 0 {
        let omitted: Vec<String> = items.into_iter().map(|i| i.id).collect();
        let count = omitted.len() as u64;
        return (String::new(), Vec::new(), omitted, count);
    }
    let (mut used, mut kept_rev, mut omitted_rev) = (0usize, Vec::new(), Vec::new());
    for mut item in items.into_iter().rev() {
        let line = format_item_line(&item);
        let chars = line.chars().count();
        let sep = usize::from(!kept_rev.is_empty());
        if omitted_rev.is_empty() && used + sep + chars <= max_chars {
            used += sep + chars;
            kept_rev.push((item, line));
        } else if kept_rev.is_empty() && omitted_rev.is_empty() {
            let prefix = chars.saturating_sub(item.text.chars().count());
            let (trimmed, trunc) =
                truncate_chars(&item.text, max_chars.saturating_sub(prefix), true);
            item.text = trimmed;
            item.truncated |= trunc;
            let final_line = truncate_chars(&format_item_line(&item), max_chars, true).0;
            used = final_line.chars().count();
            kept_rev.push((item, final_line));
        } else {
            omitted_rev.push(item.id);
        }
    }
    kept_rev.reverse();
    omitted_rev.reverse();
    let count = omitted_rev.len() as u64;
    let (included, lines): (Vec<_>, Vec<_>) = kept_rev.into_iter().unzip();
    (lines.join("\n"), included, omitted_rev, count)
}

fn mk_item(
    s: (&str, i64, Option<&str>, &str),
    kind: HistoricalItemKind,
    id: String,
    text: String,
) -> HistoricalItem {
    let role = match kind {
        HistoricalItemKind::UserMessage => "user",
        HistoricalItemKind::Error | HistoricalItemKind::RunInterruptResult => "system",
        _ => "assistant",
    };
    HistoricalItem {
        id,
        kind,
        role: Some(role.into()),
        thread_id: s.0.to_owned(),
        run_id: s.2.map(str::to_owned),
        seq: s.1,
        ts: s.3.to_owned(),
        text,
        status: None,
        truncated: false,
    }
}

fn append_bounded(item: &mut HistoricalItem, sep: &str, seg: &str) {
    if !seg.trim().is_empty() {
        let (t, tr) = truncate_chars(
            &format!("{}{sep}{}", item.text, seg.trim()),
            MAX_TOOL_TEXT_CHARS,
            false,
        );
        (item.text, item.truncated) = (t, item.truncated || tr);
    }
}

fn push_trunc(
    items: &mut Vec<HistoricalItem>,
    s: (&str, i64, Option<&str>, &str),
    kind: HistoricalItemKind,
    id: String,
    raw: &impl ToString,
    status: Option<&str>,
) {
    let (text, trunc) = truncate_chars(&raw.to_string(), MAX_TOOL_TEXT_CHARS, false);
    let mut item = mk_item(s, kind, id, text);
    (item.status, item.truncated) = (status.map(str::to_owned), trunc);
    items.push(item);
}

fn events_to_historical_items(tid: &str, events: &[ThreadEvent]) -> Vec<HistoricalItem> {
    let (mut items, mut msgs, mut tools) =
        (Vec::<HistoricalItem>::new(), HashMap::new(), HashMap::new());
    for ev in events {
        let s = (tid, ev.seq, ev.run_id.as_deref(), ev.ts.as_str());
        let mut push = |kind, id: String, text: String| -> usize {
            items.push(mk_item(s, kind, id, text));
            items.len() - 1
        };
        match &ev.event {
            AgUiEvent::TextMessageStart { message_id, role } => {
                let kind = if role == "user" {
                    HistoricalItemKind::UserMessage
                } else {
                    HistoricalItemKind::AssistantMessage
                };
                let idx = *msgs
                    .entry(message_id.clone())
                    .or_insert_with(|| push(kind, message_id.clone(), String::new()));
                (items[idx].role, items[idx].kind) = (Some(role.clone()), kind);
            }
            AgUiEvent::TextMessageContent { message_id, delta } => {
                let (k, id) = (HistoricalItemKind::AssistantMessage, message_id.clone());
                let idx = *msgs
                    .entry(id.clone())
                    .or_insert_with(|| push(k, id, String::new()));
                items[idx].text.push_str(delta);
            }
            AgUiEvent::TextMessageEnd { message_id } => {
                if let Some(&idx) = msgs.get(message_id) {
                    items[idx].status = Some("completed".into());
                }
            }
            AgUiEvent::ToolCallStart {
                tool_call_id,
                tool_call_name,
            } => {
                if let Some(kind) = classify_tool_kind(tool_call_name) {
                    let idx = push(kind, tool_call_id.clone(), tool_call_name.clone());
                    items[idx].status = Some("started".into());
                    tools.insert(tool_call_id.clone(), (idx, false));
                }
            }
            AgUiEvent::ToolCallArgs {
                tool_call_id,
                delta,
            } => {
                if let Some(&(idx, has)) = tools.get(tool_call_id)
                    && !delta.trim().is_empty()
                {
                    append_bounded(&mut items[idx], if has { "" } else { " " }, delta);
                    tools.insert(tool_call_id.clone(), (idx, true));
                }
            }
            AgUiEvent::ToolCallEnd { tool_call_id } => {
                if let Some(&(idx, _)) = tools.get(tool_call_id) {
                    items[idx].status = Some("completed".into());
                }
            }
            AgUiEvent::ToolCallResult {
                tool_call_id,
                content,
                ..
            } => {
                if let Some(&(idx, _)) = tools.get(tool_call_id) {
                    items[idx].status = Some("completed".into());
                    append_bounded(&mut items[idx], " -> ", content);
                }
            }
            AgUiEvent::RunError { message, code } => {
                let text = code
                    .as_ref()
                    .map_or_else(|| message.clone(), |c| format!("[{c}] {message}"));
                let id = format!("{tid}:err:{}", ev.seq);
                push_trunc(
                    &mut items,
                    s,
                    HistoricalItemKind::Error,
                    id,
                    &text,
                    Some("error"),
                );
            }
            AgUiEvent::ActivitySnapshot {
                message_id,
                activity_type,
                content,
                ..
            } if activity_type == "plan" || activity_type == "proposed_plan" => {
                let kind = match activity_type.as_str() {
                    "proposed_plan" => HistoricalItemKind::ProposedPlan,
                    _ => HistoricalItemKind::ActivePlan,
                };
                let id = format!("{tid}:{message_id}:{}", ev.seq);
                push_trunc(&mut items, s, kind, id, content, None);
            }
            AgUiEvent::RunFinished {
                run_id,
                outcome: Some(outcome),
                ..
            } if outcome.get("type").and_then(serde_json::Value::as_str) == Some("interrupt") => {
                let id = format!("{tid}:interrupt:{run_id}");
                let kind = HistoricalItemKind::RunInterruptResult;
                push_trunc(&mut items, s, kind, id, outcome, Some("interrupted"));
            }
            _ => {}
        }
    }
    items.retain(|i| {
        !matches!(
            i.kind,
            HistoricalItemKind::UserMessage | HistoricalItemKind::AssistantMessage
        ) || !i.text.trim().is_empty()
    });
    items
}

fn make_handoff(
    tid: &str,
    eng: (Option<String>, Option<String>),
    strategy: ContextHandoffStrategy,
    seq: i64,
    packed: (String, Vec<HistoricalItem>, Vec<String>, u64),
) -> ContextHandoff {
    let (summary_text, included_items, omitted_item_ids, omitted_count) = packed;
    let is_side = matches!(strategy, ContextHandoffStrategy::SideChatContext);
    let chars = if is_side {
        SIDE_CHAT_FRAMING_MAX_CHARS
    } else {
        HANDOFF_BUDGET_CHARS
    };
    let token_budget = (chars as u64) / 4;
    ContextHandoff {
        id: new_id(),
        thread_id: tid.to_owned(),
        source_engine: eng.0,
        target_engine: eng.1,
        strategy,
        status: HandoffStatus::Ready,
        through_seq: seq,
        estimated_tokens: (summary_text.chars().count() as u64).div_ceil(4),
        summary_text,
        included_items,
        omitted_item_ids,
        omitted_count,
        token_budget,
        created_at: now(),
        consumed_at: None,
        consumed_by_run_id: None,
    }
}

impl Store {
    pub const SIDE_CHAT_FRAMING_MAX_CHARS: usize = SIDE_CHAT_FRAMING_MAX_CHARS;

    fn clear_seq_through(&self, thread_id: &str, through: i64) -> Result<i64> {
        Ok(self.reader().query_row(
            "SELECT MAX(seq) FROM thread_events WHERE thread_id = ?1 AND seq <= ?2 AND json_valid(event) AND json_extract(event, '$.type') = 'CUSTOM' AND json_extract(event, '$.name') = 'thread.cleared'",
            params![thread_id, through], |row| row.get::<_, Option<i64>>(0),
        ).optional()?.flatten().unwrap_or(0))
    }

    /// Maximum `seq` of parent events copied into `child_id` at fork time.
    fn fork_boundary_seq(&self, child_id: &str, parent_id: &str) -> Result<i64> {
        Ok(self.reader().query_row(
            "SELECT COALESCE(MAX(c.seq), 0) FROM thread_events c JOIN thread_events p ON p.thread_id = ?2 AND p.seq = c.seq AND p.ts = c.ts AND p.event = c.event
             WHERE c.thread_id = ?1 AND c.run_id IS NULL AND c.seq < COALESCE((SELECT MIN(seq) FROM thread_events WHERE thread_id = ?1 AND run_id IS NOT NULL), 9223372036854775807)",
            params![child_id, parent_id], |row| row.get(0),
        )?)
    }

    fn min_rewind_through_after(
        &self,
        thread_id: &str,
        after_seq: i64,
        through: i64,
    ) -> Result<i64> {
        let conn = self.reader();
        let mut stmt = conn.prepare_cached(
            "SELECT thread_id, seq, run_id, ts, event FROM thread_events WHERE thread_id = ?1 AND seq > ?2 AND seq <= ?3 AND json_valid(event) AND json_extract(event, '$.type') = 'CUSTOM' AND json_extract(event, '$.name') = 'thread.rewound' ORDER BY seq ASC",
        )?;
        let mut min_through = i64::MAX;
        for row in stmt.query_map(params![thread_id, after_seq, through], crate::event_row)? {
            let ev = row?;
            if let AgUiEvent::Custom { name, value } = &ev.event
                && name == "thread.rewound"
                && let Some(t) = value.get("through").and_then(serde_json::Value::as_i64)
                && t < ev.seq
            {
                min_through = min_through.min(t);
            }
        }
        Ok(min_through)
    }

    /// Walks the ancestor chain (`thread -> parent -> grandparent -> ...`, max depth 32),
    /// respecting fork points, `/clear` boundaries, rewinds, and cancelled runs, and returns
    /// deduplicated chronological `HistoricalItem`s across the lineage.
    pub fn read_fork_history_items(
        &self,
        thread_id: &str,
        through_seq: Option<i64>,
    ) -> Result<Vec<HistoricalItem>> {
        let initial = through_seq.map_or_else(|| self.latest_seq(thread_id), Ok)?;
        let (mut visited, mut segments) = (HashSet::new(), Vec::new());
        let mut cursor = Some((thread_id.to_owned(), initial));

        let cycle = || CoreError::Invalid("A thread cannot be its own ancestor.".into());
        while let Some((curr_id, curr_through)) = cursor.take() {
            if !visited.insert(curr_id.clone()) {
                return Err(cycle());
            }
            let (parent_thread_id, relation): (Option<String>, Option<String>) = self
                .reader()
                .query_row(
                    "SELECT parent_thread_id, relation FROM threads WHERE id = ?1",
                    [&curr_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?
                .ok_or_else(|| CoreError::NotFound("thread".into()))?;
            if curr_through <= 0 {
                break;
            }
            let clear_seq = self.clear_seq_through(&curr_id, curr_through)?;
            let effective = self.effective_handoff_events(&curr_id, curr_through, &[])?;
            if let Some(parent_id) = parent_thread_id
                .as_ref()
                .filter(|_| matches!(relation.as_deref(), Some("fork" | "side") | None))
            {
                if visited.contains(parent_id) {
                    return Err(cycle());
                }
                let fork_through = self.fork_boundary_seq(&curr_id, parent_id)?;
                if clear_seq > fork_through || fork_through <= 0 {
                    segments.push((curr_id, effective));
                    break;
                }
                let own: Vec<ThreadEvent> = effective
                    .into_iter()
                    .filter(|e| e.seq > fork_through)
                    .collect();
                let min_rw = self.min_rewind_through_after(&curr_id, fork_through, curr_through)?;
                let next_through = fork_through.min(curr_through).min(min_rw);
                segments.push((curr_id, own));
                if segments.len() >= MAX_FORK_LINEAGE_DEPTH || next_through <= 0 {
                    break;
                }
                cursor = Some((parent_id.clone(), next_through));
            } else {
                segments.push((curr_id, effective));
            }
        }

        segments.reverse();
        let (mut seen_runs, mut items) = (HashSet::new(), Vec::new());
        for (seg_tid, mut seg_events) in segments {
            seg_events.retain(|e| e.run_id.as_deref().is_none_or(|r| !seen_runs.contains(r)));
            seen_runs.extend(seg_events.iter().filter_map(|e| e.run_id.clone()));
            items.extend(events_to_historical_items(&seg_tid, &seg_events));
        }
        Ok(items)
    }

    /// Builds a structured `FullThreadSummary` handoff from the fork's ancestor-chain history.
    pub fn build_fork_handoff(
        &self,
        tid: &str,
        through_seq: Option<i64>,
    ) -> Result<ContextHandoff> {
        let t = self.thread(tid)?;
        let seq = through_seq.map_or_else(|| self.latest_seq(tid), Ok)?;
        let items = self.read_fork_history_items(tid, Some(seq))?;
        let pid = t
            .lifecycle
            .as_ref()
            .and_then(|l| l.parent_thread_id.as_deref());
        let src = pid
            .and_then(|p| self.thread(p).ok())
            .map_or_else(|| t.engine.clone(), |p| p.engine);
        let packed = pack_handoff_items(items, HANDOFF_BUDGET_CHARS);
        let strat = ContextHandoffStrategy::FullThreadSummary;
        Ok(make_handoff(
            tid,
            (Some(src), Some(t.engine)),
            strat,
            seq,
            packed,
        ))
    }

    /// Builds a `ForkDeltaSummary` containing ONLY runs/items created on `fork_thread_id`
    /// since branching from its parent, excluding inherited ancestor history.
    pub fn build_fork_delta_summary(&self, fork_tid: &str) -> Result<ContextHandoff> {
        let (fork, seq) = (self.thread(fork_tid)?, self.latest_seq(fork_tid)?);
        let pid = fork
            .lifecycle
            .as_ref()
            .and_then(|l| l.parent_thread_id.as_deref());
        let fork_seq = pid.map_or(Ok(0), |p| self.fork_boundary_seq(fork_tid, p))?;
        let p_eng = pid.and_then(|p| self.thread(p).ok()).map(|p| p.engine);
        let own_runs: HashSet<String> = self
            .reader()
            .prepare("SELECT id FROM runs WHERE thread_id = ?1")?
            .query_map([fork_tid], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<_, _>>()?;
        let delta: Vec<ThreadEvent> = self
            .effective_handoff_events(fork_tid, seq, &[])?
            .into_iter()
            .filter(|e| {
                e.seq > fork_seq && e.run_id.as_deref().is_some_and(|r| own_runs.contains(r))
            })
            .collect();
        let delta_items = events_to_historical_items(fork_tid, &delta);
        let packed = pack_handoff_items(delta_items, HANDOFF_BUDGET_CHARS);
        let strat = ContextHandoffStrategy::ForkDeltaSummary;
        Ok(make_handoff(
            fork_tid,
            (Some(fork.engine), p_eng),
            strat,
            seq,
            packed,
        ))
    }

    /// Builds a live-aware `SideChatContext` capped at `SIDE_CHAT_FRAMING_MAX_CHARS` (8,000 chars),
    /// combining read-only side-chat framing, newest parent activity digest, and a live
    /// `orbyn_thread_read({ thread_id: "<parent_thread_id>", view: "activity" })` pointer.
    pub fn build_side_chat_context(
        &self,
        parent_thread_id: &str,
        side_thread_id: &str,
    ) -> Result<ContextHandoff> {
        let (parent, side, through) = (
            self.thread(parent_thread_id)?,
            self.thread(side_thread_id)?,
            self.latest_seq(parent_thread_id)?,
        );
        let mut items = self.read_fork_history_items(parent_thread_id, Some(through))?;
        self.append_recent_file_change_items(parent_thread_id, through, &mut items)?;

        let header = format!(
            "Side chat observing parent thread `{parent_thread_id}` ({}).\nYou are a read-only side observer: assist the user without hijacking or mutating the parent thread.",
            truncate_chars(parent.title.trim(), 120, false).0
        );
        let pointer = format!(
            "Live parent updates: call `orbyn_thread_read({{ thread_id: \"{parent_thread_id}\", view: \"activity\" }})` for fresh parent activity while the main thread is running."
        );
        let budget = SIDE_CHAT_FRAMING_MAX_CHARS
            .saturating_sub(header.chars().count() + pointer.chars().count() + 64);

        let (mut act, msg): (Vec<_>, Vec<_>) = items.into_iter().partition(|i| {
            matches!(
                i.kind,
                HistoricalItemKind::CommandExecution | HistoricalItemKind::FileChange
            )
        });
        let drop_act = act.len().saturating_sub(6);
        let mut omit_act: Vec<String> = act.drain(..drop_act).map(|i| i.id).collect();
        let act_budget = if msg.is_empty() {
            budget
        } else {
            (budget / 3).max(400).min(budget)
        };
        let (act_text, inc_act, mut p_omit_act, p_act_n) = pack_handoff_items(act, act_budget);
        let omit_act_n = omit_act.len() as u64 + p_act_n;
        omit_act.append(&mut p_omit_act);

        let (msg_text, mut inc_msgs, mut omit_msgs, omit_msg_n) =
            pack_handoff_items(msg, budget.saturating_sub(act_text.chars().count()));
        let raw_digest = match (msg_text.is_empty(), act_text.is_empty()) {
            (true, true) => "No parent activity recorded yet.".into(),
            (false, true) => format!("Recent parent messages:\n{msg_text}"),
            (true, false) => format!("Latest command/file activity:\n{act_text}"),
            (false, false) => format!(
                "Recent parent messages:\n{msg_text}\n\nLatest command/file activity:\n{act_text}"
            ),
        };
        let overhead = header.chars().count() + pointer.chars().count() + 4;
        let cap = SIDE_CHAT_FRAMING_MAX_CHARS.saturating_sub(overhead);
        let digest = truncate_chars(&raw_digest, cap, true).0;
        let full = format!("{header}\n\n{digest}\n\n{pointer}");
        let summary = truncate_chars(&full, SIDE_CHAT_FRAMING_MAX_CHARS, false).0;
        inc_msgs.extend(inc_act);
        inc_msgs.sort_by_key(|item| item.seq);
        omit_msgs.extend(omit_act);
        let packed = (summary, inc_msgs, omit_msgs, omit_msg_n + omit_act_n);
        let eng = (Some(parent.engine), Some(side.engine));
        let strat = ContextHandoffStrategy::SideChatContext;
        Ok(make_handoff(side_thread_id, eng, strat, through, packed))
    }

    fn append_recent_file_change_items(
        &self,
        thread_id: &str,
        through: i64,
        items: &mut Vec<HistoricalItem>,
    ) -> Result<()> {
        let conn = self.reader();
        let mut stmt = conn.prepare("SELECT id, started_at FROM runs WHERE thread_id = ?1 AND state <> 'cancelled' ORDER BY started_at DESC, rowid DESC LIMIT 5")?;
        let runs: Vec<(String, String)> = stmt
            .query_map([thread_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<std::result::Result<_, _>>()?;
        for (run_id, ts) in runs.into_iter().rev() {
            let s = (thread_id, through, Some(run_id.as_str()), ts.as_str());
            for f in self.changed_files(&run_id)? {
                let seen = items.iter().any(|i| {
                    i.kind == HistoricalItemKind::FileChange
                        && i.run_id.as_deref() == Some(run_id.as_str())
                        && i.text.contains(&f.path)
                });
                if !seen {
                    let id = format!("{run_id}:file:{}", f.path);
                    let txt = format!("{:?}: {}", f.status, f.path);
                    let mut item = mk_item(s, HistoricalItemKind::FileChange, id, txt);
                    item.status = Some("completed".into());
                    items.push(item);
                }
            }
        }
        Ok(())
    }
}
