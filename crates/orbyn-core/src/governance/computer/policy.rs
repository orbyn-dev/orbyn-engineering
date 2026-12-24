//! Computer Use 4-layer policy gate and sensitive-input redaction.

use orbyn_contracts::{ActionKind, AppConsentDecision, ComputerAction, ComputerMode, PolicyEffect};
use serde_json::{Value, json};

use crate::error::{CoreError, Result};
use crate::governance::approvals::ActionAsk;
use crate::governance::policy as rule_policy;
use crate::store::{AuditRecord, Store};

pub(super) use super::policy_audit::{
    ActAudit, record_act_audit, record_gate_deny_audit, record_result_audit,
};
use super::redact::{TEXT_ENTRY_ACTIONS, is_text_entry_action};
pub use super::redact::{redact_args, redact_target};
pub use super::risk::{ActionRiskTier, classify_computer_action};
use super::{Caller, ResolvedAction, ResolvedTarget};

const GUIDE_ONLY_ACTIONS: &[&str] = &[
    "desktop.list-apps",
    "desktop.list-windows",
    "desktop.list-displays",
    "desktop.snapshot",
    "desktop.screenshot",
    "desktop.status",
    "desktop.observe-window",
    "desktop.find",
    "desktop.wait",
    "overlay.annotate",
    "overlay.draw",
    "overlay.clear",
    "overlay.stop",
    "browser.text",
    "browser.screenshot",
];

const APP_TARGET_ACTIONS: &[&str] = &[
    "desktop.launch",
    "desktop.close-app",
    "desktop.list-windows",
    "desktop.observe-window",
    "desktop.screenshot",
    "desktop.find",
    "desktop.focus-window",
    "desktop.activate-window",
    "desktop.ax-action",
    "desktop.pointer",
    "desktop.key",
    "desktop.paste",
    "desktop.resize-window",
    "desktop.move-window",
    "desktop.minimize",
    "desktop.maximize",
    "desktop.restore",
];

/// Which phase of the Computer Use gateway is evaluating policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GatePhase {
    /// Before `ApprovalGate::request`: in `Controlled` mode for `Caller::Run`, an app without a
    /// consent grant returns `app_consent: Some("ask")` so `ComputerConsentCard` can be shown.
    PreApproval,
    /// After approval (or for `Caller::Direct`): in `Controlled` mode, mutating actions require
    /// an explicit `AlwaysAllow` or `AllowOnce` grant.
    PostApproval,
}

/// Outcome of the Computer Use gate prior to approval/execution.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GateDecision {
    pub app_id: Option<String>,
    pub app_consent: Option<&'static str>,
    pub consume_allow_once: Option<String>,
}

/// Returns `true` only for read-only and click-through overlay actions allowed in Guide-only mode.
pub fn is_guide_only_action(action: &str) -> bool {
    GUIDE_ONLY_ACTIONS.contains(&action)
}

fn target_matches_window_id(args: &Value, target: &str) -> bool {
    match args.get("window_id") {
        Some(Value::String(s)) => s.trim() == target,
        Some(Value::Number(n)) => n.to_string() == target,
        _ => false,
    }
}

fn primary_app_target(action: &ComputerAction) -> Option<String> {
    if !APP_TARGET_ACTIONS.contains(&action.action.as_str()) {
        return None;
    }
    let target = action.target.trim();
    if !target.is_empty() && target_matches_window_id(&action.args, target) {
        return None;
    }
    if !target.is_empty() {
        return Some(target.to_owned());
    }
    if is_text_entry_action(&action.action, Some(&action.args)) {
        return None;
    }
    string_args(&action.args)
        .into_iter()
        .map(|s| s.trim().to_owned())
        .find(|s| !s.is_empty())
}

pub(super) fn string_args(args: &Value) -> Vec<String> {
    let items = match args {
        Value::Array(items) => Some(items),
        Value::Object(map) => map.get("argv").and_then(Value::as_array),
        _ => None,
    };
    items
        .into_iter()
        .flatten()
        .filter_map(|item| match item {
            Value::String(text) => Some(text.clone()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        })
        .collect()
}

fn metadata_app_id(action: &ComputerAction) -> Option<String> {
    for key in ["app_id", "bundle_or_aumid", "app"] {
        if let Some(id) = action
            .args
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(id.to_owned());
        }
    }
    None
}

/// Extracts an app identifier with target-first priority from app-targeting actions or metadata.
pub fn extract_app_id(action: &ComputerAction) -> Option<String> {
    primary_app_target(action).or_else(|| metadata_app_id(action))
}

/// Extracts an app identifier and rejects mismatches between primary target and metadata.
pub fn checked_app_id(action: &ComputerAction) -> Result<Option<String>> {
    let target = primary_app_target(action);
    let metadata = metadata_app_id(action);
    match (target, metadata) {
        (Some(target), Some(meta)) => {
            if !target.eq_ignore_ascii_case(&meta) {
                return Err(CoreError::Invalid(
                    "Action target does not match metadata app_id.".into(),
                ));
            }
            Ok(Some(target))
        }
        (Some(target), None) => Ok(Some(target)),
        (None, Some(meta)) => Ok(Some(meta)),
        (None, None) => Ok(None),
    }
}

pub(super) fn caller_identity(caller: &Caller<'_>) -> (String, Option<String>, Option<String>) {
    match caller {
        Caller::Run(scope) => (
            format!("engine:{}", scope.engine),
            Some(scope.thread_id.clone()),
            Some(scope.run_id.clone()),
        ),
        Caller::Direct { thread_id, actor } => {
            ((*actor).to_owned(), Some((*thread_id).to_owned()), None)
        }
    }
}

pub(super) fn build_ask(
    action: &ComputerAction,
    resolved: &ResolvedAction,
    redacted_target: &str,
    redacted_args: &Value,
    resolved_target: Option<&ResolvedTarget>,
    app_id: Option<&str>,
    risk_tier: &ActionRiskTier,
) -> ActionAsk {
    let mut detail = json!({
        "action": action.action,
        "target": redacted_target,
        "args": redacted_args,
        "risk_tier": risk_tier.as_str(),
    });
    if let Some(obj) = detail.as_object_mut() {
        if let Some(reason) = risk_tier.reason() {
            obj.insert("risk_reason".into(), json!(reason));
        }
        if let Some(id) = app_id.or_else(|| resolved_target.map(|rt| rt.app_id.as_str())) {
            obj.insert("app_id".into(), json!(id));
        }
        if let Some(rt) = resolved_target {
            if let Some(ref bundle) = rt.bundle_id {
                obj.insert("bundle_or_aumid".into(), json!(bundle));
            }
            if let Some(ref name) = rt.app_name {
                obj.insert("display_name".into(), json!(name));
            }
        }
    }
    ActionAsk {
        kind: resolved.kind,
        target: redacted_target.to_owned(),
        summary: redact_target(&action.action, &resolved.summary),
        detail,
        paths: Vec::new(),
    }
}

/// Classifies action risk, hard-blocks `Forbidden` targets, redacts payloads, and builds [`ActionAsk`].
pub(super) fn prepare_action_ask(
    store: &Store,
    caller: &Caller<'_>,
    action: &ComputerAction,
    resolved: &ResolvedAction,
    resolved_target: Option<&ResolvedTarget>,
    app_id: Option<&str>,
    target_label_hint: Option<&str>,
) -> Result<(ActionRiskTier, String, Value, ActionAsk)> {
    let risk_tier = if resolved.kind == ActionKind::Computer {
        classify_computer_action(action, resolved_target, target_label_hint)
    } else {
        ActionRiskTier::Safe
    };
    if let ActionRiskTier::Forbidden { reason } = &risk_tier {
        record_gate_deny_audit(
            store,
            caller,
            action,
            resolved,
            app_id,
            None,
            "protected_target_blocked",
        )?;
        return Err(CoreError::PolicyDenied(reason.clone()));
    }
    let redacted_target = redact_target(&action.action, &resolved.target);
    let redacted_args = redact_args(&action.action, &action.args);
    let ask = build_ask(
        action,
        resolved,
        &redacted_target,
        &redacted_args,
        resolved_target,
        app_id,
        &risk_tier,
    );
    Ok((risk_tier, redacted_target, redacted_args, ask))
}

pub(super) fn check_direct(
    store: &Store,
    thread_id: &str,
    actor: &str,
    ask: &ActionAsk,
) -> Result<()> {
    let rules = store.list_rules()?;
    let decision = rule_policy::evaluate(&rules, ask.kind, &ask.target, "direct");
    let allowed = decision.effect == PolicyEffect::Allow;
    store.append_audit(&AuditRecord {
        actor: actor.to_owned(),
        action: if allowed {
            "action.allow".into()
        } else {
            "action.deny".into()
        },
        target: ask.target.clone(),
        decision: Some(if allowed {
            PolicyEffect::Allow
        } else {
            PolicyEffect::Deny
        }),
        source: decision.source,
        thread_id: Some(thread_id.to_owned()),
        run_id: None,
        detail: json!({ "reason": decision.reason, "kind": ask.kind }),
    })?;
    if allowed {
        Ok(())
    } else {
        Err(CoreError::PolicyDenied(
            "This action needs an allow rule, or a run that can ask for approval.".into(),
        ))
    }
}

pub(super) fn has_protected_target(
    action: &ComputerAction,
    resolved: &ResolvedAction,
    app_id: Option<&str>,
) -> bool {
    if app_id.is_some_and(Store::is_protected_computer_target)
        || Store::is_protected_computer_target(&action.target)
        || Store::is_protected_computer_target(&resolved.target)
    {
        return true;
    }
    let string_args = string_args(&action.args);
    let args_blocked = if TEXT_ENTRY_ACTIONS.contains(&action.action.as_str()) {
        string_args
            .iter()
            .any(|arg| Store::is_protected_computer_app(arg))
            || (action.target.trim().is_empty()
                && string_args
                    .first()
                    .is_some_and(|arg| Store::is_protected_computer_target(arg)))
    } else {
        string_args
            .iter()
            .any(|arg| Store::is_protected_computer_target(arg))
    };
    if args_blocked {
        return true;
    }
    let direct_arg_blocked = [
        "app_id",
        "bundle_or_aumid",
        "target",
        "from_target",
        "to_target",
        "selector",
        "window_id",
    ]
    .iter()
    .any(|key| {
        action
            .args
            .get(*key)
            .and_then(Value::as_str)
            .is_some_and(Store::is_protected_computer_target)
    });
    if direct_arg_blocked {
        return true;
    }
    action
        .args
        .get("steps")
        .and_then(Value::as_array)
        .is_some_and(|steps| {
            steps.iter().any(|step| {
                step.get("target")
                    .and_then(Value::as_str)
                    .is_some_and(Store::is_protected_computer_target)
            })
        })
}

fn is_pid_ref(value: &str) -> bool {
    value.trim().split_once(':').is_some_and(|(prefix, rest)| {
        prefix.eq_ignore_ascii_case("pid") && rest.trim().parse::<u32>().is_ok()
    })
}

pub(super) fn is_protected_resolved_target(rt: &ResolvedTarget) -> bool {
    Store::is_protected_computer_target(&rt.app_id)
        || rt
            .bundle_id
            .as_deref()
            .is_some_and(Store::is_protected_computer_target)
        || rt
            .app_name
            .as_deref()
            .is_some_and(Store::is_protected_computer_target)
        || rt
            .window_title
            .as_deref()
            .is_some_and(Store::is_protected_computer_target)
}

pub(super) fn explicit_caller_app_id(action: &ComputerAction) -> Result<Option<String>> {
    let has_window_id = action
        .args
        .get("window_id")
        .is_some_and(|v| !v.is_null() && v.as_str() != Some(""))
        || action.target.trim().parse::<u64>().is_ok();
    let target = if APP_TARGET_ACTIONS.contains(&action.action.as_str()) {
        let trimmed = action.target.trim();
        if !trimmed.is_empty()
            && !target_matches_window_id(&action.args, trimmed)
            && trimmed.parse::<u64>().is_err()
            && !is_pid_ref(trimmed)
        {
            Some(trimmed.to_owned())
        } else {
            None
        }
    } else {
        None
    };
    let meta = metadata_app_id(action).filter(|id| has_window_id || !is_pid_ref(id));
    match (target, meta) {
        (Some(t), Some(m)) => {
            if !t.eq_ignore_ascii_case(&m) {
                return Err(CoreError::Invalid(
                    "Action target does not match metadata app_id.".into(),
                ));
            }
            Ok(Some(t))
        }
        (Some(t), None) => Ok(Some(t)),
        (None, Some(m)) => Ok(Some(m)),
        (None, None) => Ok(None),
    }
}

pub(super) fn resolved_target_matches(rt: &ResolvedTarget, caller_app_id: &str) -> bool {
    rt.app_id.eq_ignore_ascii_case(caller_app_id)
        || rt
            .bundle_id
            .as_deref()
            .is_some_and(|b| b.eq_ignore_ascii_case(caller_app_id))
        || rt
            .app_name
            .as_deref()
            .is_some_and(|n| n.eq_ignore_ascii_case(caller_app_id))
}

/// Checks Layer 1 capability enablement and mode before resolving targets or waking helper IPC.
pub(super) fn check_action_gate_enabled(
    store: &Store,
    kind: ActionKind,
    action: &str,
) -> Result<Option<ComputerMode>> {
    let denied = |msg: &str| Err(CoreError::PolicyDenied(msg.into()));
    match kind {
        ActionKind::Computer => {
            let cfg = store.computer_use_config()?;
            if !cfg.enabled || cfg.mode == ComputerMode::Off {
                return denied("Computer Use (Beta) is turned off.");
            }
            if cfg.mode == ComputerMode::GuideOnly && !is_guide_only_action(action) {
                return denied(
                    "Computer Use is in Guide-only mode; only read and overlay actions are allowed.",
                );
            }
            Ok(Some(cfg.mode))
        }
        ActionKind::Browser if !store.get_plugin_state("browser")?.is_none_or(|s| s.enabled) => {
            denied("Browser & Page Checks plugin is disabled.")
        }
        _ => Ok(None),
    }
}

/// Enforces the 4-layer Computer Use / Browser gate before any approval prompt or backend effect.
pub fn check_computer_gate(
    store: &Store,
    caller: &Caller<'_>,
    action: &ComputerAction,
    resolved: &ResolvedAction,
    resolved_target: Option<&ResolvedTarget>,
) -> Result<GateDecision> {
    check_computer_gate_phase(
        store,
        caller,
        action,
        resolved,
        resolved_target,
        GatePhase::PostApproval,
    )
}

/// Phase-aware Computer Use / Browser gate.
///
/// In `GatePhase::PreApproval` for `Caller::Run`, an app with no consent grant yet in `Controlled`
/// mode returns `app_consent: Some("ask")` so the approval gate can present `ComputerConsentCard`
/// instead of hard-denying up front. Protected apps, explicit `Deny` grants, and window mismatches
/// remain hard-denied in both phases.
pub fn check_computer_gate_phase(
    store: &Store,
    caller: &Caller<'_>,
    action: &ComputerAction,
    resolved: &ResolvedAction,
    resolved_target: Option<&ResolvedTarget>,
    phase: GatePhase,
) -> Result<GateDecision> {
    match resolved.kind {
        ActionKind::Computer => {
            let mode = check_action_gate_enabled(store, ActionKind::Computer, &action.action)?
                .unwrap_or(ComputerMode::Off);
            let deny = |id: Option<&str>, consent: Option<&str>, reason: &str, msg: String| {
                record_gate_deny_audit(store, caller, action, resolved, id, consent, reason)?;
                Err(CoreError::PolicyDenied(msg))
            };
            const PROTECTED_MSG: &str = "Computer Use is blocked on protected password, keychain, and authentication targets.";
            let app_id = if let Some(rt) = resolved_target {
                if is_protected_resolved_target(rt)
                    || has_protected_target(action, resolved, Some(&rt.app_id))
                {
                    return deny(
                        Some(&rt.app_id),
                        None,
                        "protected_target_blocked",
                        PROTECTED_MSG.into(),
                    );
                }
                if let Some(caller_app_id) = explicit_caller_app_id(action)?
                    && !resolved_target_matches(rt, &caller_app_id)
                {
                    return deny(
                        Some(&rt.app_id),
                        None,
                        "window_app_mismatch",
                        "Target window does not belong to the requested app.".into(),
                    );
                }
                Some(rt.app_id.clone())
            } else {
                let app_id = checked_app_id(action)?;
                if has_protected_target(action, resolved, app_id.as_deref()) {
                    return deny(
                        app_id.as_deref(),
                        None,
                        "protected_target_blocked",
                        PROTECTED_MSG.into(),
                    );
                }
                app_id
            };
            if let ActionRiskTier::Forbidden { reason } =
                classify_computer_action(action, resolved_target, None)
            {
                return deny(app_id.as_deref(), None, "protected_target_blocked", reason);
            }
            if mode == ComputerMode::Controlled {
                let mutating = !is_guide_only_action(&action.action);
                let Some(ref id) = app_id else {
                    if mutating {
                        return deny(
                            None,
                            None,
                            "app_id_required",
                            "Mutating Computer Use actions require an app_id for per-app consent."
                                .into(),
                        );
                    }
                    return Ok(GateDecision::default());
                };
                return match store.find_computer_app_grant(id)? {
                    Some(grant) if grant.decision == AppConsentDecision::Deny => deny(
                        Some(&grant.app_id),
                        Some("deny"),
                        "app_consent_denied",
                        format!("Computer Use is denied for {}.", grant.display_name),
                    ),
                    Some(grant) if grant.decision == AppConsentDecision::AllowOnce => {
                        Ok(GateDecision {
                            app_id: Some(grant.app_id.clone()),
                            app_consent: Some("allow_once"),
                            consume_allow_once: Some(grant.app_id),
                        })
                    }
                    Some(grant) => Ok(GateDecision {
                        app_id: Some(grant.app_id),
                        app_consent: Some("always_allow"),
                        consume_allow_once: None,
                    }),
                    None => {
                        let must_have_grant = phase == GatePhase::PostApproval
                            || matches!(caller, Caller::Direct { .. });
                        if mutating && must_have_grant {
                            return deny(
                                Some(id),
                                None,
                                "app_consent_missing",
                                format!(
                                    "Computer Use requires an explicit per-app consent grant for {id}."
                                ),
                            );
                        }
                        Ok(GateDecision {
                            app_id: Some(id.clone()),
                            app_consent: Some("ask"),
                            consume_allow_once: None,
                        })
                    }
                };
            }
            Ok(GateDecision {
                app_id,
                app_consent: None,
                consume_allow_once: None,
            })
        }
        ActionKind::Browser => {
            check_action_gate_enabled(store, ActionKind::Browser, &action.action)?;
            Ok(GateDecision::default())
        }
        _ => Ok(GateDecision::default()),
    }
}
