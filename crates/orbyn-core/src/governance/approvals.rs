//! The single gate every engine action passes: policy first, then a person.
//! Any failure on this path is a denial.

#[path = "approvals_device.rs"]
mod device;

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use orbyn_contracts::{
    ActionKind, AgentDeviceStatus, Approval, ApprovalState, ApprovalVia, PermissionMode,
    PolicyDecision, PolicyEffect,
};
use serde_json::{Value, json};
use tokio::sync::oneshot;

use crate::error::Result;
use crate::governance::policy;
use crate::governance::protected_files::{is_protected, names_protected};
use crate::store::{AuditRecord, NewApproval, Store};
use crate::util::new_id;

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

/// Where a run may write.
#[derive(Clone, Debug)]
pub struct WriteScope {
    pub checkout: PathBuf,
    /// Where this engine resolves a relative path: the library for Claude, which
    /// runs there, and the checkout for an engine whose turn runs in it.
    pub engine_cwd: PathBuf,
    /// Inside `checkout` but still off limits: a library thread's `repo/`.
    pub excluded: Vec<PathBuf>,
    /// The core's data folder, when this scope belongs to a live core. Its
    /// protected account files are never writable, even through a checkout
    /// that is a parent of the folder. `None` only in tests.
    pub data_dir: Option<PathBuf>,
}

impl WriteScope {
    /// `path` as this engine means it, so a person reads the real target and a
    /// relative path can never be taken for one in the checkout.
    pub fn absolute(&self, path: &str) -> String {
        self.engine_cwd.join(path).to_string_lossy().into_owned()
    }

    /// Where `path` really lands, links followed.
    pub(crate) fn resolved(&self, path: &str) -> Option<PathBuf> {
        resolve_existing(&self.engine_cwd.join(path))
    }

    /// True when `path` lands inside the checkout after resolving `..` and any
    /// symlink in the part of the path that exists, and is not one of the data
    /// folder's protected files.
    pub fn permits(&self, path: &str) -> bool {
        if self
            .data_dir
            .as_deref()
            .is_some_and(|data_dir| is_protected(data_dir, &self.engine_cwd.join(path)))
        {
            return false;
        }
        let Some(resolved) = self.resolved(path) else {
            return false;
        };
        let inside = crate::util::canonicalize(&self.checkout)
            .is_ok_and(|checkout| resolved.starts_with(checkout));
        inside
            && !self.excluded.iter().any(|excluded| {
                crate::util::canonicalize(excluded).is_ok_and(|e| resolved.starts_with(e))
            })
    }
}

/// Removes `.` and `..`, then canonicalizes the deepest existing ancestor.
pub(crate) fn resolve_existing(path: &Path) -> Option<PathBuf> {
    let mut plain = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                if !plain.pop() {
                    return None;
                }
            }
            Component::CurDir => {}
            other => plain.push(other),
        }
    }
    let mut existing = plain.as_path();
    let mut rest = Vec::new();
    loop {
        if let Ok(real) = crate::util::canonicalize(existing) {
            return Some(
                rest.into_iter()
                    .rev()
                    .fold(real, |path, part| path.join(part)),
            );
        }
        rest.push(existing.file_name()?.to_owned());
        existing = existing.parent()?;
    }
}

/// Identifies the run an action belongs to.
#[derive(Clone, Debug)]
pub struct RunScope {
    pub run_id: String,
    pub thread_id: String,
    /// The thread's project, for callers that resolve a per-project setting.
    pub project_id: String,
    pub engine: String,
    /// The engine an instance is a setup of, which is what a rule names.
    pub family: String,
    /// `None` only for callers with no file access at all.
    pub write_scope: Option<WriteScope>,
    pub mode: PermissionMode,
}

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

impl ApprovalGate {
    pub fn new(store: Arc<Store>, timeout: Duration) -> Self {
        Self {
            store,
            review: std::sync::OnceLock::new(),
            lease: std::sync::OnceLock::new(),
            waiters: Mutex::new(HashMap::new()),
            waiting_runs: Mutex::new(HashMap::new()),
            feedback: Mutex::new(HashMap::new()),
            timeout,
        }
    }

    /// Installs Autopilot's check. It can be set once.
    pub fn bind_review(&self, review: Arc<dyn ActionReview>) {
        let _ = self.review.set(review);
    }

    /// Installs the Crew lease check. It can be set once. It is not tied to the Preview flag that
    /// gates Autopilot's binding: a worker's lease holds whether or not that check was wired.
    pub fn bind_lease(&self, lease: Arc<dyn ActionLease>) {
        let _ = self.lease.set(lease);
    }

    /// Decides an action, waiting for a person when policy says ask. The audit
    /// row for the outcome is committed before this returns, so it always
    /// precedes the effect. The future can be dropped safely: an abandoned
    /// approval expires rather than staying pending.
    pub async fn request(&self, scope: &RunScope, ask: ActionAsk) -> Verdict {
        self.request_with_wait(scope, ask, |_| {}).await
    }

    /// Like [`request`](Self::request), invoking `on_wait(true)` only when a durable
    /// pending approval row is actually created for a person, and `on_wait(false)`
    /// immediately once that wait ends (resolved, timed out, expired, or dropped).
    /// Immediately allowed or denied requests never invoke `on_wait`.
    pub async fn request_with_wait<F>(
        &self,
        scope: &RunScope,
        ask: ActionAsk,
        on_wait: F,
    ) -> Verdict
    where
        F: Fn(bool) + Send + Sync,
    {
        let writes = match (ask.kind, ask.paths.is_empty()) {
            (ActionKind::FileChange, false) => ask.paths.clone(),
            (ActionKind::FileChange, true) => vec![ask.target.clone()],
            _ => Vec::new(),
        };
        match self.request_inner(scope, ask, &on_wait).await {
            Ok(verdict) => {
                // The last moment before the write, so the old bytes are still there.
                if verdict.is_allowed() {
                    crate::conversation::file_changes::record(&self.store, scope, &writes, false);
                }
                verdict
            }
            Err(error) => {
                tracing::warn!(%error, run_id = %scope.run_id, "approval path failed; denying");
                Verdict::Deny("Orbyn could not reach its approval service.".to_owned())
            }
        }
    }

    /// A write outside the selected checkout is denied before policy, so no rule
    /// and no person can widen a run's reach. A write with no usable path fails closed.
    fn outside_scope(&self, scope: &RunScope, ask: &ActionAsk) -> Result<Option<Verdict>> {
        let (ActionKind::FileChange, Some(write_scope)) = (ask.kind, &scope.write_scope) else {
            return Ok(None);
        };
        let single = [ask.target.clone()];
        let paths = if ask.paths.is_empty() {
            &single[..]
        } else {
            &ask.paths[..]
        };
        let Some(refused) = paths.iter().find(|path| !write_scope.permits(path)) else {
            return Ok(None);
        };
        // A protected file belongs to the protected-files check that follows this
        // one, which writes its own audit source and message.
        if write_scope
            .data_dir
            .as_deref()
            .is_some_and(|data_dir| is_protected(data_dir, &write_scope.engine_cwd.join(refused)))
        {
            return Ok(Some(self.deny_protected(scope, &ask.target, ask.kind)?));
        }
        self.store.append_audit(&AuditRecord {
            actor: format!("engine:{}", scope.engine),
            action: "action.deny".into(),
            target: refused.clone(),
            decision: Some(PolicyEffect::Deny),
            source: "write_scope".into(),
            thread_id: Some(scope.thread_id.clone()),
            run_id: Some(scope.run_id.clone()),
            detail: json!({ "checkout": write_scope.checkout }),
        })?;
        Ok(Some(Verdict::Deny(format!(
            "This run may write only inside {}.",
            write_scope.checkout.display()
        ))))
    }

    /// Denies a protected action and writes its audit row: the action kind only,
    /// never the text that matched.
    fn deny_protected(&self, scope: &RunScope, target: &str, kind: ActionKind) -> Result<Verdict> {
        self.store.append_audit(&AuditRecord {
            actor: format!("engine:{}", scope.engine),
            action: "action.deny".into(),
            target: target.to_owned(),
            decision: Some(PolicyEffect::Deny),
            source: "protected_files".into(),
            thread_id: Some(scope.thread_id.clone()),
            run_id: Some(scope.run_id.clone()),
            detail: json!({ "kind": kind }),
        })?;
        Ok(Verdict::Deny(
            "Orbyn keeps its account files private.".to_owned(),
        ))
    }

    /// An action whose target, paths, summary or serialized detail names one of
    /// the data folder's protected files is denied after the scope check and
    /// before policy and review, so no rule, permission mode or person can
    /// allow it. The audit row keeps the action kind only, never the text that
    /// matched.
    fn protects_account_files(&self, scope: &RunScope, ask: &ActionAsk) -> Result<Option<Verdict>> {
        let Some(write_scope) = &scope.write_scope else {
            return Ok(None);
        };
        let Some(data_dir) = &write_scope.data_dir else {
            return Ok(None);
        };
        let detail = serde_json::to_string(&ask.detail).unwrap_or_default();
        let named = names_protected(data_dir, &ask.target)
            || names_protected(data_dir, &ask.summary)
            || names_protected(data_dir, &detail)
            || ask.paths.iter().any(|path| names_protected(data_dir, path));
        if !named {
            return Ok(None);
        }
        Ok(Some(self.deny_protected(scope, &ask.target, ask.kind)?))
    }

    async fn request_inner<F>(
        &self,
        scope: &RunScope,
        mut ask: ActionAsk,
        on_wait: &F,
    ) -> Result<Verdict>
    where
        F: Fn(bool) + Send + Sync,
    {
        if let (ActionKind::FileChange, Some(write_scope)) = (ask.kind, &scope.write_scope)
            && Path::new(&ask.target).is_relative()
        {
            let absolute = write_scope.absolute(&ask.target);
            ask.summary = ask.summary.replace(&ask.target, &absolute);
            ask.target = absolute;
        }
        if let Some(denied) = self.outside_scope(scope, &ask)? {
            return Ok(denied);
        }
        if let Some(denied) = self.protects_account_files(scope, &ask)? {
            return Ok(denied);
        }
        // Autopilot's chain answers first when it was bound, so its own ledger and trip wires see the
        // request. When nothing bound it, the lease still holds: the gate asks its own lease check
        // rather than let a Crew worker's write through unchecked.
        let (review, source) = match self.review.get() {
            Some(review) => (review.review(scope, &ask).await, "autopilot"),
            None => match self.lease.get() {
                Some(lease) => (lease.lease(scope, &ask).await, "crew_lease"),
                None => (Review::Pass, "autopilot"),
            },
        };
        if let Review::Deny(words) = review {
            self.store.append_audit(&AuditRecord {
                actor: format!("engine:{}", scope.engine),
                action: "action.deny".into(),
                target: ask.target.clone(),
                decision: Some(PolicyEffect::Deny),
                source: source.into(),
                thread_id: Some(scope.thread_id.clone()),
                run_id: Some(scope.run_id.clone()),
                detail: json!({ "kind": ask.kind }),
            })?;
            return Ok(Verdict::Deny(words));
        }
        // Any provisional reservation made during `ActionReview::review` is released automatically
        // if this request is denied, times out, fails, or is cancelled before returning `Allow`.
        struct ReleaseOnDeny<'a> {
            review: Option<&'a Arc<dyn ActionReview>>,
            scope: &'a RunScope,
            ask: ActionAsk,
            allowed: bool,
        }
        impl Drop for ReleaseOnDeny<'_> {
            fn drop(&mut self) {
                if !self.allowed
                    && let Some(review) = self.review
                {
                    review.note_denied(self.scope, &self.ask);
                }
            }
        }
        let mut release_guard = ReleaseOnDeny {
            review: self.review.get(),
            scope,
            ask: ask.clone(),
            allowed: false,
        };
        let rules = self.store.list_rules()?;
        let mut decision = policy::evaluate(&rules, ask.kind, &ask.target, &scope.family);
        if decision.effect == PolicyEffect::Ask
            && decision.rule_id.is_none()
            && review == Review::Approved
        {
            decision.effect = PolicyEffect::Allow;
            decision.source = "autopilot".into();
            decision.reason = "Approved by Autopilot".into();
        } else if decision.effect == PolicyEffect::Ask
            && decision.rule_id.is_none()
            && review != Review::Person
            && mode_accepts(scope.mode, ask.kind)
        {
            decision.effect = PolicyEffect::Allow;
            decision.source = "permission_mode".into();
            decision.reason = "Accepted by the thread's permission mode".into();
        }
        if decision.effect != PolicyEffect::Ask {
            self.store.append_audit(&AuditRecord {
                actor: format!("engine:{}", scope.engine),
                action: format!("action.{}", policy_verb(decision.effect)),
                target: ask.target.clone(),
                decision: Some(decision.effect),
                source: decision.source.clone(),
                thread_id: Some(scope.thread_id.clone()),
                run_id: Some(scope.run_id.clone()),
                detail: json!({
                    "kind": ask.kind,
                    "rule_id": decision.rule_id,
                    "reason": decision.reason,
                }),
            })?;
            return Ok(match decision.effect {
                PolicyEffect::Allow => {
                    release_guard.allowed = true;
                    Verdict::Allow
                }
                _ => Verdict::Deny(format!("Blocked by policy: {}", decision.reason)),
            });
        }

        // A run cannot heap approvals without bound: past the cap the engine gets a plain denial and the gate (and
        // the store's pending list) stays bounded. The guard counts this run's waiting approvals.
        let Some(_waiting) = self.waiting_slot(&scope.run_id) else {
            return Ok(Verdict::Deny(
                "Too many approvals are waiting for this run. Decide them or stop the run first."
                    .to_owned(),
            ));
        };
        // The waiter must exist before the row does, or a fast decision is lost.
        let id = new_id();
        let (sender, receiver) = oneshot::channel();
        self.lock().insert(id.clone(), sender);
        let mut pending = PendingGuard {
            gate: self,
            id: id.clone(),
            settled: false,
        };
        // The person's wait can be long, so the ask is kept for the lease to be asked again once they answer.
        let after_wait = ask.clone();
        self.store.create_approval(NewApproval {
            id: id.clone(),
            run_id: scope.run_id.clone(),
            engine: scope.engine.clone(),
            kind: ask.kind,
            target: ask.target,
            summary: ask.summary,
            detail: ask.detail,
            decision,
            via: current_via(),
        })?;
        on_wait(true);
        let _wait_notify = WaitNotifyGuard { on_wait };
        let outcome = tokio::time::timeout(self.timeout, receiver).await;
        pending.settled = true;
        drop(_wait_notify);
        let state = match outcome {
            Ok(Ok(state)) => state,
            // Timeout, or a waiter dropped by shutdown: the store decides what stands.
            _ => {
                self.lock().remove(&id);
                self.store.expire_approval(&id, "system:timeout")?.state
            }
        };
        let verdict = match state {
            // The lease was asked before the wait, and a lease past its `expires_at` stops blocking another
            // member, so an allow can outlive the lease that justified it: the same lease is asked again and
            // its refusal wins. This narrows the window to the gap between this answer and the write the engine
            // makes itself, which reaches no Orbyn route and so cannot be fenced from here.
            ApprovalState::Allowed => match self.lease.get() {
                Some(lease) => match lease.lease(scope, &after_wait).await {
                    Review::Deny(words) => {
                        // This refusal is this request's outcome, so it is recorded like the one asked before the
                        // wait; the person's approval stays its own decision in the approval row.
                        self.store.append_audit(&AuditRecord {
                            actor: format!("engine:{}", scope.engine),
                            action: "action.deny".into(),
                            target: after_wait.target.clone(),
                            decision: Some(PolicyEffect::Deny),
                            source: "crew_lease".into(),
                            thread_id: Some(scope.thread_id.clone()),
                            run_id: Some(scope.run_id.clone()),
                            detail: json!({ "kind": after_wait.kind }),
                        })?;
                        Verdict::Deny(words)
                    }
                    _ => Verdict::Allow,
                },
                None => Verdict::Allow,
            },
            ApprovalState::Denied => Verdict::Deny(
                self.take_feedback(&id)
                    .unwrap_or_else(|| "Denied in Orbyn.".to_owned()),
            ),
            _ => Verdict::Deny("The approval expired without a decision.".to_owned()),
        };
        if verdict.is_allowed() {
            release_guard.allowed = true;
        }
        Ok(verdict)
    }

    /// Records a decision and wakes the waiter. The durable state changes first.
    pub fn decide(&self, id: &str, allow: bool, remember: bool, actor: &str) -> Result<Approval> {
        self.decide_with(id, allow, remember, None, actor)
    }

    /// As `decide`, with words for the engine when this is a denial.
    pub fn decide_with(
        &self,
        id: &str,
        allow: bool,
        remember: bool,
        feedback: Option<String>,
        actor: &str,
    ) -> Result<Approval> {
        let approval = self.store.decide_approval(id, allow, remember, actor)?;
        self.keep_feedback(id, allow, feedback);
        self.wake(&approval.id, approval.state);
        Ok(approval)
    }

    /// Records a person's answer to a device request. `Once` allows only this
    /// request; `Thread` also stores the grant in the same transaction; `Deny`
    /// keeps the words for the agent. `remember` is never used here, because it
    /// writes a global policy rule and a device grant is thread-scoped.
    pub fn decide_device(
        &self,
        id: &str,
        decision: DeviceDecision,
        reply: Option<String>,
        actor: &str,
    ) -> Result<Approval> {
        let (allow, thread, reuse) = match decision {
            DeviceDecision::Once => (true, false, false),
            DeviceDecision::Thread => (true, true, false),
            DeviceDecision::Reuse => (true, true, true),
            DeviceDecision::Deny => (false, false, false),
        };
        // The words go in before the denial commits, so a poll that sees the denied
        // row can already read them. A refused decision puts back what was there.
        let previous = self.swap_feedback(id, allow, reply);
        let approval = match self
            .store
            .decide_device_approval(id, allow, thread, reuse, actor)
        {
            Ok(approval) => approval,
            Err(error) => {
                if let Some(previous) = previous {
                    self.restore_feedback(id, previous);
                }
                return Err(error);
            }
        };
        self.wake(&approval.id, approval.state);
        Ok(approval)
    }

    /// Stores a denial's words and returns what was stored before, or `None` when
    /// there were no words to store.
    fn swap_feedback(
        &self,
        id: &str,
        allow: bool,
        feedback: Option<String>,
    ) -> Option<Option<String>> {
        let words = feedback.filter(|words| !allow && !words.trim().is_empty())?;
        Some(
            self.feedback
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(id.to_owned(), words),
        )
    }

    fn restore_feedback(&self, id: &str, previous: Option<String>) {
        let mut kept = self
            .feedback
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match previous {
            Some(words) => {
                kept.insert(id.to_owned(), words);
            }
            None => {
                kept.remove(id);
            }
        }
    }

    fn keep_feedback(&self, id: &str, allow: bool, feedback: Option<String>) {
        if let Some(words) = feedback.filter(|words| !allow && !words.trim().is_empty()) {
            self.feedback
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(id.to_owned(), words);
        }
    }

    /// Expires every open approval of a run so a blocked engine hears a denial.
    pub fn expire_run(&self, thread_id: &str, run_id: &str, actor: &str) -> Result<()> {
        for approval in self.store.pending_for_thread(thread_id)? {
            if approval.run_id == run_id {
                let standing = self.store.expire_approval(&approval.id, actor)?;
                self.wake(&standing.id, standing.state);
            }
        }
        Ok(())
    }

    /// Wakes the waiters of approvals that `finish_run` expired.
    pub fn settle(&self, approvals: &[Approval]) {
        for approval in approvals {
            self.wake(&approval.id, approval.state);
        }
    }

    /// Takes one of this run's waiting slots, or `None` past the cap. The guard
    /// gives it back when the request ends, however it ends.
    fn waiting_slot(&self, run: &str) -> Option<WaitingGuard<'_>> {
        let mut waiting = self
            .waiting_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let count = waiting.entry(run.to_owned()).or_insert(0);
        if *count >= MAX_WAITING_APPROVALS {
            return None;
        }
        *count += 1;
        Some(WaitingGuard {
            gate: self,
            run: run.to_owned(),
        })
    }

    fn take_feedback(&self, id: &str) -> Option<String> {
        self.feedback
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(id)
    }

    fn wake(&self, id: &str, state: ApprovalState) {
        if let Some(sender) = self.lock().remove(id) {
            let _ = sender.send(state);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, oneshot::Sender<ApprovalState>>> {
        self.waiters
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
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
#[path = "approvals_device_tests.rs"]
mod device_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Admission, NewThread};
    use crate::testing::TempDir;
    use orbyn_contracts::{CreatePolicyRule, RunState};

    pub(super) struct Fixture {
        pub(super) store: Arc<Store>,
        pub(super) scope: RunScope,
        _dir: TempDir,
    }

    pub(super) fn fixture() -> Fixture {
        let dir = TempDir::new();
        let store = Arc::new(Store::open(&dir.path().join("db"), "e").unwrap());
        let project = store
            .add_project(crate::store::NewProject {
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
        Fixture {
            _dir: dir,
            store,
            scope: RunScope {
                run_id: run.id,
                thread_id: thread.id,
                project_id: thread.project_id,
                engine: "fake".into(),
                family: "fake".into(),
                write_scope: None,
                mode: PermissionMode::Supervised,
            },
        }
    }

    fn ask() -> ActionAsk {
        ActionAsk {
            kind: ActionKind::Command,
            target: "ls".into(),
            summary: "ls".into(),
            detail: Value::Null,
            paths: Vec::new(),
        }
    }

    fn rule(store: &Store, effect: PolicyEffect) {
        store
            .add_rule(
                &CreatePolicyRule {
                    effect,
                    kind: ActionKind::Command,
                    pattern: "*".into(),
                    engine: None,
                    note: None,
                },
                "t",
            )
            .unwrap();
    }

    /// The data folder's parent as the checkout, as a project added there would be.
    fn scope_over(data_dir: &Path) -> WriteScope {
        let parent = data_dir.parent().unwrap().to_path_buf();
        WriteScope {
            checkout: parent.clone(),
            engine_cwd: parent,
            excluded: Vec::new(),
            data_dir: Some(data_dir.to_path_buf()),
        }
    }

    pub(super) async fn next_pending(store: &Store, thread: &str) -> Approval {
        loop {
            if let Some(approval) = store.pending_for_thread(thread).unwrap().pop() {
                return approval;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }

    #[test]
    fn modes_widen_only_what_they_name() {
        use ActionKind::{Browser, Command, Computer, Device, FileChange, Network};
        use PermissionMode::{Auto, AutoEdits, FullAccess, Supervised};
        assert!(!mode_accepts(Supervised, FileChange));
        assert!(mode_accepts(AutoEdits, FileChange));
        assert!(!mode_accepts(AutoEdits, Command));
        assert!(mode_accepts(Auto, Command));
        assert!(!mode_accepts(Auto, Network));
        assert!(mode_accepts(FullAccess, Network));
        for kind in [Computer, Browser, Device] {
            assert!(!mode_accepts(FullAccess, kind), "{kind:?}");
            assert!(!mode_accepts(Auto, kind), "{kind:?}");
        }
    }

    #[tokio::test]
    async fn full_access_still_loses_to_a_deny_rule_and_to_the_write_scope() {
        let mut f = fixture();
        f.scope.mode = PermissionMode::FullAccess;
        let dir = TempDir::new();
        std::fs::create_dir_all(dir.path().join("checkout")).unwrap();
        f.scope.write_scope = Some(WriteScope {
            checkout: dir.path().join("checkout"),
            engine_cwd: dir.path().to_path_buf(),
            excluded: Vec::new(),
            data_dir: None,
        });
        let gate = ApprovalGate::new(f.store.clone(), Duration::from_secs(1));
        assert!(gate.request(&f.scope, ask()).await.is_allowed());
        let outside = ActionAsk {
            kind: ActionKind::FileChange,
            target: "../elsewhere".into(),
            summary: "w".into(),
            detail: Value::Null,
            paths: Vec::new(),
        };
        assert!(!gate.request(&f.scope, outside).await.is_allowed());
        rule(&f.store, PolicyEffect::Deny);
        assert!(!gate.request(&f.scope, ask()).await.is_allowed());
    }

    #[test]
    fn a_checkout_above_the_data_folder_cannot_touch_its_protected_files() {
        let dir = TempDir::new();
        let data = dir.path().join("data");
        std::fs::create_dir_all(data.join("workspace/repo/p")).unwrap();
        let scope = scope_over(&data);
        for name in [
            "account-keys-default.store",
            "account-snapshot-default.sealed",
            "service.json",
        ] {
            assert!(!scope.permits(&data.join(name).to_string_lossy()), "{name}");
        }
        assert!(scope.permits(&data.join("workspace/repo/p/file.txt").to_string_lossy()));
        assert!(
            scope.permits(
                &data
                    .join("workspace/repo/p/account-keys-x.store")
                    .to_string_lossy()
            )
        );
    }

    #[tokio::test]
    async fn a_file_change_to_a_protected_file_is_denied_before_an_allow_rule() {
        let mut f = fixture();
        let dir = TempDir::new();
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        f.scope.write_scope = Some(scope_over(&data));
        f.scope.mode = PermissionMode::FullAccess;
        f.store
            .add_rule(
                &CreatePolicyRule {
                    effect: PolicyEffect::Allow,
                    kind: ActionKind::FileChange,
                    pattern: "*".into(),
                    engine: None,
                    note: None,
                },
                "t",
            )
            .unwrap();
        let gate = ApprovalGate::new(f.store.clone(), Duration::from_secs(1));
        let target = data.join("account-keys-default.store");
        let target = target.to_string_lossy().into_owned();
        let verdict = gate
            .request(
                &f.scope,
                ActionAsk {
                    kind: ActionKind::FileChange,
                    target: target.clone(),
                    summary: "write the key store".into(),
                    detail: Value::Null,
                    paths: Vec::new(),
                },
            )
            .await;
        assert_eq!(
            verdict,
            Verdict::Deny("Orbyn keeps its account files private.".into())
        );
        let audit = f.store.list_audit(Some(&f.scope.thread_id), 10).unwrap();
        assert!(!audit.iter().any(|row| row.source == "write_scope"));
        assert_eq!(
            audit
                .iter()
                .filter(|row| row.source == "protected_files")
                .count(),
            1
        );
        let row = audit
            .iter()
            .find(|row| row.source == "protected_files")
            .expect("the protected-files audit row");
        assert_eq!(row.action, "action.deny");
        assert_eq!(row.decision, Some(PolicyEffect::Deny));
        assert_eq!(row.target, target);
        assert_eq!(row.detail, json!({ "kind": ActionKind::FileChange }));
        assert!(
            f.store
                .pending_for_thread(&f.scope.thread_id)
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn an_action_detail_that_names_a_protected_file_is_denied_without_keeping_it() {
        let mut f = fixture();
        let dir = TempDir::new();
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        f.scope.write_scope = Some(scope_over(&data));
        f.scope.mode = PermissionMode::FullAccess;
        f.store
            .add_rule(
                &CreatePolicyRule {
                    effect: PolicyEffect::Allow,
                    kind: ActionKind::Command,
                    pattern: "*".into(),
                    engine: None,
                    note: None,
                },
                "t",
            )
            .unwrap();
        let gate = ApprovalGate::new(f.store.clone(), Duration::from_secs(1));
        let path = data.join("account-keys-default.store");
        let path_text = path.to_string_lossy().into_owned();
        let verdict = gate
            .request(
                &f.scope,
                ActionAsk {
                    kind: ActionKind::Command,
                    target: "cat".into(),
                    summary: "read a file".into(),
                    detail: json!({ "command": format!("cat {path_text}") }),
                    paths: Vec::new(),
                },
            )
            .await;
        assert_eq!(
            verdict,
            Verdict::Deny("Orbyn keeps its account files private.".into())
        );
        let audit = f.store.list_audit(Some(&f.scope.thread_id), 10).unwrap();
        assert_eq!(
            audit
                .iter()
                .filter(|row| row.source == "protected_files")
                .count(),
            1
        );
        let row = audit
            .iter()
            .find(|row| row.source == "protected_files")
            .expect("the protected-files audit row");
        assert_eq!(row.target, "cat");
        assert_eq!(row.detail, json!({ "kind": ActionKind::Command }));
        assert!(!row.detail.to_string().contains(&path_text));
    }

    #[tokio::test]
    async fn an_ordinary_action_is_not_affected_by_the_protected_files_check() {
        let mut f = fixture();
        let dir = TempDir::new();
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        f.scope.write_scope = Some(scope_over(&data));
        f.scope.mode = PermissionMode::FullAccess;
        rule(&f.store, PolicyEffect::Allow);
        let gate = ApprovalGate::new(f.store.clone(), Duration::from_secs(1));
        assert_eq!(gate.request(&f.scope, ask()).await, Verdict::Allow);
    }

    #[test]
    fn write_scope_resolves_traversal_and_symlinks() {
        let dir = TempDir::new();
        let checkout = crate::util::canonicalize(dir.path())
            .unwrap()
            .join("repo/app");
        std::fs::create_dir_all(checkout.join("src")).unwrap();
        let root = checkout.parent().unwrap().parent().unwrap().to_path_buf();
        let scope = WriteScope {
            checkout: checkout.clone(),
            engine_cwd: root.clone(),
            excluded: Vec::new(),
            data_dir: None,
        };
        assert!(scope.permits(checkout.join("src/new.rs").to_str().unwrap()));
        assert!(scope.permits("repo/app/deep/new/file.rs"));
        assert!(!scope.permits("AGENTS.md"));
        assert!(!scope.permits("repo/app/../../skills/x"));
        assert!(!scope.permits(root.join("skills/x").to_str().unwrap()));
        assert!(!scope.permits("/etc/hosts"));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&root, checkout.join("escape")).unwrap();
            assert!(!scope.permits("repo/app/escape/AGENTS.md"));
        }
    }

    #[tokio::test]
    async fn write_outside_the_checkout_is_denied_even_with_an_allow_rule() {
        let mut f = fixture();
        let dir = TempDir::new();
        std::fs::create_dir_all(dir.path().join("checkout")).unwrap();
        f.scope.write_scope = Some(WriteScope {
            checkout: dir.path().join("checkout"),
            engine_cwd: dir.path().to_path_buf(),
            excluded: Vec::new(),
            data_dir: None,
        });
        f.store
            .add_rule(
                &CreatePolicyRule {
                    effect: PolicyEffect::Allow,
                    kind: ActionKind::FileChange,
                    pattern: "*".into(),
                    engine: None,
                    note: None,
                },
                "t",
            )
            .unwrap();
        let gate = ApprovalGate::new(f.store.clone(), Duration::from_secs(1));
        let write = |path: &str, paths: Vec<String>| ActionAsk {
            kind: ActionKind::FileChange,
            target: path.to_owned(),
            summary: "w".into(),
            detail: Value::Null,
            paths,
        };
        assert!(
            !gate
                .request(&f.scope, write("skills/x", Vec::new()))
                .await
                .is_allowed()
        );
        let mixed = vec!["checkout/ok".to_owned(), "skills/x".to_owned()];
        assert!(
            !gate
                .request(&f.scope, write("many", mixed))
                .await
                .is_allowed()
        );
        assert!(
            gate.request(&f.scope, write("checkout/ok", Vec::new()))
                .await
                .is_allowed()
        );
        let audit = f.store.list_audit(Some(&f.scope.thread_id), 5).unwrap();
        assert!(audit.iter().any(|row| row.source == "write_scope"));
    }

    #[tokio::test]
    async fn deny_rule_needs_no_person_and_is_audited() {
        let f = fixture();
        rule(&f.store, PolicyEffect::Deny);
        let gate = ApprovalGate::new(f.store.clone(), Duration::from_secs(1));
        assert!(!gate.request(&f.scope, ask()).await.is_allowed());
        let audit = f.store.list_audit(Some(&f.scope.thread_id), 5).unwrap();
        assert_eq!(audit[0].action, "action.deny");
        assert_eq!(audit[0].decision, Some(PolicyEffect::Deny));
    }

    #[tokio::test]
    async fn allow_rule_passes_without_a_person() {
        let f = fixture();
        rule(&f.store, PolicyEffect::Allow);
        let gate = ApprovalGate::new(f.store.clone(), Duration::from_secs(1));
        assert_eq!(gate.request(&f.scope, ask()).await, Verdict::Allow);
        assert!(
            f.store
                .pending_for_thread(&f.scope.thread_id)
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn person_decides_and_waiter_wakes() {
        let f = fixture();
        let gate = Arc::new(ApprovalGate::new(f.store.clone(), Duration::from_secs(5)));
        let waiting = {
            let (gate, scope) = (gate.clone(), f.scope.clone());
            tokio::spawn(async move { gate.request(&scope, ask()).await })
        };
        let approval = next_pending(&f.store, &f.scope.thread_id).await;
        gate.decide(&approval.id, true, false, "person").unwrap();
        assert_eq!(waiting.await.unwrap(), Verdict::Allow);
    }

    #[tokio::test]
    async fn a_run_cannot_heap_up_approvals_past_the_cap() {
        let f = fixture();
        let gate = Arc::new(ApprovalGate::new(f.store.clone(), Duration::from_secs(30)));
        let mut waiting = Vec::new();
        for _ in 0..MAX_WAITING_APPROVALS {
            let (gate, scope) = (gate.clone(), f.scope.clone());
            waiting.push(tokio::spawn(
                async move { gate.request(&scope, ask()).await },
            ));
        }
        for _ in 0..500 {
            if f.store
                .pending_for_thread(&f.scope.thread_id)
                .unwrap()
                .len()
                == MAX_WAITING_APPROVALS
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        assert_eq!(
            f.store
                .pending_for_thread(&f.scope.thread_id)
                .unwrap()
                .len(),
            MAX_WAITING_APPROVALS,
            "the cap is reached"
        );
        let refused = gate.request(&f.scope, ask()).await;
        assert!(
            matches!(&refused, Verdict::Deny(why) if why.contains("Too many approvals")),
            "{refused:?}"
        );
        assert_eq!(
            f.store
                .pending_for_thread(&f.scope.thread_id)
                .unwrap()
                .len(),
            MAX_WAITING_APPROVALS,
            "the refused request writes no row"
        );
        for task in waiting {
            task.abort();
            let _ = task.await;
        }
    }

    #[tokio::test]
    async fn timeout_denies_and_expires() {
        let f = fixture();
        let gate = ApprovalGate::new(f.store.clone(), Duration::from_millis(20));
        assert!(!gate.request(&f.scope, ask()).await.is_allowed());
        let expired = f
            .store
            .list_approvals(Some(ApprovalState::Expired))
            .unwrap();
        assert_eq!(expired.len(), 1);
    }

    #[tokio::test]
    async fn dropped_request_expires_its_approval() {
        let f = fixture();
        let gate = Arc::new(ApprovalGate::new(f.store.clone(), Duration::from_secs(5)));
        let waiting = {
            let (gate, scope) = (gate.clone(), f.scope.clone());
            tokio::spawn(async move { gate.request(&scope, ask()).await })
        };
        let approval = next_pending(&f.store, &f.scope.thread_id).await;
        waiting.abort();
        let _ = waiting.await;
        assert_eq!(
            f.store.approval(&approval.id).unwrap().state,
            ApprovalState::Expired
        );
        assert_eq!(
            f.store.run(&f.scope.run_id).unwrap().state,
            RunState::Running
        );
    }

    #[tokio::test]
    async fn finished_run_denies_immediately() {
        let f = fixture();
        f.store
            .finish_run(&f.scope.run_id, RunState::Completed, None)
            .unwrap();
        let gate = ApprovalGate::new(f.store.clone(), Duration::from_secs(5));
        assert!(!gate.request(&f.scope, ask()).await.is_allowed());
    }

    #[tokio::test]
    async fn run_end_wakes_waiters_with_denial() {
        let f = fixture();
        let gate = Arc::new(ApprovalGate::new(f.store.clone(), Duration::from_secs(5)));
        let waiting = {
            let (gate, scope) = (gate.clone(), f.scope.clone());
            tokio::spawn(async move { gate.request(&scope, ask()).await })
        };
        next_pending(&f.store, &f.scope.thread_id).await;
        let (_, expired) = f
            .store
            .finish_run(&f.scope.run_id, RunState::Failed, Some("exit"))
            .unwrap();
        gate.settle(&expired);
        assert!(!waiting.await.unwrap().is_allowed());
    }

    #[test]
    fn relative_paths_mean_what_the_engine_means_and_symlinks_cannot_escape() {
        let dir = crate::testing::TempDir::new();
        let library = dir.path().join("library");
        let checkout = dir.path().join("work/app");
        std::fs::create_dir_all(&library).unwrap();
        std::fs::create_dir_all(&checkout).unwrap();
        let claude = WriteScope {
            checkout: checkout.clone(),
            engine_cwd: library.clone(),
            excluded: Vec::new(),
            data_dir: None,
        };
        let codex = WriteScope {
            checkout: checkout.clone(),
            engine_cwd: checkout.clone(),
            excluded: Vec::new(),
            data_dir: None,
        };
        assert!(!claude.permits("a.txt"), "that is the library's a.txt");
        assert!(codex.permits("a.txt"));
        assert!(claude.permits(checkout.join("a.txt").to_str().unwrap()));
        assert!(!codex.permits("../other/a.txt"));
        assert!(!codex.permits(library.join("a.txt").to_str().unwrap()));
        assert_eq!(
            claude.absolute("a.txt"),
            library.join("a.txt").to_string_lossy()
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&library, checkout.join("escape")).unwrap();
            assert!(!codex.permits("escape/a.txt"));
            assert!(!claude.permits(checkout.join("escape/a.txt").to_str().unwrap()));
        }
    }

    /// What an approval asked by a script carries, and that it changes nothing about the decision.
    async fn asked_and_allowed(f: &Fixture, via: Option<ApprovalVia>) -> Approval {
        let gate = Arc::new(ApprovalGate::new(f.store.clone(), Duration::from_secs(30)));
        let scope = f.scope.clone();
        let asking = gate.clone();
        let waiting = tokio::spawn(async move {
            match via {
                Some(via) => with_via(via, asking.request(&scope, ask())).await,
                None => asking.request(&scope, ask()).await,
            }
        });
        let id = loop {
            if let Some(found) = f
                .store
                .list_approvals(Some(ApprovalState::Pending))
                .unwrap()
                .pop()
            {
                break found.id;
            }
            tokio::task::yield_now().await;
        };
        let stored = f
            .store
            .list_approvals(Some(ApprovalState::Pending))
            .unwrap()
            .remove(0);
        gate.decide(&id, true, false, "test").unwrap();
        assert_eq!(waiting.await.unwrap(), Verdict::Allow);
        stored
    }

    #[tokio::test]
    async fn an_approval_asked_by_a_script_names_the_run_and_call_and_others_do_not() {
        let f = fixture();
        let via = ApprovalVia {
            code_run: "run_1".into(),
            call: 3,
            script_sha256: "ab".repeat(32),
        };
        let from_script = asked_and_allowed(&f, Some(via.clone())).await;
        assert_eq!(from_script.via, Some(via.clone()));
        let direct = asked_and_allowed(&f, None).await;
        assert_eq!(direct.via, None);
        let stored = f.store.approval(&from_script.id).unwrap();
        assert_eq!(stored.via, Some(via), "it survives a reload");
    }

    #[tokio::test]
    async fn a_rule_and_a_decision_never_read_via() {
        let f = fixture();
        rule(&f.store, PolicyEffect::Deny);
        let gate = ApprovalGate::new(f.store.clone(), Duration::from_secs(30));
        let via = ApprovalVia {
            code_run: "run_1".into(),
            call: 1,
            script_sha256: "00".repeat(32),
        };
        let verdict = with_via(via, gate.request(&f.scope, ask())).await;
        assert!(
            matches!(verdict, Verdict::Deny(_)),
            "a deny rule still denies"
        );
        assert!(
            f.store
                .list_approvals(Some(ApprovalState::Pending))
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn request_with_wait_only_notifies_when_a_human_approval_is_held() {
        let mut f = fixture();
        let gate = Arc::new(ApprovalGate::new(f.store.clone(), Duration::from_secs(5)));
        let transitions = Arc::new(Mutex::new(Vec::<bool>::new()));

        // FullAccess auto-approve must never pulse waiting.
        f.scope.mode = PermissionMode::FullAccess;
        let seen = transitions.clone();
        let verdict = gate
            .request_with_wait(&f.scope, ask(), move |w| seen.lock().unwrap().push(w))
            .await;
        assert_eq!(verdict, Verdict::Allow);
        assert!(transitions.lock().unwrap().is_empty());

        // Policy deny must never pulse waiting.
        f.scope.mode = PermissionMode::Supervised;
        rule(&f.store, PolicyEffect::Deny);
        let seen = transitions.clone();
        let verdict = gate
            .request_with_wait(&f.scope, ask(), move |w| seen.lock().unwrap().push(w))
            .await;
        assert!(matches!(verdict, Verdict::Deny(_)));
        assert!(transitions.lock().unwrap().is_empty());

        // A genuinely held human approval pulses true on queue and false immediately on decide.
        let f2 = fixture();
        let gate2 = Arc::new(ApprovalGate::new(f2.store.clone(), Duration::from_secs(5)));
        let transitions2 = Arc::new(Mutex::new(Vec::<bool>::new()));
        let seen2 = transitions2.clone();
        let gate_task = gate2.clone();
        let scope_task = f2.scope.clone();
        let waiting = tokio::spawn(async move {
            gate_task
                .request_with_wait(&scope_task, ask(), move |w| seen2.lock().unwrap().push(w))
                .await
        });
        let approval = next_pending(&f2.store, &f2.scope.thread_id).await;
        assert_eq!(*transitions2.lock().unwrap(), vec![true]);
        gate2.decide(&approval.id, true, false, "person").unwrap();
        assert_eq!(waiting.await.unwrap(), Verdict::Allow);
        assert_eq!(*transitions2.lock().unwrap(), vec![true, false]);
    }
}
