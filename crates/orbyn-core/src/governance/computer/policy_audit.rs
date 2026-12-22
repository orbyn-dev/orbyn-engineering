//! Audit recording helpers for the Computer Use policy gate and gateway.

use orbyn_contracts::{ActionKind, PolicyEffect};
use serde_json::{Value, json};

use crate::error::Result;
use crate::store::{AuditRecord, Store};

use super::policy::{GateDecision, caller_identity};
use super::redact::{redact_args, redact_target};
use super::{Caller, ResolvedAction};

pub(super) struct ActAudit<'a> {
    pub actor: &'a str,
    pub thread_id: &'a str,
    pub run_id: Option<&'a str>,
    pub target: &'a str,
    pub action: &'a str,
    pub kind: ActionKind,
    pub decision: &'a GateDecision,
    pub redacted_args: &'a Value,
}

pub(super) fn record_act_audit(store: &Store, audit: &ActAudit<'_>) -> Result<()> {
    store.append_audit(&AuditRecord {
        actor: audit.actor.to_owned(),
        action: "computer.act".into(),
        target: audit.target.to_owned(),
        decision: Some(PolicyEffect::Allow),
        source: "gateway".into(),
        thread_id: Some(audit.thread_id.to_owned()),
        run_id: audit.run_id.map(str::to_owned),
        detail: json!({
            "action": audit.action,
            "kind": audit.kind,
            "app_id": audit.decision.app_id,
            "app_consent": audit.decision.app_consent,
            "args": audit.redacted_args,
        }),
    })?;
    Ok(())
}

pub(super) fn record_result_audit(
    store: &Store,
    actor: &str,
    thread_id: &str,
    run_id: Option<&str>,
    target: &str,
    outcome: &Result<Value>,
) -> Result<()> {
    store.append_audit(&AuditRecord {
        actor: actor.to_owned(),
        action: "computer.result".into(),
        target: target.to_owned(),
        decision: None,
        source: "gateway".into(),
        thread_id: Some(thread_id.to_owned()),
        run_id: run_id.map(str::to_owned),
        detail: json!({
            "ok": outcome.is_ok(),
            "error": outcome.as_ref().err().map(ToString::to_string),
        }),
    })?;
    Ok(())
}

pub(super) fn record_gate_deny_audit(
    store: &Store,
    caller: &Caller<'_>,
    action: &orbyn_contracts::ComputerAction,
    resolved: &ResolvedAction,
    app_id: Option<&str>,
    app_consent: Option<&str>,
    reason: &str,
) -> Result<()> {
    let (actor, thread_id, run_id) = caller_identity(caller);
    let redacted_args = redact_args(&action.action, &action.args);
    let redacted_target = redact_target(&action.action, &resolved.target);
    let mut detail = json!({
        "action": action.action,
        "kind": resolved.kind,
        "app_id": app_id,
        "reason": reason,
        "args": redacted_args,
    });
    if let Some(consent) = app_consent {
        detail["app_consent"] = json!(consent);
    }
    store.append_audit(&AuditRecord {
        actor,
        action: "computer.act".into(),
        target: redacted_target,
        decision: Some(PolicyEffect::Deny),
        source: "gateway".into(),
        thread_id,
        run_id,
        detail,
    })?;
    Ok(())
}
