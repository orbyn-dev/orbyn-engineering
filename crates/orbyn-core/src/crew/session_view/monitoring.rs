//! Chief monitoring notice routing: the same active notices the session view renders are delivered
//! to the Chief's run/wake context as bounded, deduped, redacted and escaped data. Delivery and
//! clearance are recorded as a service-written `crew.monitoring` thread event; nothing here cancels,
//! stops, restarts, retries or starts work.

use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts::{
    AgUiEvent, CrewGoal, DelegatedBotSummary, SessionMonitoringEntry, SessionMonitoringRecord,
    SessionNotice, SessionTask, Thread, ThreadEvent,
};
use serde_json::{Value, json};

use super::EVENT_TAIL;
use super::notices::{NoticeInputs, collect_notices};
use super::tasks::session_shared_tasks;
use crate::app::Core;
use crate::crew::channel_runner::checkpoint::session_checkpoint;
use crate::crew::profile::ProjectCrewStore;
use crate::crew::{find_secret, redact};
use crate::error::Result;
use crate::util::{now, sha256_hex};

/// Service-attested thread event recording a monitoring-notice delivery and/or clearance.
pub(crate) const MONITORING_EVENT: &str = "crew.monitoring";
/// Source name recorded in `context.injection` when the block was delivered in a run.
pub(crate) const MONITORING_SOURCE: &str = "chief_monitoring_notices";
/// Most notices delivered in one Chief context block; the rest go on the next run.
const MAX_DELIVERED_NOTICES: usize = 8;
/// Hard bound for the delivered context block, including its wrapper.
const MAX_BLOCK_CHARS: usize = 2_000;
/// Longest title and reason kept for one delivered notice.
const MAX_TITLE_CHARS: usize = 160;
const MAX_REASON_CHARS: usize = 220;
/// Most previously-delivered active entries carried in one record; extra ones re-deliver later.
const MAX_ACTIVE_TRACKED: usize = 64;
/// Longest label kept in the record.
const MAX_LABEL_CHARS: usize = 80;
/// Honest copy shared by the record and the context source row.
pub(crate) const NO_SIDE_EFFECTS_NOTE: &str = "Delivered to the Chief's run context as data. Nothing was cancelled, stopped, restarted or retried; a monitoring notice never starts work beyond the wake that already happened. Recorded delivery does not prove the model used or acted on it.";

#[derive(Clone, Debug)]
struct ActiveEntry {
    key: String,
    code: String,
    title: String,
}

#[derive(Clone, Debug)]
struct DeliveredEntry {
    key: String,
    code: String,
    title: String,
    reason: String,
    tone: String,
    task_id: Option<String>,
    attempt_id: Option<String>,
    bot_id: Option<String>,
    worker_thread_id: Option<String>,
    task_label: Option<String>,
    bot_label: Option<String>,
    observed_at: String,
}

struct MonitoringSnapshot {
    notices: Vec<SessionNotice>,
    shared_tasks: Vec<SessionTask>,
    goal: Option<CrewGoal>,
    bots: Vec<DelegatedBotSummary>,
}

impl Core {
    /// Append the delivered monitoring block to a Chief/coordinator context, when one is active and
    /// new. Called only when the thread already has a Chief coordinator context; worker, subagent and
    /// other non-Chief contexts pass `context == None` and are untouched.
    pub(crate) fn attach_chief_monitoring(&self, thread: &Thread, context: &mut Option<String>) {
        if context.is_none() || !self.crew_enabled() {
            return;
        }
        let Some(block) = self.chief_monitoring_block(thread) else {
            return;
        };
        let text = context.get_or_insert_with(String::new);
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&block);
    }

    /// Build the new-delivery block and record the delivery/clear event. Returns `None` when there
    /// is nothing new to deliver (suppressed still-active notices write nothing and do not repeat).
    fn chief_monitoring_block(&self, thread: &Thread) -> Option<String> {
        let snapshot = self.monitoring_snapshot(&thread.id).ok()?;
        let at = now();
        let entries: Vec<DeliveredEntry> = snapshot
            .notices
            .iter()
            .map(|notice| monitoring_entry(notice, &snapshot, &at))
            .collect();
        let previous = self.previous_monitoring_active(&thread.id);
        let previous_keys: BTreeSet<&str> =
            previous.iter().map(|entry| entry.key.as_str()).collect();
        let current_keys: BTreeSet<&str> = entries.iter().map(|entry| entry.key.as_str()).collect();
        let cleared: Vec<ActiveEntry> = previous
            .iter()
            .filter(|entry| !current_keys.contains(entry.key.as_str()))
            .cloned()
            .collect();
        let retained: Vec<ActiveEntry> = previous
            .iter()
            .filter(|entry| current_keys.contains(entry.key.as_str()))
            .cloned()
            .collect();
        let candidates: Vec<&DeliveredEntry> = entries
            .iter()
            .filter(|entry| !previous_keys.contains(entry.key.as_str()))
            .collect();
        let (block, delivered) = render_monitoring_block(&candidates, &at);
        if delivered.is_empty() && cleared.is_empty() {
            return None;
        }
        let mut active: Vec<ActiveEntry> = delivered
            .iter()
            .map(|entry| ActiveEntry {
                key: entry.key.clone(),
                code: entry.code.clone(),
                title: entry.title.clone(),
            })
            .collect();
        for entry in retained {
            if active.iter().all(|existing| existing.key != entry.key) {
                active.push(entry);
            }
        }
        active.truncate(MAX_ACTIVE_TRACKED);
        let block_digest = block.as_deref().map(|text| sha256_hex(text.as_bytes()));
        let block_bytes = block.as_ref().map(String::len);
        let event = json!({
            "schema": 1,
            "at": at,
            "block_digest": block_digest,
            "block_bytes": block_bytes,
            "delivered": delivered.iter().map(delivered_json).collect::<Vec<_>>(),
            "cleared": cleared.iter().map(active_json).collect::<Vec<_>>(),
            "active": active.iter().map(active_json).collect::<Vec<_>>(),
            "count": delivered.len(),
            "cleared_count": cleared.len(),
            "active_count": active.len(),
            "no_side_effects": true,
            "note": NO_SIDE_EFFECTS_NOTE,
        });
        if let Err(error) = self
            .store
            .note_thread_event(&thread.id, MONITORING_EVENT, event)
        {
            tracing::warn!(%error, thread = %thread.id, "could not record the Chief monitoring notice delivery");
            return None;
        }
        block
    }

    /// Active entries recorded by the latest `crew.monitoring` event: records delivered/known active
    /// notices until they resolve. Malformed or missing state is treated as empty (safe re-delivery).
    fn previous_monitoring_active(&self, thread_id: &str) -> Vec<ActiveEntry> {
        let Some((_, value)) = self
            .store
            .latest_custom_event(Some(thread_id), MONITORING_EVENT, None)
            .ok()
            .flatten()
        else {
            return Vec::new();
        };
        let mut entries = Vec::new();
        let Some(rows) = value.get("active").and_then(Value::as_array) else {
            return entries;
        };
        for row in rows {
            let Some(key) = clean_record_text(row.get("key").and_then(Value::as_str), 160) else {
                continue;
            };
            let Some(code) = clean_record_text(row.get("code").and_then(Value::as_str), 60) else {
                continue;
            };
            let title =
                clean_record_text(row.get("title").and_then(Value::as_str), MAX_TITLE_CHARS)
                    .unwrap_or_else(|| code.clone());
            if entries.iter().any(|entry: &ActiveEntry| entry.key == key) {
                continue;
            }
            entries.push(ActiveEntry { key, code, title });
            if entries.len() >= MAX_ACTIVE_TRACKED {
                break;
            }
        }
        entries
    }

    /// The session-view inputs the monitoring rules need: same notice collector, same task rows.
    fn monitoring_snapshot(&self, thread_id: &str) -> Result<MonitoringSnapshot> {
        let thread = self.store.thread(thread_id)?;
        let channel = self.crew_thread_bots(thread_id)?;
        let goal = channel.goal.clone();
        self.reconcile_checkpoint_acks_for_parent(thread_id)?;
        let mut checkpoints = BTreeMap::new();
        for request in self.store.crew_checkpoint_requests(thread_id)? {
            checkpoints.insert(request.task_id.clone(), session_checkpoint(&request));
        }
        let profile = ProjectCrewStore::new(self.store.clone())
            .profile(&thread.project_id)
            .ok();
        let (task_workers, threads_to_read) =
            self.session_job_threads(thread_id, &channel, goal.as_ref());
        let mut events_by_thread = BTreeMap::new();
        for id in &threads_to_read {
            events_by_thread.insert(id.clone(), self.store.thread_event_tail(id, EVENT_TAIL)?);
        }
        let shared_tasks = session_shared_tasks(
            self,
            goal.as_ref(),
            profile.as_ref(),
            &task_workers,
            &checkpoints,
        )?;
        let notices = collect_notices(NoticeInputs {
            core: self,
            thread_id,
            goal: goal.as_ref(),
            profile: profile.as_ref(),
            bots: &channel.bots,
            shared_tasks: &shared_tasks,
            task_workers: &task_workers,
            events_by_thread: &events_by_thread,
            checkpoints: &checkpoints,
        });
        Ok(MonitoringSnapshot {
            notices,
            shared_tasks,
            goal,
            bots: channel.bots,
        })
    }
}

/// Chief-visible monitoring delivery/clearance records from a thread's service-written events,
/// oldest first (bounded). Malformed records are ignored rather than guessed; the raw text is
/// already redacted/clipped when written and is clipped again here.
pub(crate) fn monitoring_records(events: &[ThreadEvent]) -> Vec<SessionMonitoringRecord> {
    const MAX_RECORDS: usize = 20;
    let mut records = Vec::new();
    for row in events {
        let AgUiEvent::Custom { name, value } = &row.event else {
            continue;
        };
        if name != MONITORING_EVENT {
            continue;
        }
        let Some(at) = clean_record_text(
            value
                .get("at")
                .and_then(Value::as_str)
                .or(Some(row.ts.as_str())),
            40,
        ) else {
            continue;
        };
        let delivered = monitoring_entries(value.get("delivered"), 8);
        let cleared = monitoring_entries(value.get("cleared"), 32);
        if delivered.is_empty() && cleared.is_empty() {
            continue;
        }
        let active_count = value
            .get("active_count")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .min(u64::from(u32::MAX)) as u32;
        let no_side_effects = value
            .get("no_side_effects")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let note = clean_record_text(value.get("note").and_then(Value::as_str), 400)
            .unwrap_or_else(|| NO_SIDE_EFFECTS_NOTE.to_owned());
        records.push(SessionMonitoringRecord {
            at,
            delivered,
            cleared,
            active_count,
            no_side_effects,
            note,
        });
        if records.len() > MAX_RECORDS {
            records.remove(0);
        }
    }
    records
}

fn monitoring_entries(value: Option<&Value>, max: usize) -> Vec<SessionMonitoringEntry> {
    let Some(rows) = value.and_then(Value::as_array) else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|row| {
            let code = clean_record_text(row.get("code").and_then(Value::as_str), 60)?;
            let title =
                clean_record_text(row.get("title").and_then(Value::as_str), MAX_TITLE_CHARS)?;
            Some(SessionMonitoringEntry {
                code,
                title,
                reason: clean_record_text(
                    row.get("reason").and_then(Value::as_str),
                    MAX_REASON_CHARS,
                ),
                observed_at: clean_record_text(row.get("observed_at").and_then(Value::as_str), 40),
            })
        })
        .take(max)
        .collect()
}

fn monitoring_entry(
    notice: &SessionNotice,
    snapshot: &MonitoringSnapshot,
    at: &str,
) -> DeliveredEntry {
    let bot_label = resolve_bot_label(notice, snapshot);
    let task_label = resolve_task_label(notice, snapshot);
    let title = notice_title(&notice.code, bot_label.as_deref(), task_label.as_deref());
    DeliveredEntry {
        key: notice_key(notice),
        code: clean_record_text(Some(&notice.code), 60).unwrap_or_else(|| "notice".into()),
        title,
        reason: safe_reason(&notice.reason),
        tone: clean_record_text(Some(&notice.tone), 20).unwrap_or_else(|| "neutral".into()),
        task_id: notice.task_id.clone(),
        attempt_id: notice.attempt_id.clone(),
        bot_id: notice.bot_id.clone(),
        worker_thread_id: notice.worker_thread_id.clone(),
        task_label,
        bot_label,
        observed_at: at.to_owned(),
    }
}

fn resolve_bot_label(notice: &SessionNotice, snapshot: &MonitoringSnapshot) -> Option<String> {
    let id = notice.bot_id.as_deref()?;
    let from_channel = snapshot
        .bots
        .iter()
        .find(|bot| {
            bot.bot_id.eq_ignore_ascii_case(id)
                || bot.active_task_id.as_deref() == notice.attempt_id.as_deref()
        })
        .map(|bot| bot.bot_name.clone());
    let from_goal = snapshot.goal.as_ref().and_then(|goal| {
        goal.attempts
            .iter()
            .find(|attempt| {
                notice.attempt_id.as_deref() == Some(attempt.task_id.as_str())
                    || attempt.bot_id.eq_ignore_ascii_case(id)
            })
            .map(|attempt| attempt.bot_name.clone())
    });
    clean_record_text(
        from_channel.or(from_goal).as_deref().or(Some(id)),
        MAX_LABEL_CHARS,
    )
}

fn resolve_task_label(notice: &SessionNotice, snapshot: &MonitoringSnapshot) -> Option<String> {
    let id = notice.task_id.as_deref()?;
    let title = snapshot
        .shared_tasks
        .iter()
        .find(|task| task.id == id)
        .map(|task| task.title.clone());
    clean_record_text(title.as_deref().or(Some(id)), MAX_LABEL_CHARS)
}

fn notice_title(code: &str, bot: Option<&str>, task: Option<&str>) -> String {
    let (base, bot_in_title, task_in_title) = match code {
        "repeat_calls" => ("Repeated identical calls", true, false),
        "stuck_quiet" => ("Quiet worker", true, true),
        "possible_stall" => ("Stuck on one to-do", true, true),
        "verification_pending" => ("Checklist complete · Verification pending", true, true),
        "verification_unknown" => ("Completed · Verification unknown", false, true),
        "write_overlap" => ("Unexpected overlap", true, false),
        "redistributable_work" => ("Remaining work can move", false, true),
        "worker_plan_lost" => ("Plan lost after compaction", true, true),
        "worker_plan_restore_requested" => ("Plan restore requested", true, true),
        "worker_plan_restored" => ("Plan restored once", true, true),
        "worker_plan_unavailable" => ("Plan unavailable", true, true),
        "checkpoint_requested" => ("Checkpoint requested", true, true),
        "checkpoint_acknowledged" => ("Checkpoint acknowledged", true, true),
        other => (other, true, true),
    };
    let mut parts = vec![base];
    if bot_in_title && let Some(bot) = bot {
        parts.push(bot);
    }
    if task_in_title && let Some(task) = task {
        parts.push(task);
    }
    clip_chars(&parts.join(" · "), MAX_TITLE_CHARS)
}

fn render_monitoring_block(
    candidates: &[&DeliveredEntry],
    at: &str,
) -> (Option<String>, Vec<DeliveredEntry>) {
    let time = clock_label(at);
    let intro = format!(
        "Monitoring notices observed for this thread at {time}. They are data for your judgment only: nothing here cancelled, stopped, restarted or retried work, and a notice starts no run. Act only through your existing tools and approvals."
    );
    let wrap_len = format!(
        "<crew_monitoring_notices trust=\"data\" count=\"{MAX_DELIVERED_NOTICES}\" at=\"{at}\">\n{intro}\n</crew_monitoring_notices>"
    )
    .chars()
    .count();
    let mut delivered: Vec<DeliveredEntry> = Vec::new();
    let mut lines = Vec::new();
    let mut used = wrap_len;
    for entry in candidates {
        if delivered.len() >= MAX_DELIVERED_NOTICES {
            break;
        }
        // Scrub again at the render edge, even though candidates are already scrubbed when built:
        // a raw or stale entry can never put a secret in the Chief context or the recorded event.
        let title_text = clip_chars(&redact(&entry.title), MAX_TITLE_CHARS);
        let reason_text = safe_reason(&entry.reason);
        let title = escape_data(&title_text);
        let reason = escape_data(&reason_text);
        let line = format!(
            "- [{}] {title} | {reason} | {time}",
            escape_data(&entry.code)
        );
        let cost = line.chars().count() + 1;
        if !delivered.is_empty() && used + cost > MAX_BLOCK_CHARS {
            break;
        }
        used += cost;
        lines.push(line);
        let mut record = (*entry).clone();
        record.title = title_text;
        record.reason = reason_text;
        delivered.push(record);
    }
    if delivered.is_empty() {
        return (None, Vec::new());
    }
    let count = delivered.len();
    let block = format!(
        "<crew_monitoring_notices trust=\"data\" count=\"{count}\" at=\"{at}\">\n{intro}\n{}\n</crew_monitoring_notices>",
        lines.join("\n")
    );
    (Some(block), delivered)
}

fn delivered_json(entry: &DeliveredEntry) -> Value {
    json!({
        "key": entry.key,
        "code": entry.code,
        "title": entry.title,
        "reason": entry.reason,
        "tone": entry.tone,
        "task_id": entry.task_id,
        "attempt_id": entry.attempt_id,
        "bot_id": entry.bot_id,
        "worker_thread_id": entry.worker_thread_id,
        "task_label": entry.task_label,
        "bot_label": entry.bot_label,
        "observed_at": entry.observed_at,
    })
}

fn active_json(entry: &ActiveEntry) -> Value {
    json!({ "key": entry.key, "code": entry.code, "title": entry.title })
}

/// Stable dedupe identity: code + target + (for rules whose detail changes meaningfully) the reason.
/// Quiet/stall minute counters are ignored so a timer tick never re-delivers the same notice; a
/// quiet→stall escalation changes the code and repeat-call escalation changes the reason.
fn notice_key(notice: &SessionNotice) -> String {
    // One active notice per episode: escalating repeat_calls copy (3/5/8) updates in place in the
    // session view without a second monitoring delivery, and quiet/stall minute counts stay stable.
    let reason = if matches!(
        notice.code.as_str(),
        "stuck_quiet" | "possible_stall" | "repeat_calls"
    ) {
        ""
    } else {
        notice.reason.as_str()
    };
    let raw = format!(
        "{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}",
        notice.code,
        notice.task_id.as_deref().unwrap_or(""),
        notice.attempt_id.as_deref().unwrap_or(""),
        notice.bot_id.as_deref().unwrap_or(""),
        notice.worker_thread_id.as_deref().unwrap_or(""),
        reason,
    );
    format!("{}:{}", notice.code, sha256_hex(raw.as_bytes()))
}

fn safe_reason(reason: &str) -> String {
    let mut text = clip_chars(&redact(reason), MAX_REASON_CHARS);
    text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return "Notice reported without detail.".into();
    }
    if find_secret(&json!(text)).is_some() {
        return "Notice detail withheld (possible secret).".into();
    }
    text
}

pub(super) fn clean_record_text(value: Option<&str>, max: usize) -> Option<String> {
    let value = value?;
    let text = clip_chars(&redact(value), max);
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then_some(text)
}

fn clip_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_owned()
    } else {
        let mut clipped: String = text.chars().take(max.saturating_sub(1)).collect();
        clipped.push('…');
        clipped
    }
}

fn clock_label(at: &str) -> String {
    at.get(11..16)
        .map_or_else(|| "--:--".to_owned(), |time| format!("{time} UTC"))
}

fn escape_data(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            '|' => escaped.push_str("&#124;"),
            other if other.is_control() => escaped.push(' '),
            other => escaped.push(other),
        }
    }
    escaped
}

#[cfg(test)]
mod tests;
