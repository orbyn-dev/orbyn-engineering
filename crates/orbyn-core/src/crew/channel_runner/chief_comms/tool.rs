//! `crew_tell_user` MCP tool: deliberate, service-attested user communication for `ToolOnly`
//! Chief of Staff runs (`#4668` / `#4671`).

use std::collections::HashSet;

use orbyn_contracts::{
    AgUiEvent, ChiefCommsMode, ChiefMessageEvent, ChiefMessageKind, CrewError, ErrorCode, Thread,
};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::state::MAX_TELL_USER_CALLS_PER_RUN;
use crate::app::Core;
use crate::crew::channel_runner::is_chief_bot;
use crate::crew::guard::{redact, refuse_secret};
use crate::crew::profile::ProjectCrewStore;
use crate::crew::start::Caller;
use crate::crew::tool::{TELL_USER_TOOL, invalid};
use crate::error::CoreError;
use crate::store::AuditRecord;
use crate::tools::mcp::McpBinding;

pub const MAX_TELL_USER_MESSAGE_BYTES: usize = 65_536;
pub const MAX_TELL_USER_HEADLINE_CHARS: usize = 140;
pub const MAX_TELL_USER_WORKER_REFS: usize = 8;
pub const MAX_TELL_USER_WORKER_REF_LEN: usize = 64;
pub const MAX_TELL_USER_IDEMPOTENCY_KEY_LEN: usize = 128;

const QUESTION_HINT: &str =
    "Your question was shown to the person. End your turn now and wait for their reply.";
const CAP_REACHED_MESSAGE: &str =
    "Per-run user message limit (12) reached; finish your work or summarize in the next turn.";

/// JSON Schema specification for `crew_tell_user`, exposed only to eligible `ToolOnly` Chief runs.
pub(crate) fn tell_user_tool_spec() -> Value {
    json!({
        "name": TELL_USER_TOOL,
        "description": "Chief of Staff (Tool-Only Comms): deliver a deliberate, user-facing \
            message to the person in the main chat. Raw assistant prose stays private in the \
            Coordinator Work Log. Use `kind: \"update\"` for progress milestones, \
            `kind: \"question\"` when a human decision is needed (then end your turn), or \
            `kind: \"final\"` for your final reply. Never include secrets.",
        "inputSchema": {
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "kind": { "type": "string", "enum": ["update", "question", "final"],
                    "description": "Message intent: progress `update`, blocking `question`, or `final` reply." },
                "message": { "type": "string", "minLength": 1, "maxLength": MAX_TELL_USER_MESSAGE_BYTES,
                    "description": "User-facing markdown message (1 to 65,536 bytes, non-empty)." },
                "headline": { "type": "string", "maxLength": MAX_TELL_USER_HEADLINE_CHARS,
                    "description": "Optional single-line headline (up to 140 chars, no control chars)." },
                "worker_refs": { "type": "array", "maxItems": MAX_TELL_USER_WORKER_REFS,
                    "items": { "type": "string", "maxLength": MAX_TELL_USER_WORKER_REF_LEN },
                    "description": "Optional known Crew bot IDs referenced by this message (up to 8)." },
                "idempotency_key": { "type": "string", "maxLength": MAX_TELL_USER_IDEMPOTENCY_KEY_LEN,
                    "pattern": "^[A-Za-z0-9._:-]+$",
                    "description": "Optional per-run deduplication key (1 to 128 chars of A-Z a-z 0-9 . _ : -)." }
            },
            "required": ["kind", "message"]
        }
    })
}

struct ParsedArgs {
    kind: ChiefMessageKind,
    message: String,
    headline: Option<String>,
    raw_worker_refs: Vec<String>,
    idempotency_key: Option<String>,
}

fn parse_args(args: &Value) -> Result<ParsedArgs, CrewError> {
    let Some(fields) = args.as_object() else {
        return Err(invalid("arguments: must be an object"));
    };
    const ALLOWED: [&str; 5] = [
        "kind",
        "message",
        "headline",
        "worker_refs",
        "idempotency_key",
    ];
    if let Some(extra) = fields.keys().find(|k| !ALLOWED.contains(&k.as_str())) {
        return Err(invalid(format!(
            "{extra}: not an argument of {TELL_USER_TOOL}"
        )));
    }
    let kind = match fields.get("kind").and_then(Value::as_str) {
        Some("update") => ChiefMessageKind::Update,
        Some("question") => ChiefMessageKind::Question,
        Some("final") => ChiefMessageKind::Final,
        _ => {
            return Err(invalid(
                "kind: must be one of \"update\", \"question\", or \"final\"",
            ));
        }
    };
    let Some(raw_msg) = fields.get("message").and_then(Value::as_str) else {
        return Err(invalid("message: required non-empty string"));
    };
    let trimmed = raw_msg.trim();
    if trimmed.is_empty() {
        return Err(invalid("message: must not be empty"));
    }
    if trimmed.len() > MAX_TELL_USER_MESSAGE_BYTES {
        return Err(invalid(format!(
            "message: exceeds {MAX_TELL_USER_MESSAGE_BYTES} bytes"
        )));
    }
    Ok(ParsedArgs {
        kind,
        message: trimmed.to_owned(),
        headline: parse_headline(fields)?,
        raw_worker_refs: parse_worker_refs(fields)?,
        idempotency_key: parse_idempotency_key(fields)?,
    })
}

fn parse_headline(fields: &Map<String, Value>) -> Result<Option<String>, CrewError> {
    let Some(value) = fields.get("headline").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let Some(raw) = value.as_str() else {
        return Err(invalid("headline: must be a string"));
    };
    if raw
        .chars()
        .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
    {
        return Err(invalid(
            "headline: must be a single line without control characters",
        ));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_TELL_USER_HEADLINE_CHARS {
        return Err(invalid(format!(
            "headline: must be 1 to {MAX_TELL_USER_HEADLINE_CHARS} characters"
        )));
    }
    Ok(Some(trimmed.to_owned()))
}

fn parse_worker_refs(fields: &Map<String, Value>) -> Result<Vec<String>, CrewError> {
    let Some(value) = fields.get("worker_refs").filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let Some(items) = value.as_array() else {
        return Err(invalid("worker_refs: must be an array of strings"));
    };
    if items.len() > MAX_TELL_USER_WORKER_REFS {
        return Err(invalid(format!(
            "worker_refs: at most {MAX_TELL_USER_WORKER_REFS} entries allowed"
        )));
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(text) = item.as_str() else {
            return Err(invalid("worker_refs: every entry must be a string"));
        };
        if text.len() > MAX_TELL_USER_WORKER_REF_LEN {
            return Err(invalid(format!(
                "worker_refs: entry exceeds {MAX_TELL_USER_WORKER_REF_LEN} bytes"
            )));
        }
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            out.push(trimmed.to_owned());
        }
    }
    Ok(out)
}

fn parse_idempotency_key(fields: &Map<String, Value>) -> Result<Option<String>, CrewError> {
    let Some(value) = fields.get("idempotency_key").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let Some(raw) = value.as_str() else {
        return Err(invalid("idempotency_key: must be a string"));
    };
    if raw.is_empty()
        || raw.len() > MAX_TELL_USER_IDEMPOTENCY_KEY_LEN
        || !raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
    {
        return Err(invalid(format!(
            "idempotency_key: 1 to {MAX_TELL_USER_IDEMPOTENCY_KEY_LEN} chars of [A-Za-z0-9._:-]"
        )));
    }
    refuse_secret(&json!({ "idempotency_key": raw }))?;
    Ok(Some(raw.to_owned()))
}

fn tell_user_reply(message_id: &str, kind: ChiefMessageKind, deduplicated: bool) -> Value {
    let mut reply = json!({
        "ok": true, "delivered": true, "deduplicated": deduplicated,
        "message_id": message_id, "kind": kind,
    });
    if kind == ChiefMessageKind::Question {
        reply["hint"] = json!(QUESTION_HINT);
    }
    reply
}

fn push_known_bot(known: &mut Vec<String>, bot_id: &str) {
    if !bot_id.eq_ignore_ascii_case("chief")
        && !known.iter().any(|id| id.eq_ignore_ascii_case(bot_id))
    {
        known.push(bot_id.to_owned());
    }
}

impl Core {
    /// True when `binding` is eligible to see `crew_tell_user` in `tools/list` and Code Mode.
    pub(crate) fn should_expose_tell_user_tool(&self, binding: &McpBinding) -> bool {
        if !self.crew_enabled() {
            return false;
        }
        let Ok(thread) = self.store.thread(&binding.scope.thread_id) else {
            return false;
        };
        if !self.is_team_chief_thread(&thread) {
            return false;
        }
        if binding.scope.run_id.starts_with("warm-") {
            self.resolve_chief_comms_mode(&thread).effective == ChiefCommsMode::ToolOnly
        } else {
            self.store
                .run_chief_comms_mode(&binding.scope.run_id)
                .ok()
                .flatten()
                == Some(ChiefCommsMode::ToolOnly)
        }
    }

    /// Scrubs locked built-in secret classes and configured user/Vault redaction needles
    /// (covering both `Anywhere` and `EnvironmentValues` patterns). Fails closed when user
    /// redaction settings cannot be read so unredacted text is never persisted.
    pub(crate) fn sanitize_chief_comms_text(&self, text: &str) -> Result<String, CrewError> {
        let locked = redact(text);
        let person = self.display_redactor().map_err(|_| {
            invalid("redaction settings could not be read; refusing to emit user message")
        })?;
        Ok(person.labelled(&locked))
    }

    /// Filters `raw_refs` to canonical known Crew bot IDs for `thread`, deduping in order.
    fn filter_known_worker_refs(&self, thread: &Thread, raw_refs: &[String]) -> Vec<String> {
        if raw_refs.is_empty() {
            return Vec::new();
        }
        let mut known = Vec::new();
        if let Ok(profile) = ProjectCrewStore::new(self.store.clone()).profile(&thread.project_id) {
            profile
                .roster
                .iter()
                .filter(|b| !is_chief_bot(b))
                .for_each(|b| push_known_bot(&mut known, &b.id));
        }
        for bot in self.crew.channels.thread_bots(&thread.id).bots {
            push_known_bot(&mut known, &bot.bot_id);
        }
        {
            let reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.active_by_child
                .values()
                .filter(|a| a.parent_thread_id == thread.id)
                .map(|a| a.bot_id.as_str())
                .chain(
                    reg.persistent_child
                        .keys()
                        .filter(|(parent, _)| parent == &thread.id)
                        .map(|(_, bot_id)| bot_id.as_str()),
                )
                .for_each(|bot_id| push_known_bot(&mut known, bot_id));
        }
        let mut seen = HashSet::new();
        let mut filtered = Vec::new();
        for candidate in raw_refs {
            if let Some(canonical) = known.iter().find(|id| id.eq_ignore_ascii_case(candidate))
                && seen.insert(canonical.to_ascii_lowercase())
            {
                filtered.push(canonical.clone());
                if filtered.len() >= MAX_TELL_USER_WORKER_REFS {
                    break;
                }
            }
        }
        filtered
    }

    fn authorize_tell_user(&self, binding: &McpBinding) -> Result<Thread, CrewError> {
        if !self.crew_enabled() {
            return Err(CrewError::new(ErrorCode::UnknownTool, TELL_USER_TOOL));
        }
        let denied = |msg: &str| CrewError::new(ErrorCode::NotAuthorized, msg);
        if !matches!(self.crew_caller(binding)?, Caller::Lead) {
            return Err(denied(
                "only the Chief of Staff parent thread may call crew_tell_user",
            ));
        }
        let thread = self
            .store
            .thread(&binding.scope.thread_id)
            .map_err(|_| denied("thread is not authorized for crew_tell_user"))?;
        if crate::conversation::runs::check_person_thread(&thread).is_err()
            || self.is_crew_worker_thread(&thread.id)
        {
            return Err(denied(
                "only a person-owned Chief of Staff thread may call crew_tell_user",
            ));
        }
        let active_matches = !binding.scope.run_id.starts_with("warm-")
            && thread
                .active_run
                .as_ref()
                .is_some_and(|run| run.id == binding.scope.run_id);
        if !active_matches {
            return Err(denied("crew_tell_user requires the thread's active run"));
        }
        let mode = self
            .store
            .run_chief_comms_mode(&binding.scope.run_id)
            .map_err(|e| invalid(e.public_message()))?;
        if mode != Some(ChiefCommsMode::ToolOnly) {
            return Err(denied(
                "crew_tell_user is available only in tool_only Chief runs",
            ));
        }
        Ok(thread)
    }

    /// Executes `crew_tell_user`: authorizes caller/run, validates and scrubs payload, enforces
    /// per-run deduplication and caps, and commits audit + 4 events in one `Immediate` tx.
    pub(crate) fn crew_tell_user_tool(
        &self,
        binding: &McpBinding,
        args: &Value,
    ) -> Result<Value, CrewError> {
        let thread = self.authorize_tell_user(binding)?;
        let parsed = parse_args(args)?;
        let worker_refs = self.filter_known_worker_refs(&thread, &parsed.raw_worker_refs);
        let sanitized_message = self.sanitize_chief_comms_text(&parsed.message)?;
        let sanitized_headline = match parsed.headline.as_deref() {
            Some(headline) => {
                let scrubbed = self.sanitize_chief_comms_text(headline)?;
                Some(
                    if scrubbed.chars().count() <= MAX_TELL_USER_HEADLINE_CHARS {
                        scrubbed
                    } else {
                        let cut =
                            crate::redaction::cut_safely(&scrubbed, MAX_TELL_USER_HEADLINE_CHARS);
                        if cut.is_empty() {
                            "[redacted]".to_owned()
                        } else {
                            cut
                        }
                    },
                )
            }
            None => None,
        };
        let message_hash: [u8; 32] = Sha256::digest(sanitized_message.as_bytes()).into();

        let _commit_guard = self.crew.chief_comms.lock_commit(&binding.scope.run_id);
        let snapshot = self
            .crew
            .chief_comms
            .snapshot(&binding.scope.run_id)
            .unwrap_or_default();

        if let Some((existing_id, existing_kind)) = snapshot.find_duplicate(
            parsed.idempotency_key.as_deref(),
            parsed.kind,
            &message_hash,
        ) {
            return Ok(tell_user_reply(&existing_id, existing_kind, true));
        }
        if snapshot.call_count >= MAX_TELL_USER_CALLS_PER_RUN {
            return Err(invalid(CAP_REACHED_MESSAGE));
        }

        let call_index = snapshot.call_count + 1;
        let message_id = format!("chief-msg-{}-{call_index}", binding.scope.run_id);
        let audit = AuditRecord {
            actor: format!("engine:{}", binding.scope.engine),
            action: "crew.chief_comms.sent".into(),
            target: message_id.clone(),
            decision: None,
            source: "engine".into(),
            thread_id: Some(binding.scope.thread_id.clone()),
            run_id: Some(binding.scope.run_id.clone()),
            detail: json!({
                "thread_id": binding.scope.thread_id,
                "run_id": binding.scope.run_id,
                "message_id": message_id,
                "kind": parsed.kind,
                "bytes": sanitized_message.len(),
                "worker_ref_count": worker_refs.len(),
                "deduplicated": false,
            }),
        };
        let events = [
            ChiefMessageEvent {
                message_id: message_id.clone(),
                run_id: binding.scope.run_id.clone(),
                kind: parsed.kind,
                headline: sanitized_headline,
                worker_refs,
                fallback_reason: None,
                call_index,
            }
            .into_event(),
            AgUiEvent::TextMessageStart {
                message_id: message_id.clone(),
                role: "assistant".into(),
            },
            AgUiEvent::TextMessageContent {
                message_id: message_id.clone(),
                delta: sanitized_message.clone(),
            },
            AgUiEvent::TextMessageEnd {
                message_id: message_id.clone(),
            },
        ];
        self.store
            .append_run_events_with_audit(&binding.scope.run_id, &audit, &events)
            .map_err(|error| match error {
                CoreError::RunClosed => CrewError::new(ErrorCode::RunEnded, "this run has ended"),
                CoreError::StaleOwner => CrewError::new(
                    ErrorCode::NotAuthorized,
                    "this run is no longer owned by this service",
                ),
                other => invalid(other.public_message()),
            })?;
        self.crew
            .chief_comms
            .with_run_mut(&binding.scope.run_id, |state| {
                state.record_committed(
                    call_index,
                    message_id.clone(),
                    parsed.kind,
                    sanitized_message.clone(),
                    message_hash,
                    parsed.idempotency_key,
                );
            });
        drop(_commit_guard);
        if matches!(
            parsed.kind,
            ChiefMessageKind::Update | ChiefMessageKind::Question
        ) && let Ok(voice_cfg) = self.voice_config()
            && self.voice.announce_chief_mid_run(
                Some(&voice_cfg),
                &binding.scope.thread_id,
                &binding.scope.run_id,
                &message_id,
                parsed.kind,
                &sanitized_message,
            )
        {
            self.record_chief_comms_spoken(&binding.scope.run_id, &message_id);
        }
        Ok(tell_user_reply(&message_id, parsed.kind, false))
    }
}
