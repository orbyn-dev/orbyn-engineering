//! The device half of the gate: a request always reaches a person unless a
//! thread grant or the existing Autopilot lead path answers it.

use std::sync::{Arc, Weak};

use serde_json::{Value, json};
use tokio::sync::oneshot;

use super::*;
use crate::error::{CoreError, Result};
use crate::store::NewApproval;
use crate::util::new_id;

impl ApprovalGate {
    /// Asks a person whether this agent may drive the device. Policy rules and the
    /// thread's permission mode are never read, so Auto and Full Access still ask.
    /// A thread grant for this exact device answers without a person, and the
    /// existing Autopilot path is the only other answerer.
    pub async fn request_device(&self, scope: &RunScope, ask: DeviceAsk) -> Verdict {
        self.request_device_with(scope, ask, None).await
    }

    /// As [`Self::request_device`] with what the live list says about the device.
    pub async fn request_device_with(
        &self,
        scope: &RunScope,
        ask: DeviceAsk,
        facts: Option<&DeviceFacts>,
    ) -> Verdict {
        match self.device_verdict(scope, &ask, facts).await {
            Ok(verdict) => verdict,
            Err(error) => {
                tracing::warn!(%error, run_id = %scope.run_id, "device approval path failed; denying");
                Verdict::Deny("Orbyn could not reach its approval service.".to_owned())
            }
        }
    }

    async fn device_verdict(
        &self,
        scope: &RunScope,
        ask: &DeviceAsk,
        facts: Option<&DeviceFacts>,
    ) -> Result<Verdict> {
        if self
            .store
            .device_grant(&scope.thread_id, &ask.device_id)?
            .is_some()
        {
            return Ok(Verdict::Allow);
        }
        match self.device_review(scope, ask, facts).await {
            Review::Approved => {
                self.create_decided_device(scope, ask, facts, DeviceDecision::Thread, "lead")?;
                Ok(Verdict::Allow)
            }
            Review::Deny(words) => {
                self.create_decided_device(scope, ask, facts, DeviceDecision::Deny, "lead")?;
                Ok(Verdict::Deny(words))
            }
            Review::Pass | Review::Person => self.ask_device_person(scope, ask, facts).await,
        }
    }

    /// Opens a device request for a shim. An existing grant or the lead path
    /// answers at once; otherwise the row is pending for a person.
    pub async fn open_device_request(
        self: &Arc<Self>,
        scope: &RunScope,
        ask: &DeviceAsk,
        facts: Option<&DeviceFacts>,
        granted: bool,
    ) -> Result<DeviceOpened> {
        if granted
            || self
                .store
                .device_grant(&scope.thread_id, &ask.device_id)?
                .is_some()
        {
            let id =
                self.create_decided_device(scope, ask, facts, DeviceDecision::Reuse, "grant")?;
            return Ok(DeviceOpened {
                id,
                status: AgentDeviceStatus::Thread,
            });
        }
        match self.device_review(scope, ask, facts).await {
            Review::Approved => {
                let id =
                    self.create_decided_device(scope, ask, facts, DeviceDecision::Thread, "lead")?;
                Ok(DeviceOpened {
                    id,
                    status: AgentDeviceStatus::Thread,
                })
            }
            Review::Deny(_) => {
                let id =
                    self.create_decided_device(scope, ask, facts, DeviceDecision::Deny, "lead")?;
                Ok(DeviceOpened {
                    id,
                    status: AgentDeviceStatus::Denied,
                })
            }
            Review::Pass | Review::Person => Ok(DeviceOpened {
                id: self.open_pending_device(scope, ask, facts)?,
                status: AgentDeviceStatus::Waiting,
            }),
        }
    }

    /// The Autopilot check for a device action, or `Pass` when none is bound.
    async fn device_review(
        &self,
        scope: &RunScope,
        ask: &DeviceAsk,
        facts: Option<&DeviceFacts>,
    ) -> Review {
        let Some(review) = self.review.get() else {
            return Review::Pass;
        };
        review.review(scope, &device_action_ask(ask, facts)).await
    }

    /// Creates the request row and records the lead's answer in the same call.
    /// The grant facts ride on the row, so the store can compare them later.
    fn create_decided_device(
        &self,
        scope: &RunScope,
        ask: &DeviceAsk,
        facts: Option<&DeviceFacts>,
        decision: DeviceDecision,
        actor: &str,
    ) -> Result<String> {
        let id = new_id();
        self.store
            .create_approval(new_device_approval(&id, scope, ask, facts))?;
        self.decide_device(&id, decision, None, actor)?;
        Ok(id)
    }

    /// Creates a pending request and keeps it alive until a decision or timeout,
    /// so a shim that only polls the store still expires.
    fn open_pending_device(
        self: &Arc<Self>,
        scope: &RunScope,
        ask: &DeviceAsk,
        facts: Option<&DeviceFacts>,
    ) -> Result<String> {
        let Some(waiting) = self.waiting_slot_owned(&scope.run_id) else {
            return Err(CoreError::Refused {
                status: 429,
                code: "too_many_approvals",
                message: "Too many approvals are waiting for this run. Decide them or stop the run first."
                    .into(),
                detail: Value::Null,
            });
        };
        // The waiter must exist before the row does, or a fast decision is lost.
        let id = new_id();
        let (sender, receiver) = oneshot::channel();
        self.lock().insert(id.clone(), sender);
        if let Err(error) = self
            .store
            .create_approval(new_device_approval(&id, scope, ask, facts))
        {
            self.lock().remove(&id);
            return Err(error);
        }
        let gate = Arc::downgrade(self);
        let timeout = self.timeout;
        let waiting_id = id.clone();
        tokio::spawn(async move {
            let _waiting = waiting;
            if tokio::time::timeout(timeout, receiver).await.is_err()
                && let Some(gate) = gate.upgrade()
            {
                gate.lock().remove(&waiting_id);
                if let Err(error) = gate.store.expire_approval(&waiting_id, "system:timeout") {
                    tracing::debug!(%error, "device request had nothing to expire");
                }
            }
        });
        Ok(id)
    }

    async fn ask_device_person(
        &self,
        scope: &RunScope,
        ask: &DeviceAsk,
        facts: Option<&DeviceFacts>,
    ) -> Result<Verdict> {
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
        self.store
            .create_approval(new_device_approval(&id, scope, ask, facts))?;
        let outcome = tokio::time::timeout(self.timeout, receiver).await;
        pending.settled = true;
        let state = match outcome {
            Ok(Ok(state)) => state,
            // Timeout, or a waiter dropped by shutdown: the store decides what stands.
            _ => {
                self.lock().remove(&id);
                self.store.expire_approval(&id, "system:timeout")?.state
            }
        };
        Ok(match state {
            ApprovalState::Allowed => Verdict::Allow,
            ApprovalState::Denied => Verdict::Deny(
                self.take_feedback(&id)
                    .unwrap_or_else(|| "Denied in Orbyn.".to_owned()),
            ),
            _ => Verdict::Deny("The approval expired without a decision.".to_owned()),
        })
    }

    /// The words a person gave when denying a device request, once. A shim route
    /// answers from the stored state, so it reads them here instead of a waiter.
    pub fn take_device_reply(&self, id: &str) -> Option<String> {
        self.take_feedback(id)
    }

    fn waiting_slot_owned(self: &Arc<Self>, run: &str) -> Option<WaitingGuardOwned> {
        let mut waiting = self
            .waiting_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let count = waiting.entry(run.to_owned()).or_insert(0);
        if *count >= MAX_WAITING_APPROVALS {
            return None;
        }
        *count += 1;
        Some(WaitingGuardOwned {
            gate: Arc::downgrade(self),
            run: run.to_owned(),
        })
    }
}

/// The row every device request starts from. The device and agent are all a
/// person needs to answer; the live facts let the store refuse a reused id.
fn new_device_approval(
    id: &str,
    scope: &RunScope,
    ask: &DeviceAsk,
    facts: Option<&DeviceFacts>,
) -> NewApproval {
    let mut detail = json!({ "device": ask.device_id, "agent": ask.agent });
    if let Some(facts) = facts {
        detail["platform"] = json!(facts.platform);
        detail["name"] = json!(facts.name);
    }
    NewApproval {
        id: id.to_owned(),
        run_id: scope.run_id.clone(),
        engine: scope.engine.clone(),
        kind: ActionKind::Device,
        target: ask.device_id.clone(),
        summary: format!("Use device {}", ask.device_id),
        detail,
        decision: PolicyDecision {
            effect: PolicyEffect::Ask,
            rule_id: None,
            source: "device".into(),
            reason: "A device request always asks a person".into(),
        },
        via: current_via(),
    }
}

/// The action the Autopilot check sees. It carries no token, path or reply.
fn device_action_ask(ask: &DeviceAsk, facts: Option<&DeviceFacts>) -> ActionAsk {
    let mut detail = json!({ "device": ask.device_id, "agent": ask.agent });
    if let Some(facts) = facts {
        detail["platform"] = json!(facts.platform);
        detail["name"] = json!(facts.name);
    }
    ActionAsk {
        kind: ActionKind::Device,
        target: ask.device_id.clone(),
        summary: format!("Use device {}", ask.device_id),
        detail,
        paths: Vec::new(),
    }
}

/// [`WaitingGuard`] for a request whose waiter runs on its own task.
struct WaitingGuardOwned {
    gate: Weak<ApprovalGate>,
    run: String,
}

impl Drop for WaitingGuardOwned {
    fn drop(&mut self) {
        let Some(gate) = self.gate.upgrade() else {
            return;
        };
        let mut waiting = gate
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
