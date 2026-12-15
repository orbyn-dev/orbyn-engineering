//! The single gate every engine action passes: policy first, then a person.
//! Any failure on this path is a denial.

mod device;
mod gate;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use orbyn_contracts::{
    ActionKind, AgentDeviceStatus, Approval, ApprovalState, ApprovalVia, PermissionMode,
    PolicyDecision, PolicyEffect,
};
use serde_json::Value;
use tokio::sync::oneshot;

use crate::store::Store;

tokio::task_local! {
    /// The Code Mode call running on this task. The gate copies it onto an approval it creates, so the card
    /// can show where the ask came from. It is never read for a decision.
    static VIA: ApprovalVia;
}

/// Runs `work` so an approval it creates names `via` as its origin.
pub async fn with_via<F: std::future::Future>(via: ApprovalVia, work: F) -> F::Output {
    VIA.scope(via, work).await
}

fn current_via() -> Option<ApprovalVia> {
    VIA.try_with(Clone::clone).ok()
}

pub use crate::util::primitives::run_types::{RunScope, WriteScope, resolve_existing};

/// True when the thread's mode answers an action nobody wrote a rule for.
/// Computer, browser and device actions always reach a person; no mode allows them.
fn mode_accepts(mode: PermissionMode, kind: ActionKind) -> bool {
    match (mode, kind) {
        (_, ActionKind::Computer | ActionKind::Browser | ActionKind::Device)
        | (PermissionMode::Supervised, _) => false,
        (PermissionMode::FullAccess, _) => true,
        (PermissionMode::Auto, ActionKind::Command | ActionKind::FileChange) => true,
        (PermissionMode::AutoEdits, ActionKind::FileChange) => true,
        _ => false,
    }
}

/// One action an engine wants to take.
#[derive(Clone, Debug)]
pub struct ActionAsk {
    pub kind: ActionKind,
    pub target: String,
    pub summary: String,
    pub detail: Value,
    /// Files a write touches; empty means `target` names the file.
    pub paths: Vec<String>,
}

/// An agent asking to drive one connected device. A device request never reads a
/// rule or the thread's permission mode: it always reaches a person unless this
/// thread already holds a grant for this device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceAsk {
    pub device_id: String,
    pub agent: String,
}

/// What the live device list said about a request's device. A thread grant is
/// compared with this every time, so an id reused by a new device asks again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceFacts {
    pub platform: String,
    pub name: String,
}

/// One request as a shim opens it: the id to poll and the state it starts in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceOpened {
    pub id: String,
    pub status: AgentDeviceStatus,
}

/// A person's answer to a device request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceDecision {
    /// This request only; the approval row is the whole grant.
    Once,
    /// Also store a grant for this thread and this device.
    Thread,
    /// Answer from the grant this thread already holds for the device, leaving
    /// that grant as it is.
    Reuse,
    /// Deny, keeping the words for the agent.
    Deny,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Deny(String),
}

impl Verdict {
    pub fn is_allowed(&self) -> bool {
        matches!(self, Self::Allow)
    }
}

/// What Crew's Autopilot says about an action before a rule or a person is asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Review {
    /// No opinion: policy, then a person, as always.
    Pass,
    /// Autopilot leaves this to a person: the thread's own permission mode does not accept it, though a rule still can.
    Person,
    /// Approved by the chain. A person's deny rule still wins; a rule that allows or none lets it through.
    Approved,
    /// Refused, with the words the requester reads. No rule, mode or person's allow can undo it.
    Deny(String),
}

/// The check Crew's Autopilot installs on the gate. It is bound only when the Crew Preview flag is on.
#[async_trait::async_trait]
pub trait ActionReview: Send + Sync {
    async fn review(&self, scope: &RunScope, ask: &ActionAsk) -> Review;

    /// Called by [`ApprovalGate`] when an action that did not receive `Review::Deny` from
    /// [`Self::review`] is subsequently denied, timed out, or dropped before completion, so
    /// stateful per-run guards can release any provisional reservation.
    fn note_denied(&self, _scope: &RunScope, _ask: &ActionAsk) {}
}

/// The check a Crew worker's file lease installs on the gate (H10), asked when no [`ActionReview`]
/// is bound, so a lease refusal never depends on Autopilot having been wired. A check that cannot
/// be made is a `Deny`, never a `Pass`.
#[async_trait::async_trait]
pub trait ActionLease: Send + Sync {
    async fn lease(&self, scope: &RunScope, ask: &ActionAsk) -> Review;
}

/// How many approvals one run may have waiting at once. A stalled or hostile engine gets a plain denial past
/// this instead of growing the gate and the store's pending list without bound.
const MAX_WAITING_APPROVALS: usize = 32;

pub struct ApprovalGate {
    store: Arc<Store>,
    review: std::sync::OnceLock<Arc<dyn ActionReview>>,
    lease: std::sync::OnceLock<Arc<dyn ActionLease>>,
    waiters: Mutex<HashMap<String, oneshot::Sender<ApprovalState>>>,
    /// Approvals currently waiting, counted per run.
    waiting_runs: Mutex<HashMap<String, usize>>,
    /// Words for the engine, between a denial and its waiter reading them.
    feedback: Mutex<HashMap<String, String>>,
    timeout: Duration,
}

fn policy_verb(effect: PolicyEffect) -> &'static str {
    match effect {
        PolicyEffect::Allow => "allow",
        PolicyEffect::Ask => "ask",
        PolicyEffect::Deny => "deny",
    }
}

/// Holds this run's waiting-approval count for as long as one request is in flight.
struct WaitingGuard<'a> {
    gate: &'a ApprovalGate,
    run: String,
}

impl Drop for WaitingGuard<'_> {
    fn drop(&mut self) {
        let mut waiting = self
            .gate
            .waiting_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(count) = waiting.get_mut(&self.run) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                waiting.remove(&self.run);
            }
        }
    }
}

/// Calls `on_wait(false)` when a held approval wait ends, even on timeout or cancellation.
struct WaitNotifyGuard<'a, F: Fn(bool)> {
    on_wait: &'a F,
}

impl<F: Fn(bool)> Drop for WaitNotifyGuard<'_, F> {
    fn drop(&mut self) {
        (self.on_wait)(false);
    }
}

/// Expires the approval if `request` is dropped before an outcome, for example
/// when an MCP client disconnects during its long poll.
struct PendingGuard<'a> {
    gate: &'a ApprovalGate,
    id: String,
    settled: bool,
}

impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        if self.settled {
            return;
        }
        self.gate.lock().remove(&self.id);
        if let Err(error) = self
            .gate
            .store
            .expire_approval(&self.id, "system:abandoned")
        {
            // A row that was never created is not an error here.
            tracing::debug!(%error, "abandoned approval had nothing to expire");
        }
    }
}

#[cfg(test)]
mod device_tests;

#[cfg(test)]
mod tests;
