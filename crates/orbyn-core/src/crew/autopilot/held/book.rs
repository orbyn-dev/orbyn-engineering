use orbyn_contracts as wire;
use serde_json::{Value, json};

use super::{
    APPROVAL_LIFETIME_SECS, Added, Failure, HELD_LIFETIME_SECS, Held, HeldBook, KEPT, NewHold,
    OPEN_PER_TASK, Stage,
};
use crate::crew::wire_name;
use crate::governance::approvals::ActionAsk;
use crate::util::new_id;

pub(super) const EFFECT_FLAGS: &[(&str, &str)] = &[
    ("run_in_background", "runs in the background"),
    ("dangerouslyDisableSandbox", "runs with its sandbox off"),
    ("networkApprovalContext", "with network access"),
];

/// Where an engine's request keeps the fields that decide what runs, from the shapes this app receives: Claude's permission
/// prompt and any MCP tool call (`{tool, input}`), an ACP tool call (`{toolCall: {rawInput}}`), or Codex's own params.
fn params(detail: &Value) -> &Value {
    detail
        .get("input")
        .filter(|value| value.is_object())
        .or_else(|| {
            detail
                .pointer("/toolCall/rawInput")
                .filter(|value| value.is_object())
        })
        .unwrap_or(detail)
}

/// Whether an effect flag is on: present and neither `null` nor `false`.
fn is_on(value: Option<&Value>) -> bool {
    value.is_some_and(|value| !value.is_null() && value != &Value::Bool(false))
}

/// The engine's own bookkeeping: ids, titles, words and time limits that change from one request to the next. Everything else in
/// the request is bound, so a field this list does not name (a new one an engine adds, a Codex `kind` or `environmentId`, an ACP
/// tool's own key) changes what the person approved and misses the approval. The list is the only place a field is left out.
pub(super) const BOOKKEEPING: &[&str] = &[
    "itemId",
    "turnId",
    "threadId",
    "startedAtMs",
    "approvalId",
    "reason",
    "description",
    "title",
    "toolCallId",
    "sessionId",
    "commandActions",
    "timeout",
    "callId",
    "conversationId",
    "parsedCmd",
];

/// The request fields a hold is bound to: every field of the request's parameters except the bookkeeping above. `command` is bound
/// as the engine sent it, a string or an array that is never joined, so two argv arrays that read alike once joined (`["a b"]`
/// and `["a", "b"]`) are different. `serde_json`'s map is ordered, so the document is stable.
fn chosen(detail: &Value) -> Value {
    match params(detail) {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(key, _)| !BOOKKEEPING.contains(&key.as_str()))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// The kinds of choice an ACP request offers the engine to answer with, sorted. An ACP verdict of allow picks `allow_once` and
/// falls back to `allow_always`, so a hold whose request offers no `allow_once` is never approved once, and the retry must offer
/// the same kinds.
fn option_kinds(detail: &Value) -> Option<Vec<&str>> {
    let options = detail.get("options")?.as_array()?;
    let mut kinds: Vec<&str> = options
        .iter()
        .filter_map(|option| option.get("kind").and_then(Value::as_str))
        .collect();
    kinds.sort_unstable();
    Some(kinds)
}

/// Whether an approve-once could not leave a lasting allow behind: a request that offers choices offers `allow_once` among them.
pub(super) fn grants_only_once(detail: &Value) -> bool {
    option_kinds(detail).is_none_or(|kinds| kinds.contains(&"allow_once"))
}

/// What the row says about the command beyond the words themselves, in the person's words: the working directory, the argument
/// list, the names (never the values) of the environment overrides, and each effect flag that is on. Empty when the request names
/// nothing that changes what runs.
pub(super) fn shown_flags(detail: &Value) -> String {
    let params = params(detail);
    let mut parts: Vec<String> = Vec::new();
    if let Some(cwd) = params.get("cwd").and_then(Value::as_str) {
        parts.push(format!("cwd: {cwd}"));
    }
    if let Some(args) = params.get("args").filter(|args| !args.is_null()) {
        parts.push(format!("args: {args}"));
    }
    for (key, words) in EFFECT_FLAGS {
        if is_on(params.get(key)) {
            parts.push((*words).to_owned());
        }
    }
    match params.get("env") {
        Some(Value::Object(env)) if !env.is_empty() => {
            let names: Vec<&str> = env.keys().map(String::as_str).collect();
            parts.push(format!("env: {}", names.join(", ")));
        }
        Some(Value::Null | Value::Object(_)) | None => {}
        Some(_) => parts.push("with environment overrides".to_owned()),
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(" [{}]", parts.join("; "))
    }
}

/// Whether the request itself names `target` as the command it would run, so a person can check what they approve. The engines
/// fall back to words they wrote (Codex's reason, an ACP title, an MCP Bash call with no `command`) when they have no command;
/// such a hold is kept for a deny or a dismiss, but it is never approved once. An argv array is named only when its words join
/// without doubt: one with an empty word or a word that holds a space reads the same as another argv, so it cannot be checked.
pub(super) fn command_named(detail: &Value, target: &str) -> bool {
    match params(detail).get("command") {
        Some(Value::String(command)) => command == target,
        Some(Value::Array(parts)) => {
            let words: Option<Vec<&str>> = parts.iter().map(Value::as_str).collect();
            words.is_some_and(|words| {
                words
                    .iter()
                    .all(|word| !word.is_empty() && !word.chars().any(char::is_whitespace))
                    && words.join(" ") == target
            })
        }
        _ => false,
    }
}

/// The key a hold and its retry are matched by: the task, the worker's thread, the kind, the command text, every path and the
/// chosen fields of the request ([`chosen`]). It is an HMAC keyed with a value this process draws at start, so a reader of the
/// ledger (a remote viewer, a worker) cannot test a guess at a short redacted command against the row.
pub(in crate::crew::autopilot::held) fn bind(
    task_id: &str,
    thread_id: &str,
    ask: &ActionAsk,
) -> Option<String> {
    let document = json!([
        task_id,
        thread_id,
        wire_name(&ask.kind),
        ask.target,
        ask.paths,
        chosen(&ask.detail),
        option_kinds(&ask.detail)
    ]);
    crate::util::binding_hmac(&document.to_string())
}

impl HeldBook {
    /// Ends what ran out of time and says which holds that was.
    pub(super) fn sweep(&mut self, now: i64) -> Vec<Held> {
        let mut ended = Vec::new();
        for item in &mut self.items {
            let over = match item.stage {
                Stage::Held => now >= item.deadline,
                Stage::Approved => now >= item.until,
                _ => false,
            };
            if over {
                item.stage = Stage::Expired;
                item.ask = None;
                ended.push(item.clone());
            }
        }
        ended
    }

    pub(super) fn add(&mut self, new: NewHold, now: i64) -> Added {
        let Some(bound) = bind(&new.task_id, &new.thread_id, &new.ask) else {
            return Added::Unavailable;
        };
        for item in &self.items {
            if item.bound == bound && item.deadline > now {
                match item.stage {
                    Stage::Held | Stage::Approved => return Added::Existing(item.id.clone()),
                    Stage::Denied => return Added::Denied,
                    _ => {}
                }
            }
        }
        let open = self
            .items
            .iter()
            .filter(|i| i.task_id == new.task_id && i.stage == Stage::Held)
            .count();
        if open >= OPEN_PER_TASK {
            return Added::Full;
        }
        let id = format!("hold-{}", new_id());
        self.items.push(Held {
            id: id.clone(),
            task_id: new.task_id,
            crew_id: new.crew_id,
            thread_id: new.thread_id,
            bound,
            kind: wire_name(&new.ask.kind),
            shown: new.shown,
            readable: new.readable,
            reason: new.reason,
            held_at: now,
            deadline: now + HELD_LIFETIME_SECS,
            until: 0,
            stage: Stage::Held,
            ask: Some(new.ask),
            guard: new.guard,
        });
        // Past the limit the oldest finished holds go. An approval waiting for its retry, an open hold and a denial still in
        // force (it keeps the same command from being held again) stay until they end.
        while self.items.len() > KEPT {
            let gone = |i: &Held| match i.stage {
                Stage::Used | Stage::Expired | Stage::Dismissed => true,
                Stage::Denied => i.deadline <= now,
                Stage::Held | Stage::Approved => false,
            };
            match self.items.iter().position(gone) {
                Some(at) => {
                    self.items.remove(at);
                }
                None => break,
            }
        }
        Added::New(id)
    }

    pub(super) fn get(&self, id: &str) -> Option<&Held> {
        self.items.iter().find(|item| item.id == id)
    }

    /// One hold that can still be decided. The caller has swept first.
    pub(in crate::crew::autopilot) fn open(&self, id: &str) -> std::result::Result<Held, Failure> {
        match self.get(id) {
            None => Err(Failure::Unknown),
            Some(item) if item.stage == Stage::Held => Ok(item.clone()),
            Some(item) if item.stage == Stage::Expired => Err(Failure::Over),
            Some(item) => Err(Failure::Decided(item.stage)),
        }
    }

    /// The one decision. Only a held command can be decided, and only once.
    pub(super) fn decide(
        &mut self,
        id: &str,
        now: i64,
        to: Stage,
    ) -> std::result::Result<Held, Failure> {
        let item = self.items.iter_mut().find(|i| i.id == id);
        let Some(item) = item else {
            return Err(Failure::Unknown);
        };
        match item.stage {
            Stage::Held if now < item.deadline => {}
            Stage::Held | Stage::Expired => return Err(Failure::Over),
            other => return Err(Failure::Decided(other)),
        }
        item.stage = to;
        item.ask = None;
        if to == Stage::Approved {
            item.until = now + APPROVAL_LIFETIME_SECS;
        }
        Ok(item.clone())
    }

    /// Ends one hold without a decision (its task ended, or the approval-time check refused).
    pub(super) fn close(&mut self, id: &str, to: Stage) -> Option<Held> {
        let item = self.items.iter_mut().find(|i| i.id == id)?;
        if item.stage != Stage::Held {
            return None;
        }
        item.stage = to;
        item.ask = None;
        Some(item.clone())
    }

    /// Uses the approval for exactly this request, once. Nothing else matches: not another command, other arguments, another
    /// thread, another task, a used or an expired approval.
    pub(super) fn take(
        &mut self,
        task_id: &str,
        thread_id: &str,
        bound: &str,
        now: i64,
    ) -> Option<Held> {
        let item = self.items.iter_mut().find(|i| {
            i.stage == Stage::Approved
                && i.until > now
                && i.bound == bound
                && i.task_id == task_id
                && i.thread_id == thread_id
        })?;
        item.stage = Stage::Used;
        Some(item.clone())
    }

    /// Whether an approval waiting for this request still names the targets it was held for. A hold the guard made keeps the
    /// targets it resolved; the request now resolves to `current`, and a difference voids the approval. No such approval, or a hold
    /// the guard did not make, agrees.
    pub(super) fn targets_agree(
        &self,
        task_id: &str,
        thread_id: &str,
        bound: &str,
        current: &[String],
        now: i64,
    ) -> bool {
        self.items
            .iter()
            .find(|i| {
                i.stage == Stage::Approved
                    && i.until > now
                    && i.bound == bound
                    && i.task_id == task_id
                    && i.thread_id == thread_id
            })
            .is_none_or(|i| {
                i.guard
                    .as_ref()
                    .is_none_or(|g| g.get("resolved") == Some(&json!(current)))
            })
    }

    pub(super) fn view(item: &Held, now: i64) -> wire::AutopilotHeld {
        let left = match item.stage {
            Stage::Held => item.deadline - now,
            Stage::Approved => item.until - now,
            _ => 0,
        };
        wire::AutopilotHeld {
            id: item.id.clone(),
            task_id: item.task_id.clone(),
            crew_id: item.crew_id.clone(),
            kind: item.kind.clone(),
            command: item.shown.clone(),
            reason: item.reason.clone(),
            state: item.stage.wire(),
            readable: item.readable,
            age_secs: u32::try_from((now - item.held_at).max(0)).unwrap_or(u32::MAX),
            expires_in_secs: u32::try_from(left.max(0)).unwrap_or(u32::MAX),
        }
    }
}
