//! A command Autopilot held, and a person's one-time answer to it. **No agent approves; a person may approve once.**
//!
//! A chain denial of a command (the lead said no, or a second key is missing) leaves a hold. The worker is still denied and
//! goes on. A person may then, from the app's own window, approve that exact command once, deny it or dismiss it. An approval is
//! not a rule: it covers one retry of the same command, with the same arguments, from the same worker thread, within ten minutes,
//! and the retry is checked against the always-denied list again before it is let through. Nothing on that list is ever held, and
//! an approval cannot be made for it.
//!
//! The holds live in memory only, as the account's confirmations do: a restart ends the worker's turn and drops them, and the
//! raw command (which may hold a secret) is never written to disk. What is written is the ledger row of each decision, with the
//! redacted command and a binding of the request. A hold is bound to every field of the request except a short list of the engine's own
//! bookkeeping (item and call ids, titles, reasons), which change on every request, and for an ACP request also to the option kinds
//! it offers; the
//! binding is an HMAC keyed with a value this process draws at start, so a reader of the ledger cannot test a guess at a short
//! redacted command. Each hold is decided once, under one lock, so a racing approve and deny have exactly one winner.
//!
//! Approving is the only answer that needs proof that a person is present: a grant the desktop app records after the person
//! clicks Approve in its own native dialog (see [`presence`](super::presence) and docs/crew.md, "Approving once: local presence").
//! The page sends that grant's nonce in `x-orbyn-confirm`; a caller that only speaks HTTP to the service has none. This is not
//! OS-level presence: a process of the same OS user can still drive the dialog or the shell.

use std::sync::{Mutex, MutexGuard, PoisonError};

use orbyn_contracts as wire;
use orbyn_contracts::ActionKind;
use serde_json::{Value, json};

use super::hard::{self, Scene};
use super::ledger;
use crate::app::Core;
use crate::crew::lifecycle::is_final;
use crate::crew::{key_needles, wire_name};
use crate::error::{CoreError, Result};
use crate::governance::approvals::ActionAsk;
use crate::host::presence::PresenceFor;
use crate::store::{CrewRun, CrewTask};
use crate::util::{new_id, unix_now};

/// How long a hold waits for the person, in seconds.
pub const HELD_LIFETIME_SECS: i64 = 10 * 60;
/// How long an approval waits for the worker's retry, in seconds.
pub const APPROVAL_LIFETIME_SECS: i64 = 10 * 60;
/// The longest redacted command a person is asked to approve. A longer one is held but cannot be approved once: a person must
/// be able to read all of what they approve.
pub const SHOWN_MAX: usize = 1000;
/// Open holds per task. Past this a worker's further denials are not held.
const OPEN_PER_TASK: usize = 20;
/// Holds kept in all, open or decided; the oldest decided ones go first.
const KEPT: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    Held,
    Approved,
    Denied,
    Dismissed,
    Used,
    Expired,
}

impl Stage {
    fn wire(self) -> wire::AutopilotHeldState {
        match self {
            Self::Held => wire::AutopilotHeldState::Held,
            Self::Approved => wire::AutopilotHeldState::Approved,
            Self::Denied => wire::AutopilotHeldState::Denied,
            Self::Dismissed => wire::AutopilotHeldState::Dismissed,
            Self::Used => wire::AutopilotHeldState::Used,
            Self::Expired => wire::AutopilotHeldState::Expired,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Held => "held",
            Self::Approved => "approved",
            Self::Denied => "denied",
            Self::Dismissed => "dismissed",
            Self::Used => "used",
            Self::Expired => "expired",
        }
    }
}

// No `Debug` outside tests: `ask` holds the raw command, which may hold a secret.
#[derive(Clone)]
#[cfg_attr(test, derive(Debug))]
pub(super) struct Held {
    pub id: String,
    pub task_id: String,
    pub crew_id: String,
    pub thread_id: String,
    /// The hash of the exact command, its arguments and the thread.
    pub bound: String,
    pub kind: String,
    pub shown: String,
    pub readable: bool,
    pub reason: String,
    pub held_at: i64,
    /// When the hold stops waiting for a decision.
    pub deadline: i64,
    /// When an approval stops waiting for its retry; 0 until approved.
    pub until: i64,
    pub stage: Stage,
    /// The exact request, only while it is held: it is dropped when the hold is decided or ends.
    pub ask: Option<ActionAsk>,
    /// Why the blast-radius guard held it (`{category, target, matched_by, list}`, already redacted at the source), when it did.
    /// Every ledger row of the hold carries it.
    pub guard: Option<Value>,
}

/// What a new hold is made from.
pub(super) struct NewHold {
    pub task_id: String,
    pub crew_id: String,
    pub thread_id: String,
    pub ask: ActionAsk,
    pub shown: String,
    pub readable: bool,
    pub reason: String,
    pub guard: Option<Value>,
}

/// An approval used by its retry: the hold and why it was guarded, if it was.
pub(super) struct Taken {
    pub id: String,
    pub guard: Option<Value>,
}

/// Why a decision did not happen.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Failure {
    Unknown,
    /// Its time ran out.
    Over,
    /// It was decided already, as this.
    Decided(Stage),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Added {
    New(String),
    /// The same request is already held.
    Existing(String),
    /// The person denied this exact request lately: it is not held again.
    Denied,
    /// This task has too many open holds.
    Full,
    /// This process could not draw the key its bindings are made with, so nothing is held.
    Unavailable,
}

#[derive(Default)]
pub struct HeldBook {
    items: Vec<Held>,
}

/// One hold still waiting for the person, as the one needs-you field reads it. A snapshot of the in-memory hold: the
/// read sweeps nothing and writes nothing, so asking the field never changes what it answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeldWaiting {
    pub id: String,
    pub task_id: String,
    pub crew_id: String,
    pub held_at: i64,
}

/// The flags that change what a command does, not how the engine names it. They are shown (the whole request is bound); the list
/// is the fields the engines this app runs put on a command request.
const EFFECT_FLAGS: &[(&str, &str)] = &[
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
const BOOKKEEPING: &[&str] = &[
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
fn grants_only_once(detail: &Value) -> bool {
    option_kinds(detail).is_none_or(|kinds| kinds.contains(&"allow_once"))
}

/// What the row says about the command beyond the words themselves, in the person's words: the working directory, the argument
/// list, the names (never the values) of the environment overrides, and each effect flag that is on. Empty when the request names
/// nothing that changes what runs.
fn shown_flags(detail: &Value) -> String {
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
fn command_named(detail: &Value, target: &str) -> bool {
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
pub(super) fn bind(task_id: &str, thread_id: &str, ask: &ActionAsk) -> Option<String> {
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
    pub(super) fn open(&self, id: &str) -> std::result::Result<Held, Failure> {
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

    fn view(item: &Held, now: i64) -> wire::AutopilotHeld {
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

fn lock(book: &Mutex<HeldBook>) -> MutexGuard<'_, HeldBook> {
    book.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How a person decides a held command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    Deny,
    Dismiss,
}

impl Core {
    pub(super) fn held_book(&self) -> MutexGuard<'_, HeldBook> {
        lock(&self.crew_autopilot.held)
    }

    /// Records a presence grant for a hold the way the shell would, without the describe step that an unreadable hold refuses, so a
    /// test can reach the checks that come after the grant.
    #[cfg(test)]
    pub(crate) fn held_grant_for_test(&self, id: &str, nonce: &str, now: i64) {
        let held = self.held_book().get(id).cloned().expect("a hold");
        self.presence.put(
            PresenceFor::CrewApproveOnce {
                hold: id.to_owned(),
                thread: held.thread_id,
                task: held.task_id,
                command_sha256: held.bound,
            },
            nonce.to_owned(),
            now,
        );
    }

    pub(super) fn held_needles(&self, task_id: &str) -> Vec<String> {
        self.store
            .crew_answer_key(task_id)
            .ok()
            .flatten()
            .map(|key| key_needles(&key))
            .unwrap_or_default()
    }

    /// One ledger row for a hold. A row that cannot be written is logged: the in-memory decision stands, as the hold itself is
    /// not a record.
    fn held_row(&self, held: &Held, kind: &str, extra: &Value) -> Option<i64> {
        let needles = self.held_needles(&held.task_id);
        let mut body = json!({
            "hold": held.id,
            // A deny or a dismiss has no proof of who sent it, so it says only that the call came from a local caller.
            "decided_by": match kind {
                "held" | "hold_ended" | "hold_used" => "autopilot",
                "denied_by_person" | "dismissed_by_person" => "local_caller",
                _ => "person",
            },
            "bound": format!("hmac-sha256:{}", held.bound),
            "action": { "kind": held.kind, "target": held.shown, "paths": [] },
        });
        // `user` is the person, confirmed in the desktop app; `local_caller` is a local API caller of the service, with no proof of who.
        match kind {
            "approved_once" => body["actor"] = json!("user"),
            "denied_by_person" | "dismissed_by_person" => body["actor"] = json!("local_caller"),
            _ => {}
        }
        if let (Some(into), Some(from)) = (body.as_object_mut(), extra.as_object()) {
            into.extend(from.clone());
        }
        if let Some(guard) = &held.guard {
            body["guard"] = guard.clone();
        }
        match self.store.add_crew_autopilot_event(
            &held.task_id,
            &held.crew_id,
            kind,
            &ledger::safe(&body, &needles),
        ) {
            Ok(row) => Some(row),
            Err(error) => {
                tracing::warn!(%error, "autopilot could not write a ledger row for a held command");
                None
            }
        }
    }

    fn held_ended(&self, ended: Vec<Held>) {
        for held in ended {
            self.held_row(&held, "hold_ended", &json!({ "why": "expired" }));
        }
    }

    /// Holds a chain-denied command for the person, unless it is not a command, was denied by the person a moment ago or this
    /// task holds too many. Returns the hold's id.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn held_make(
        &self,
        task: &CrewTask,
        thread_id: &str,
        ask: &ActionAsk,
        reason: &str,
        needles: &[String],
        now: i64,
    ) -> Option<String> {
        self.held_make_guarded(task, thread_id, ask, reason, needles, None, now)
    }

    /// As [`Self::held_make`], for a command the blast-radius guard held: `guard` is what the ledger rows of the hold say about why.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn held_make_guarded(
        &self,
        task: &CrewTask,
        thread_id: &str,
        ask: &ActionAsk,
        reason: &str,
        needles: &[String],
        guard: Option<&Value>,
        now: i64,
    ) -> Option<String> {
        if ask.kind != ActionKind::Command {
            return None;
        }
        // The row says what runs, not only how the engine named it: the redacted command, the working directory and the flags that
        // change its effect. A newline or an invisible character becomes a visible mark, so the row cannot draw a line of its own or
        // reorder what a person reads.
        let mut text = crate::crew::withhold(&crate::crew::redact(&ask.target), needles);
        text.push_str(&crate::crew::withhold(
            &crate::crew::redact(&shown_flags(&ask.detail)),
            needles,
        ));
        let text = super::presence::plain(&text);
        // A hold is approved once only when the person can read all of what would run and the engine's own request names it: a
        // target that fell back to a reason or a title, or one too long to show whole, is held for a deny or a dismiss and nothing
        // else.
        let readable_by_length = text.chars().count() <= SHOWN_MAX;
        let mut shown: String = text.chars().take(SHOWN_MAX).collect();
        // The same last check as a ledger row: what is shown holds no secret and no key text, or nothing is shown and nothing can
        // be approved.
        let shown_value = json!(shown);
        let readable = readable_by_length
            && command_named(&ask.detail, &ask.target)
            && grants_only_once(&ask.detail)
            && crate::crew::refuse_secret(&shown_value).is_ok()
            && crate::crew::refuse_leak(&shown_value, needles).is_ok();
        if !readable && !shown.is_empty() && crate::crew::refuse_secret(&shown_value).is_err() {
            shown = "No command can be shown.".to_owned();
        }
        let new = NewHold {
            task_id: task.id.clone(),
            crew_id: task.crew_id.clone(),
            thread_id: thread_id.to_owned(),
            ask: ask.clone(),
            shown,
            readable,
            reason: super::presence::plain(&ledger::shown(reason, needles)),
            guard: guard.cloned(),
        };
        let (added, ended) = {
            let mut book = self.held_book();
            let ended = book.sweep(now);
            (book.add(new, now), ended)
        };
        self.held_ended(ended);
        match added {
            Added::New(id) => {
                let held = self.held_book().get(&id).cloned()?;
                self.held_row(
                    &held,
                    "held",
                    &json!({ "reason": held.reason, "readable": held.readable, "expires_in_secs": HELD_LIFETIME_SECS }),
                );
                Some(id)
            }
            Added::Existing(id) => Some(id),
            Added::Denied | Added::Full | Added::Unavailable => None,
        }
    }

    /// Uses the person's approval for this exact request, if there is a live one. The caller has already checked the
    /// always-denied list for this request.
    pub(super) fn held_take(
        &self,
        task: &CrewTask,
        thread_id: &str,
        ask: &ActionAsk,
        current: &[String],
        now: i64,
    ) -> Option<Taken> {
        let bound = bind(&task.id, thread_id, ask)?;
        let (taken, ended) = {
            let mut book = self.held_book();
            let ended = book.sweep(now);
            let agree = book.targets_agree(&task.id, thread_id, &bound, current, now);
            (
                agree
                    .then(|| book.take(&task.id, thread_id, &bound, now))
                    .flatten(),
                ended,
            )
        };
        self.held_ended(ended);
        let held = taken?;
        self.held_row(&held, "hold_used", &json!({ "used": true }));
        Some(Taken {
            id: held.id,
            guard: held.guard,
        })
    }

    /// Holds still open or decided lately, newest first. A hold whose task has ended is closed here.
    pub fn autopilot_held(&self) -> Result<wire::AutopilotHeldList> {
        self.autopilot_held_at(unix_now())
    }

    /// The holds still waiting for the person, for the one needs-you field. A snapshot of the in-memory book: it sweeps
    /// nothing, and a hold past its deadline is no longer a wait even before a sweep closes it. A hold whose worker's task
    /// is over is not a wait either — the task ended and the approve path would close the hold as over — even though the
    /// hold stays in the book until its deadline or the next sweep. The live-worker check reads the store, so it runs
    /// outside the book's borrow, as `held_sweep` does.
    pub(crate) fn held_waiting(&self, now: i64) -> Vec<HeldWaiting> {
        let open: Vec<(HeldWaiting, String)> = self
            .held_book()
            .items
            .iter()
            .filter(|item| item.stage == Stage::Held && item.deadline > now)
            .map(|item| {
                (
                    HeldWaiting {
                        id: item.id.clone(),
                        task_id: item.task_id.clone(),
                        crew_id: item.crew_id.clone(),
                        held_at: item.held_at,
                    },
                    item.thread_id.clone(),
                )
            })
            .collect();
        open.into_iter()
            .filter(|(waiting, thread)| {
                self.live_worker(thread)
                    .is_some_and(|(task, _)| task.id == waiting.task_id)
            })
            .map(|(waiting, _)| waiting)
            .collect()
    }

    pub(crate) fn autopilot_held_at(&self, now: i64) -> Result<wire::AutopilotHeldList> {
        self.crew_preview_only()?;
        self.held_sweep(now);
        let items = self
            .held_book()
            .items
            .iter()
            .rev()
            .map(|i| HeldBook::view(i, now))
            .collect();
        Ok(wire::AutopilotHeldList {
            items,
            hold_secs: u32::try_from(HELD_LIFETIME_SECS).unwrap_or(0),
            approval_secs: u32::try_from(APPROVAL_LIFETIME_SECS).unwrap_or(0),
        })
    }

    /// Ends what ran out of time, and every open hold or approval whose worker's task is over.
    pub(super) fn held_sweep(&self, now: i64) {
        let ended = self.held_book().sweep(now);
        self.held_ended(ended);
        let open: Vec<(String, String)> = self
            .held_book()
            .items
            .iter()
            .filter(|i| matches!(i.stage, Stage::Held | Stage::Approved))
            .map(|i| (i.id.clone(), i.thread_id.clone()))
            .collect();
        for (id, thread) in open {
            if self.live_worker(&thread).is_none() {
                self.held_ended_by_task(&id);
            }
        }
    }

    pub(super) fn held_ended_by_task(&self, id: &str) {
        let closed = {
            let mut book = self.held_book();
            let Some(item) = book.items.iter_mut().find(|i| i.id == id) else {
                return;
            };
            if !matches!(item.stage, Stage::Held | Stage::Approved) {
                return;
            }
            item.stage = Stage::Expired;
            item.ask = None;
            item.clone()
        };
        self.held_row(&closed, "hold_ended", &json!({ "why": "task_ended" }));
    }

    /// The task and run of a worker thread that is still running a task.
    pub(super) fn live_worker(&self, thread_id: &str) -> Option<(CrewTask, CrewRun)> {
        let (task, run) = self.store.crew_task_for_worker(thread_id).ok().flatten()?;
        (!is_final(&task.state)).then_some((task, run))
    }

    fn held_failure(failure: Failure) -> CoreError {
        match failure {
            Failure::Unknown => CoreError::NotFound("held command".into()),
            Failure::Over => CoreError::Gone(
                "This command is no longer held: its time ran out or its task ended.".into(),
            ),
            Failure::Decided(stage) => CoreError::InvalidTransition {
                from: stage.name().into(),
                to: "decided".into(),
            },
        }
    }

    /// Approves one held command, once. Only a person's action: the call needs the nonce the desktop app recorded when the
    /// person clicked Approve in its own dialog for this hold, as the hold stands now (see [`PresenceFor`]), and nothing else in
    /// the core calls it. It checks, in this order: that a desktop shell exists, the grant (without using it), that the hold is
    /// open, that its task is still running, that the command can be read whole, and the always-denied list again, now; then uses
    /// the grant up and decides, once. A refusal at any step leaves the grant as it was.
    pub async fn autopilot_approve_once(
        &self,
        id: &str,
        nonce: Option<&str>,
    ) -> Result<wire::AutopilotHeld> {
        self.autopilot_approve_once_at(id, nonce, unix_now()).await
    }

    pub(crate) async fn autopilot_approve_once_at(
        &self,
        id: &str,
        nonce: Option<&str>,
        now: i64,
    ) -> Result<wire::AutopilotHeld> {
        self.crew_preview_only()?;
        super::merge::valid_id(id)?;
        if !self.shell.attached() {
            return Err(CoreError::DesktopRequired);
        }
        self.held_sweep(now);
        // A hold that is not there has no grant, so it answers as a missing grant does.
        let seen = self.held_book().get(id).cloned();
        let want = |held: Option<&Held>| PresenceFor::CrewApproveOnce {
            hold: id.to_owned(),
            thread: held.map(|h| h.thread_id.clone()).unwrap_or_default(),
            task: held.map(|h| h.task_id.clone()).unwrap_or_default(),
            command_sha256: held.map(|h| h.bound.clone()).unwrap_or_default(),
        };
        if !self
            .presence
            .confirmed_for(&want(seen.as_ref()), nonce, now)
        {
            return Err(CoreError::PresenceRequired);
        }
        let held = self.held_book().open(id).map_err(Self::held_failure)?;
        let Some((task, run)) = self
            .live_worker(&held.thread_id)
            .filter(|(t, _)| t.id == held.task_id)
        else {
            self.held_ended_by_task(id);
            return Err(Self::held_failure(Failure::Over));
        };
        if !held.readable {
            return Err(CoreError::Invalid(
                "This command cannot be shown whole, so it cannot be approved once.".into(),
            ));
        }
        if let Some(refusal) = self.refuse_now(&task, &run, &held).await? {
            let closed = self.held_book().close(id, Stage::Denied);
            if let Some(closed) = closed {
                let mut body = json!({ "decided_by": "hard_rule", "actor": "user", "rule": refusal.id, "name": refusal.rule, "why": "always_denied_at_approval" });
                if let Some(detail) = &refusal.detail {
                    body["detail"] = json!(detail);
                }
                self.held_row(&closed, "denied_by_person", &body);
            }
            return Err(CoreError::PolicyDenied(super::review::denied_words(
                refusal.id,
                refusal.rule,
                refusal.detail.as_deref(),
            )));
        }
        if self.targets_changed(&task, &run, &held).await? {
            return Err(CoreError::PolicyDenied(
                "The target changed since this command was held, so it cannot be approved. Ask the worker to run it again."
                    .into(),
            ));
        }
        // The grant is used up here, then the one decision is made: a racing deny or a second approve loses.
        if !self.presence.take(&want(Some(&held)), nonce, now) {
            return Err(CoreError::PresenceRequired);
        }
        let decided = self.held_book().decide(id, now, Stage::Approved);
        let held = decided.map_err(Self::held_failure)?;
        self.held_row(
            &held,
            "approved_once",
            &json!({ "via": "desktop_presence", "expires_in_secs": APPROVAL_LIFETIME_SECS }),
        );
        Ok(HeldBook::view(&held, now))
    }

    /// Whether the guard now resolves the held command to other targets than it did when it was held (a git remote that was pointed
    /// elsewhere, say). A hold the guard did not make never changes.
    async fn targets_changed(&self, task: &CrewTask, run: &CrewRun, held: &Held) -> Result<bool> {
        let Some(then) = held.guard.as_ref().map(|g| g.get("resolved").cloned()) else {
            return Ok(false);
        };
        let (Some(ask), Some(key), Some(worktree)) = (
            held.ask.as_ref(),
            self.store.crew_answer_key(&task.id)?,
            run.worktree.as_deref().map(std::path::PathBuf::from),
        ) else {
            return Err(CoreError::Gone(
                "This command can no longer be checked.".into(),
            ));
        };
        let ground = super::review::Ground::read(self, &worktree, run.base_commit.as_deref()).await;
        let scene: Scene<'_> = ground.scene(&key.protected_paths);
        let ctx = hard::context(ask.kind, &ask.target, &ask.paths, &scene);
        let now: Vec<String> = self
            .guard_of(&ctx, &worktree)
            .await?
            .map(|g| g.resolved)
            .unwrap_or_default();
        Ok(then != Some(json!(now)))
    }

    /// The always-denied list, against the exact request, as it stands now.
    async fn refuse_now(
        &self,
        task: &CrewTask,
        run: &CrewRun,
        held: &Held,
    ) -> Result<Option<hard::Refusal>> {
        let (Some(ask), Some(key), Some(worktree)) = (
            held.ask.as_ref(),
            self.store.crew_answer_key(&task.id)?,
            run.worktree.as_deref().map(std::path::PathBuf::from),
        ) else {
            return Err(CoreError::Gone(
                "This command can no longer be checked.".into(),
            ));
        };
        let ground = super::review::Ground::read(self, &worktree, run.base_commit.as_deref()).await;
        let scene: Scene<'_> = ground.scene(&key.protected_paths);
        Ok(hard::refuse(ask.kind, &ask.target, &ask.paths, &scene))
    }

    /// Denies a held command: the worker is not told to retry, and the same command is not held again for the rest of the hold's
    /// time. No password: it only ever refuses.
    pub fn autopilot_deny_held(&self, id: &str) -> Result<wire::AutopilotHeld> {
        self.decide_held(id, Decision::Deny, unix_now())
    }

    /// Dismisses a held command from the list without a decision. A retry may be held again.
    pub fn autopilot_dismiss_held(&self, id: &str) -> Result<wire::AutopilotHeld> {
        self.decide_held(id, Decision::Dismiss, unix_now())
    }

    pub(crate) fn decide_held(
        &self,
        id: &str,
        how: Decision,
        now: i64,
    ) -> Result<wire::AutopilotHeld> {
        self.crew_preview_only()?;
        super::merge::valid_id(id)?;
        self.held_sweep(now);
        let (stage, kind) = match how {
            Decision::Deny => (Stage::Denied, "denied_by_person"),
            Decision::Dismiss => (Stage::Dismissed, "dismissed_by_person"),
        };
        let held = self
            .held_book()
            .decide(id, now, stage)
            .map_err(Self::held_failure)?;
        self.held_row(&held, kind, &json!({ "via": "local_session" }));
        Ok(HeldBook::view(&held, now))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    /// The key a hold is bound with. The key is drawn from the OS at the first call; a test process has one.
    fn bound(task: &str, thread: &str, ask: &ActionAsk) -> String {
        bind(task, thread, ask).expect("this process draws its binding key")
    }

    fn ask(command: &str) -> ActionAsk {
        ActionAsk {
            kind: ActionKind::Command,
            target: command.to_owned(),
            summary: String::new(),
            detail: json!({ "cwd": "/w", "args": ["a"] }),
            paths: Vec::new(),
        }
    }

    fn new_hold(command: &str, thread: &str) -> NewHold {
        NewHold {
            task_id: "t-1".into(),
            crew_id: "c-1".into(),
            thread_id: thread.into(),
            ask: ask(command),
            shown: command.into(),
            readable: true,
            reason: "no".into(),
            guard: None,
        }
    }

    fn held(book: &mut HeldBook, command: &str) -> String {
        match book.add(new_hold(command, "w-1"), 100) {
            Added::New(id) => id,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_binding_covers_the_command_its_arguments_and_its_working_directory() {
        let base = bound("t-1", "w-1", &ask("make deploy"));
        assert_eq!(base, bound("t-1", "w-1", &ask("make deploy")));
        assert_ne!(base, bound("t-1", "w-1", &ask("make deploy ")));
        assert_ne!(base, bound("t-1", "w-2", &ask("make deploy")));
        assert_ne!(base, bound("t-2", "w-1", &ask("make deploy")));
        let mut other_args = ask("make deploy");
        other_args.detail = json!({ "cwd": "/w", "args": ["b"] });
        assert_ne!(base, bound("t-1", "w-1", &other_args));
        let mut reordered = ask("make deploy");
        reordered.detail = json!({ "args": ["a"], "cwd": "/w" });
        assert_eq!(base, bound("t-1", "w-1", &reordered));
        let mut other_cwd = ask("make deploy");
        other_cwd.detail = json!({ "cwd": "/elsewhere", "args": ["a"] });
        assert_ne!(base, bound("t-1", "w-1", &other_cwd));
        let mut with_path = ask("make deploy");
        with_path.paths = vec!["x".into()];
        assert_ne!(base, bound("t-1", "w-1", &with_path));
    }

    /// A real retry repeats the command and its effect, not the engine's own item id, turn id, title or description: those change
    /// on every request, so binding them makes an approval that never matches.
    #[test]
    fn the_binding_ignores_the_engine_s_item_id_turn_title_and_description() {
        let mut first = ask("make deploy");
        first.detail = json!({
            "itemId": "cmd-1", "threadId": "th-1", "turnId": "turn-1", "startedAtMs": 3,
            "command": "make deploy", "cwd": "/w", "reason": "deploy the app",
        });
        let mut retry = ask("make deploy");
        retry.detail = json!({
            "itemId": "cmd-2", "threadId": "th-1", "turnId": "turn-2", "startedAtMs": 9,
            "command": "make deploy", "cwd": "/w", "reason": "deploy the app, again",
        });
        assert_eq!(bound("t-1", "w-1", &first), bound("t-1", "w-1", &retry));
        let mcp = |description: &str| {
            let mut one = ask("make deploy");
            one.detail = json!({ "tool": "Bash", "input": { "command": "make deploy", "cwd": "/w", "description": description } });
            one
        };
        assert_eq!(
            bound("t-1", "w-1", &mcp("one")),
            bound("t-1", "w-1", &mcp("two"))
        );
        let acp = |tool_call: &str| {
            let mut one = ask("make deploy");
            one.detail = json!({ "sessionId": "s-1", "toolCall": { "toolCallId": tool_call, "title": "Run make", "kind": "execute", "rawInput": { "command": "make deploy", "cwd": "/w" } } });
            one
        };
        assert_eq!(
            bound("t-1", "w-1", &acp("c1")),
            bound("t-1", "w-1", &acp("c2"))
        );
    }

    /// A ledger reader knows every field a hold is bound to. What they must not get is the digest itself: it is keyed with a
    /// secret this process draws at start, so a guess at a short redacted command cannot be tested against the row.
    #[test]
    fn the_ledger_binding_is_keyed_so_a_reader_cannot_test_a_guess() {
        // The unkeyed document of these same fields, which is what a reader can build before the change.
        let guess = json!([
            "t-1",
            "w-1",
            "command",
            "make deploy",
            [],
            [["args", ["a"]], ["cwd", "/w"]]
        ]);
        let guess = crate::util::sha256_hex(guess.to_string().as_bytes());
        let key = bound("t-1", "w-1", &ask("make deploy"));
        assert_eq!(
            key,
            bound("t-1", "w-1", &ask("make deploy")),
            "stable in this process"
        );
        assert_ne!(key, guess, "a reader's unkeyed guess does not match");
        assert_eq!(key.chars().count(), 64);
    }

    /// Both landing orders: whichever decision arrives first is the one decision, and the loser is told the hold is decided.
    #[test]
    fn an_approve_and_a_deny_landing_in_either_order_have_one_winner() {
        let mut book = HeldBook::default();
        let id = held(&mut book, "first-approve");
        book.decide(&id, 101, Stage::Approved).unwrap();
        assert_eq!(
            book.decide(&id, 102, Stage::Denied).unwrap_err(),
            Failure::Decided(Stage::Approved)
        );
        assert_eq!(book.get(&id).unwrap().stage, Stage::Approved);

        let mut book = HeldBook::default();
        let id = held(&mut book, "first-deny");
        book.decide(&id, 101, Stage::Denied).unwrap();
        assert_eq!(
            book.decide(&id, 102, Stage::Approved).unwrap_err(),
            Failure::Decided(Stage::Denied)
        );
        assert_eq!(book.get(&id).unwrap().stage, Stage::Denied);
    }

    #[test]
    fn an_approval_is_used_once_and_only_by_the_same_request() {
        let mut book = HeldBook::default();
        let id = held(&mut book, "make deploy");
        let key = bound("t-1", "w-1", &ask("make deploy"));
        assert!(
            book.take("t-1", "w-1", &key, 101).is_none(),
            "not approved yet"
        );
        book.decide(&id, 110, Stage::Approved).unwrap();
        assert!(
            book.get(&id).unwrap().ask.is_none(),
            "the raw request is dropped"
        );
        let other = bound("t-1", "w-1", &ask("make deploy now"));
        assert!(book.take("t-1", "w-1", &other, 111).is_none());
        assert!(
            book.take("t-1", "w-2", &key, 111).is_none(),
            "another thread"
        );
        assert!(book.take("t-2", "w-1", &key, 111).is_none(), "another task");
        assert_eq!(book.take("t-1", "w-1", &key, 112).unwrap().id, id);
        assert!(book.take("t-1", "w-1", &key, 113).is_none(), "used up");
        assert_eq!(book.get(&id).unwrap().stage, Stage::Used);
    }

    #[test]
    fn a_hold_and_an_approval_expire() {
        let mut book = HeldBook::default();
        let id = held(&mut book, "a");
        assert_eq!(book.sweep(100 + HELD_LIFETIME_SECS - 1).len(), 0);
        assert_eq!(book.sweep(100 + HELD_LIFETIME_SECS).len(), 1);
        assert_eq!(
            book.decide(&id, 100 + HELD_LIFETIME_SECS, Stage::Approved)
                .unwrap_err(),
            Failure::Over
        );
        let id = held(&mut book, "b");
        book.decide(&id, 200, Stage::Approved).unwrap();
        let key = bound("t-1", "w-1", &ask("b"));
        assert!(
            book.take("t-1", "w-1", &key, 200 + APPROVAL_LIFETIME_SECS)
                .is_none()
        );
    }

    #[test]
    fn a_hold_is_decided_once_and_a_denial_stands() {
        let mut book = HeldBook::default();
        let id = held(&mut book, "a");
        book.decide(&id, 101, Stage::Denied).unwrap();
        assert_eq!(
            book.decide(&id, 102, Stage::Approved).unwrap_err(),
            Failure::Decided(Stage::Denied)
        );
        assert_eq!(book.add(new_hold("a", "w-1"), 103), Added::Denied);
        assert_eq!(
            book.decide("nope", 102, Stage::Denied).unwrap_err(),
            Failure::Unknown
        );
    }

    #[test]
    fn the_same_request_is_one_hold_and_a_task_holds_a_bounded_number() {
        let mut book = HeldBook::default();
        let id = held(&mut book, "a");
        assert_eq!(book.add(new_hold("a", "w-1"), 101), Added::Existing(id));
        for n in 0..OPEN_PER_TASK - 1 {
            held(&mut book, &format!("c{n}"));
        }
        assert_eq!(book.add(new_hold("zzz", "w-1"), 102), Added::Full);
    }

    #[test]
    fn eviction_keeps_an_approval_an_open_hold_and_a_denial_in_force() {
        let mut book = HeldBook::default();
        let approved = held(&mut book, "approved");
        book.decide(&approved, 101, Stage::Approved).unwrap();
        let denied = held(&mut book, "denied");
        book.decide(&denied, 101, Stage::Denied).unwrap();
        for n in 0..KEPT + 10 {
            let mut hold = new_hold(&format!("n{n}"), "w-1");
            hold.task_id = format!("t-{n}");
            if let Added::New(id) = book.add(hold, 102) {
                book.decide(&id, 103, Stage::Dismissed).unwrap();
            }
        }
        assert!(book.items.len() <= KEPT + 1);
        assert_eq!(book.get(&approved).unwrap().stage, Stage::Approved);
        assert_eq!(book.get(&denied).unwrap().stage, Stage::Denied);
    }

    #[test]
    fn a_racing_approve_and_deny_have_exactly_one_winner() {
        for _ in 0..50 {
            let book = Arc::new(Mutex::new(HeldBook::default()));
            let id = held(&mut lock(&book), "a");
            let mut threads = Vec::new();
            for to in [
                Stage::Approved,
                Stage::Denied,
                Stage::Approved,
                Stage::Dismissed,
            ] {
                let (book, id) = (book.clone(), id.clone());
                threads.push(std::thread::spawn(move || {
                    lock(&book).decide(&id, 101, to).is_ok()
                }));
            }
            let wins = threads
                .into_iter()
                .map(|t| t.join().unwrap())
                .filter(|won| *won)
                .count();
            assert_eq!(wins, 1);
        }
    }
}
