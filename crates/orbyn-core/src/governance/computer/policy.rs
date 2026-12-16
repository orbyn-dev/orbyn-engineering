//! Computer Use 4-layer policy gate and sensitive-input redaction.

use std::sync::OnceLock;

use orbyn_contracts::{ActionKind, AppConsentDecision, ComputerAction, ComputerMode, PolicyEffect};
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::error::{CoreError, Result};
use crate::governance::approvals::ActionAsk;
use crate::governance::policy as rule_policy;
use crate::store::{AuditRecord, Store};

use super::{Caller, ResolvedAction};

const REDACTED: &str = "[REDACTED]";

const GUIDE_ONLY_ACTIONS: &[&str] = &[
    "desktop.list-apps",
    "desktop.list-windows",
    "desktop.list-displays",
    "desktop.snapshot",
    "desktop.screenshot",
    "desktop.status",
    "desktop.observe-window",
    "overlay.annotate",
    "overlay.clear",
    "browser.text",
    "browser.screenshot",
];

const APP_TARGET_ACTIONS: &[&str] = &[
    "desktop.launch",
    "desktop.close-app",
    "desktop.observe-window",
    "desktop.focus-window",
    "desktop.resize-window",
    "desktop.move-window",
    "desktop.minimize",
    "desktop.maximize",
    "desktop.restore",
];

const TEXT_ENTRY_ACTIONS: &[&str] = &[
    "desktop.type",
    "desktop.set-value",
    "desktop.clipboard-set",
    "desktop.paste",
];

const SENSITIVE_KEY_FRAGMENTS: &[&str] = &[
    "password",
    "passwd",
    "passcode",
    "pwd",
    "secret",
    "token",
    "api_key",
    "apikey",
    "passphrase",
    "pin",
    "otp",
    "credential",
    "auth",
    "authorization",
    "bearer",
    "ssn",
    "cvv",
    "private_key",
    "cookie",
];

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

fn primary_app_target(action: &ComputerAction) -> Option<String> {
    if !APP_TARGET_ACTIONS.contains(&action.action.as_str()) {
        return None;
    }
    let target = action.target.trim();
    if action.action == "desktop.observe-window"
        && !target.is_empty()
        && action
            .args
            .get("window_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            == Some(target)
    {
        return None;
    }
    if !target.is_empty() {
        return Some(target.to_owned());
    }
    super::string_args(&action.args)
        .into_iter()
        .map(|s| s.trim().to_owned())
        .find(|s| !s.is_empty())
}

fn metadata_app_id(action: &ComputerAction) -> Option<String> {
    for key in ["app_id", "bundle_or_aumid"] {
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

fn is_sensitive_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    SENSITIVE_KEY_FRAGMENTS
        .iter()
        .any(|frag| lower.contains(frag))
}

fn kv_secret_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"(?i)\b([A-Za-z0-9_-]*(?:password|passwd|passcode|pwd|secret|token|api_?key|passphrase|pin|otp|credential|private_?key|cookie))(\s*[:=]\s*)("[^"]*"|'[^']*'|[^\s&,;]+)"#,
        )
        .expect("valid key=value redaction regex")
    })
}

fn redact_string_value(text: &str) -> String {
    let scrubbed = crate::redaction::redact(text);
    kv_secret_regex()
        .replace_all(&scrubbed, |caps: &regex::Captures<'_>| {
            format!("{}{}{REDACTED}", &caps[1], &caps[2])
        })
        .into_owned()
}

/// Redacts text-entry payloads, sensitive key=value fragments, and built-in secret patterns from a target string.
pub fn redact_target(action: &str, target: &str) -> String {
    if TEXT_ENTRY_ACTIONS.contains(&action) {
        if let Some((cmd, _)) = target.split_once(' ')
            && !cmd.is_empty()
        {
            return format!("{} {REDACTED}", redact_string_value(cmd));
        }
        return REDACTED.to_owned();
    }
    redact_string_value(target)
}

fn redact_value(value: &Value, is_text_entry: bool) -> Value {
    match value {
        Value::String(s) => {
            if is_text_entry {
                Value::String(REDACTED.to_owned())
            } else {
                Value::String(redact_string_value(s))
            }
        }
        Value::Number(_) | Value::Bool(_) if is_text_entry => Value::String(REDACTED.to_owned()),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| redact_value(item, is_text_entry))
                .collect(),
        ),
        Value::Object(map) => {
            let mut out = Map::with_capacity(map.len());
            for (k, v) in map {
                let text_field = is_text_entry
                    && (k.eq_ignore_ascii_case("text") || k.eq_ignore_ascii_case("value"));
                let text_args = is_text_entry
                    && (k.eq_ignore_ascii_case("argv") || k.eq_ignore_ascii_case("args"));
                if text_field || is_sensitive_key(k) {
                    out.insert(k.clone(), Value::String(REDACTED.to_owned()));
                } else {
                    out.insert(k.clone(), redact_value(v, text_args));
                }
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

/// Redacts text-entry payloads, sensitive keys, and secret patterns from action arguments.
pub fn redact_args(action: &str, args: &Value) -> Value {
    let is_text_entry = TEXT_ENTRY_ACTIONS.contains(&action);
    redact_value(args, is_text_entry)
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
) -> ActionAsk {
    ActionAsk {
        kind: resolved.kind,
        target: redacted_target.to_owned(),
        summary: redact_target(&action.action, &resolved.summary),
        detail: json!({
            "action": action.action,
            "target": redacted_target,
            "args": redacted_args,
        }),
        paths: Vec::new(),
    }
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

fn has_protected_target(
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
    let string_args = super::string_args(&action.args);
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
    [
        "app_id",
        "bundle_or_aumid",
        "target",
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
    })
}

fn record_gate_deny_audit(
    store: &Store,
    caller: &Caller<'_>,
    action: &ComputerAction,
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

/// Enforces the 4-layer Computer Use / Browser gate before any approval prompt or backend effect.
pub fn check_computer_gate(
    store: &Store,
    caller: &Caller<'_>,
    action: &ComputerAction,
    resolved: &ResolvedAction,
) -> Result<GateDecision> {
    match resolved.kind {
        ActionKind::Computer => {
            let cfg = store.computer_use_config()?;
            if !cfg.enabled || cfg.mode == ComputerMode::Off {
                return Err(CoreError::PolicyDenied(
                    "Computer Use (Beta) is turned off.".into(),
                ));
            }
            if cfg.mode == ComputerMode::GuideOnly && !is_guide_only_action(&action.action) {
                return Err(CoreError::PolicyDenied(
                    "Computer Use is in Guide-only mode; only read and overlay actions are allowed."
                        .into(),
                ));
            }
            let app_id = checked_app_id(action)?;
            if has_protected_target(action, resolved, app_id.as_deref()) {
                record_gate_deny_audit(
                    store,
                    caller,
                    action,
                    resolved,
                    app_id.as_deref(),
                    None,
                    "protected_target_blocked",
                )?;
                return Err(CoreError::PolicyDenied(
                    "Computer Use is blocked on protected password, keychain, and authentication targets."
                        .into(),
                ));
            }
            if cfg.mode == ComputerMode::Controlled {
                let mutating = !is_guide_only_action(&action.action);
                let Some(ref id) = app_id else {
                    if mutating {
                        record_gate_deny_audit(
                            store,
                            caller,
                            action,
                            resolved,
                            None,
                            None,
                            "app_id_required",
                        )?;
                        return Err(CoreError::PolicyDenied(
                            "Mutating Computer Use actions require an app_id for per-app consent."
                                .into(),
                        ));
                    }
                    return Ok(GateDecision::default());
                };
                return match store.find_computer_app_grant(id)? {
                    Some(grant) if grant.decision == AppConsentDecision::Deny => {
                        record_gate_deny_audit(
                            store,
                            caller,
                            action,
                            resolved,
                            Some(&grant.app_id),
                            Some("deny"),
                            "app_consent_denied",
                        )?;
                        Err(CoreError::PolicyDenied(format!(
                            "Computer Use is denied for {}.",
                            grant.display_name
                        )))
                    }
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
                        if mutating {
                            record_gate_deny_audit(
                                store,
                                caller,
                                action,
                                resolved,
                                Some(id),
                                None,
                                "app_consent_missing",
                            )?;
                            return Err(CoreError::PolicyDenied(format!(
                                "Computer Use requires an explicit per-app consent grant for {id}."
                            )));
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
            let enabled = store
                .get_plugin_state("browser")?
                .is_none_or(|state| state.enabled);
            if !enabled {
                return Err(CoreError::PolicyDenied(
                    "Browser & Page Checks plugin is disabled.".into(),
                ));
            }
            Ok(GateDecision::default())
        }
        _ => Ok(GateDecision::default()),
    }
}
