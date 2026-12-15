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

mod api;
mod book;

use std::sync::{Mutex, MutexGuard, PoisonError};

use orbyn_contracts as wire;
use serde_json::Value;

use crate::governance::approvals::ActionAsk;

use book::bind;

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
    pub(super) fn wire(self) -> wire::AutopilotHeldState {
        match self {
            Self::Held => wire::AutopilotHeldState::Held,
            Self::Approved => wire::AutopilotHeldState::Approved,
            Self::Denied => wire::AutopilotHeldState::Denied,
            Self::Dismissed => wire::AutopilotHeldState::Dismissed,
            Self::Used => wire::AutopilotHeldState::Used,
            Self::Expired => wire::AutopilotHeldState::Expired,
        }
    }

    pub(super) fn name(self) -> &'static str {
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

pub(super) fn lock(book: &Mutex<HeldBook>) -> MutexGuard<'_, HeldBook> {
    book.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How a person decides a held command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    Deny,
    Dismiss,
}

#[cfg(test)]
mod tests;
