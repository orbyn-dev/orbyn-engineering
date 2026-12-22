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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalPersistence {
    Once,
    Session,
    Permanent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    AllowWith(ApprovalPersistence),
    Deny(String),
}

impl Verdict {
    pub fn is_allowed(&self) -> bool {
        matches!(self, Self::Allow | Self::AllowWith(_))
    }

    pub fn persistence(&self) -> ApprovalPersistence {
        match self {
            Self::Allow | Self::Deny(_) => ApprovalPersistence::Once,
            Self::AllowWith(persistence) => *persistence,
        }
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

/// Listener invoked right after a durable pending approval row is created for a person.
pub type PendingApprovalListener = Arc<dyn Fn(&str, &RunScope, &ActionAsk) + Send + Sync>;

pub struct ApprovalGate {
    store: Arc<Store>,
    review: std::sync::OnceLock<Arc<dyn ActionReview>>,
    lease: std::sync::OnceLock<Arc<dyn ActionLease>>,
    on_pending: Mutex<Option<PendingApprovalListener>>,
    waiters: Mutex<HashMap<String, oneshot::Sender<ApprovalState>>>,
    /// Approvals currently waiting, counted per run.
    waiting_runs: Mutex<HashMap<String, usize>>,
    /// Words for the engine, between a denial and its waiter reading them.
    feedback: Mutex<HashMap<String, String>>,
    /// Persistence scope for an allowed approval, between decision and its waiter reading it.
    persistence_hints: Mutex<HashMap<String, ApprovalPersistence>>,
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

impl ApprovalGate {
    /// Installs an optional listener notified whenever a durable pending approval is created.
    pub fn bind_pending_listener(&self, listener: PendingApprovalListener) {
        *self
            .on_pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(listener);
    }

    /// Wakes the waiters of approvals that `finish_run` expired.
    pub fn settle(&self, approvals: &[Approval]) {
        for approval in approvals {
            self.wake(&approval.id, approval.state);
        }
    }

    pub(super) fn keep_persistence(&self, id: &str, persistence: ApprovalPersistence) {
        self.persistence_hints
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(id.to_owned(), persistence);
    }

    pub(super) fn take_persistence(&self, id: &str) -> Option<ApprovalPersistence> {
        self.persistence_hints
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(id)
    }

    pub(super) fn take_feedback(&self, id: &str) -> Option<String> {
        self.feedback
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(id)
    }

    pub(super) fn wake(&self, id: &str, state: ApprovalState) {
        if let Some(sender) = self.lock().remove(id) {
            let _ = sender.send(state);
        }
    }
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
        self.gate.take_persistence(&self.id);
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
pub(crate) mod tests;

#[cfg(test)]
mod persistence_tests {
    use super::*;
    use crate::store::{Admission, NewProject, NewThread};
    use crate::testing::TempDir;
    use orbyn_contracts::PermissionMode;

    fn setup() -> (TempDir, Arc<Store>, RunScope) {
        let dir = TempDir::new();
        let store = Arc::new(Store::open(&dir.path().join("db"), "e").unwrap());
        let project = store
            .add_project(NewProject {
                path: "/r",
                name: "r",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        store.trust_project(&project.id, "t").unwrap();
        let thread = store
            .create_thread(NewThread {
                project_id: project.id,
                title: "t".into(),
                engine: "fake".into(),
                model: None,
                cwd: "/r".into(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let run = store
            .admit_run(Admission {
                thread_id: &thread.id,
                prompt: "p",
                actor: "t",
            })
            .unwrap();
        store.mark_starting(&run.id).unwrap();
        store.mark_running(&run.id).unwrap();
        let scope = RunScope {
            run_id: run.id,
            thread_id: thread.id,
            project_id: thread.project_id,
            engine: "fake".into(),
            family: "fake".into(),
            write_scope: None,
            mode: PermissionMode::Supervised,
        };
        (dir, store, scope)
    }

    fn cmd_ask() -> ActionAsk {
        ActionAsk {
            kind: ActionKind::Command,
            target: "ls".into(),
            summary: "ls".into(),
            detail: Value::Null,
            paths: Vec::new(),
        }
    }

    #[test]
    fn verdict_helpers_reflect_persistence_and_allow_state() {
        assert!(Verdict::Allow.is_allowed());
        assert_eq!(Verdict::Allow.persistence(), ApprovalPersistence::Once);

        let session = Verdict::AllowWith(ApprovalPersistence::Session);
        assert!(session.is_allowed());
        assert_eq!(session.persistence(), ApprovalPersistence::Session);

        let permanent = Verdict::AllowWith(ApprovalPersistence::Permanent);
        assert!(permanent.is_allowed());
        assert_eq!(permanent.persistence(), ApprovalPersistence::Permanent);

        let denied = Verdict::Deny("nope".into());
        assert!(!denied.is_allowed());
        assert_eq!(denied.persistence(), ApprovalPersistence::Once);
    }

    #[tokio::test]
    async fn decide_with_persistence_routes_once_session_and_permanent() {
        let (_dir, store, scope) = setup();
        let gate = Arc::new(ApprovalGate::new(store.clone(), Duration::from_secs(5)));

        let cases = [
            (false, None, Verdict::Allow),
            (false, Some(ApprovalPersistence::Once), Verdict::Allow),
            (
                false,
                Some(ApprovalPersistence::Session),
                Verdict::AllowWith(ApprovalPersistence::Session),
            ),
            (
                false,
                Some(ApprovalPersistence::Permanent),
                Verdict::AllowWith(ApprovalPersistence::Permanent),
            ),
            (
                true,
                None,
                Verdict::AllowWith(ApprovalPersistence::Permanent),
            ),
        ];

        for (index, (remember, persistence, expected)) in cases.into_iter().enumerate() {
            let mut ask = cmd_ask();
            ask.target = format!("cmd-{index}");
            let waiting = {
                let (gate, scope) = (gate.clone(), scope.clone());
                tokio::spawn(async move { gate.request(&scope, ask).await })
            };
            let approval = loop {
                if let Some(found) = store.pending_for_thread(&scope.thread_id).unwrap().pop() {
                    break found;
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            };
            gate.decide_with_persistence(&approval.id, true, remember, persistence, None, "person")
                .unwrap();
            assert_eq!(waiting.await.unwrap(), expected);
        }
    }
}
