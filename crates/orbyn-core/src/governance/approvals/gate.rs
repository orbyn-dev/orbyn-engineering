use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use orbyn_contracts::{ActionKind, ApprovalState, PolicyEffect};
use serde_json::json;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::error::Result;
use crate::governance::policy;
use crate::governance::protected_files::{is_protected, names_protected};
use crate::store::{AuditRecord, NewApproval, Store};
use crate::util::new_id;

impl ApprovalGate {
    pub fn new(store: Arc<Store>, timeout: Duration) -> Self {
        Self {
            store,
            review: std::sync::OnceLock::new(),
            lease: std::sync::OnceLock::new(),
            on_pending: Mutex::new(None),
            waiters: Mutex::new(HashMap::new()),
            waiting_runs: Mutex::new(HashMap::new()),
            feedback: Mutex::new(HashMap::new()),
            persistence_hints: Mutex::new(HashMap::new()),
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
        self.request_with_wait(scope, ask, None, |_| {}).await
    }

    /// Like [`request`](Self::request), allowing an active per-app Computer Use consent grant
    /// to accept only the default `Ask` (never bypassing protected files, review, or explicit rules).
    pub async fn request_with_app_grant(
        &self,
        scope: &RunScope,
        ask: ActionAsk,
        app_grant_allows: bool,
    ) -> Verdict {
        match self
            .request_inner(scope, ask, None, &|_| {}, app_grant_allows)
            .await
        {
            Ok(verdict) => verdict,
            Err(error) => {
                tracing::warn!(%error, run_id = %scope.run_id, "approval path failed; denying");
                Verdict::Deny("Orbyn could not reach its approval service.".to_owned())
            }
        }
    }

    /// Like [`request`](Self::request), invoking `on_wait(true)` only when a durable
    /// pending approval row is actually created for a person, and `on_wait(false)`
    /// immediately once that wait ends (resolved, timed out, expired, or dropped).
    /// Immediately allowed or denied requests never invoke `on_wait`.
    pub async fn request_with_wait<F>(
        &self,
        scope: &RunScope,
        ask: ActionAsk,
        cancel: Option<&CancellationToken>,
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
        match self
            .request_inner(scope, ask, cancel, &on_wait, false)
            .await
        {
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
        cancel: Option<&CancellationToken>,
        on_wait: &F,
        app_grant_allows: bool,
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
            && (mode_accepts(scope.mode, ask.kind)
                || (app_grant_allows && ask.kind == ActionKind::Computer))
        {
            decision.effect = PolicyEffect::Allow;
            let via_grant = app_grant_allows
                && ask.kind == ActionKind::Computer
                && !mode_accepts(scope.mode, ask.kind);
            decision.source = if via_grant {
                "app_consent"
            } else {
                "permission_mode"
            }
            .into();
            decision.reason = if via_grant {
                "Accepted by per-app Computer Use consent"
            } else {
                "Accepted by the thread's permission mode"
            }
            .into();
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
        let mut detail = ask.detail;
        crate::source_control::scm::forge_enforcement::enrich_scm_approval_detail(
            &self.store,
            scope,
            &after_wait,
            &mut detail,
        )
        .await;
        self.store.create_approval(NewApproval {
            id: id.clone(),
            run_id: scope.run_id.clone(),
            engine: scope.engine.clone(),
            kind: ask.kind,
            target: ask.target,
            summary: ask.summary,
            detail,
            decision,
            via: current_via(),
        })?;
        if let Some(listener) = self
            .on_pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
        {
            listener(&id, scope, &after_wait);
        }
        on_wait(true);
        let _wait_notify = WaitNotifyGuard { on_wait };
        let outcome = match cancel {
            Some(cancel) => tokio::select! {
                biased;
                result = tokio::time::timeout(self.timeout, receiver) => Some(result),
                () = cancel.cancelled() => None,
            },
            None => Some(tokio::time::timeout(self.timeout, receiver).await),
        };
        pending.settled = true;
        drop(_wait_notify);
        let state = match outcome {
            Some(Ok(Ok(state))) => state,
            // Timeout, or a waiter dropped by shutdown: the store decides what stands.
            Some(_) => {
                self.lock().remove(&id);
                self.take_persistence(&id);
                self.store.expire_approval(&id, "system:timeout")?.state
            }
            // The engine withdrew its request: no person's decision is owed.
            None => {
                self.lock().remove(&id);
                self.take_persistence(&id);
                self.store.expire_approval(&id, "system:engine")?.state
            }
        };
        let verdict = match state {
            // The lease was asked before the wait, and a lease past its `expires_at` stops blocking another
            // member, so an allow can outlive the lease that justified it: the same lease is asked again and
            // its refusal wins. This narrows the window to the gap between this answer and the write the engine
            // makes itself, which reaches no Orbyn route and so cannot be fenced from here.
            ApprovalState::Allowed => {
                let allow_verdict = match self.take_persistence(&id) {
                    Some(
                        persistence @ (ApprovalPersistence::Session
                        | ApprovalPersistence::Permanent),
                    ) => Verdict::AllowWith(persistence),
                    None | Some(ApprovalPersistence::Once) => Verdict::Allow,
                };
                match self.lease.get() {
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
                        _ => allow_verdict,
                    },
                    None => allow_verdict,
                }
            }
            ApprovalState::Denied => {
                self.take_persistence(&id);
                Verdict::Deny(
                    self.take_feedback(&id)
                        .unwrap_or_else(|| "Denied in Orbyn.".to_owned()),
                )
            }
            _ => {
                self.take_persistence(&id);
                Verdict::Deny("The approval expired without a decision.".to_owned())
            }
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
        self.decide_with_persistence(id, allow, remember, None, feedback, actor)
    }

    /// As `decide_with`, carrying an explicit persistence scope when `allow` is true.
    pub fn decide_with_persistence(
        &self,
        id: &str,
        allow: bool,
        remember: bool,
        persistence: Option<ApprovalPersistence>,
        feedback: Option<String>,
        actor: &str,
    ) -> Result<Approval> {
        let approval = self.store.decide_approval(id, allow, remember, actor)?;
        if allow {
            let hint = match persistence {
                Some(p) => p,
                None if remember => ApprovalPersistence::Permanent,
                None => ApprovalPersistence::Once,
            };
            self.keep_persistence(id, hint);
        }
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

    /// Takes one of this run's waiting slots, or `None` past the cap. The guard
    /// gives it back when the request ends, however it ends.
    pub(super) fn waiting_slot(&self, run: &str) -> Option<WaitingGuard<'_>> {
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

    pub(super) fn lock(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<String, oneshot::Sender<ApprovalState>>> {
        self.waiters
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}
