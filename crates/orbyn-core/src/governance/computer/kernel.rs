//! Computer Use Kernel ReadQuery and pure policy-eval adapter (`ComputerGateway` stays host-owned).
use super::policy::{self as p, GateDecision};
use super::{Caller, ResolvedAction, ResolvedTarget};
use crate::error::{CoreError, Result};
use crate::plugins::kernel::*;
use crate::plugins::{detail_str, policy_effect_wire, redact_history_target};
use crate::redaction::Redactor;
use crate::store::Store;
use orbyn_contracts::*;
use std::sync::Arc;
pub(crate) const STATE_QUERY_KEY: &str = "computer.state.read.v1";
pub(crate) const POLICY_EVAL_ADAPTER_KEY: &str = "computer.policy_eval.adapter.v1";
pub(crate) const COMPUTER_STATE_PLUGIN: KernelPluginDescriptor = KernelPluginDescriptor {
    id: "orbyn.computer.state",
    version: "1.0.0",
    host_api: HOST_API,
    scope: ScopeKind::Device,
    provides: STATE_QUERY_KEY,
    requires: &[],
    client_view: None,
};
pub(crate) const POLICY_EVAL_INTEGRATION: IntegrationDescriptor = IntegrationDescriptor {
    id: "orbyn.computer.policy-eval",
    key: POLICY_EVAL_ADAPTER_KEY,
    domain: "computer",
};
/// Device-scoped read-only reader; private `store` exposes zero write/perform APIs.
pub(crate) struct ComputerStateReader<'a> {
    store: &'a Store,
}
impl<'a> ComputerStateReader<'a> {
    pub(crate) const fn for_device(store: &'a Store) -> Self {
        Self { store }
    }
    fn config(&self) -> Result<ComputerUseConfig> {
        self.store.computer_use_config()
    }
    fn grants(&self) -> Result<Vec<AppConsentGrant>> {
        self.store.list_computer_app_grants()
    }
    fn history_rows(&self, tid: Option<&str>, limit: u32) -> Result<Vec<AuditEvent>> {
        self.store.list_audit_by_action("computer.act", tid, limit)
    }
    fn display_redactor(&self) -> Result<Arc<Redactor>> {
        orbyn_redaction::display_redactor(self.store)
    }
}
impl<'a> ScopedReader<'a> for ComputerStateReader<'a> {
    fn scope(&self) -> RequestScope<'a> {
        RequestScope::device()
    }
}
#[derive(Clone, Debug)]
pub(crate) enum StateReq {
    Config,
    Grants,
    History(Option<String>, u32),
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum StateRes {
    Config(ComputerUseConfig),
    Grants(Vec<AppConsentGrant>),
    History(Vec<ComputerHistoryEntry>),
}
pub(crate) struct ComputerStateReadQuery;
impl ReadQuery for ComputerStateReadQuery {
    const KEY: &'static str = STATE_QUERY_KEY;
    const SCOPE: ScopeKind = ScopeKind::Device;
    type Input = StateReq;
    type Output = StateRes;
    type Reader<'a> = ComputerStateReader<'a>;
}
struct ComputerStateHandler;
impl QueryHandler<ComputerStateReadQuery> for ComputerStateHandler {
    fn read(&self, call: Call<'_, ComputerStateReadQuery>) -> Result<StateRes> {
        if call.cancel.is_cancelled() {
            return Err(CoreError::Internal("computer state read cancelled".into()));
        }
        match call.input {
            StateReq::Config => Ok(StateRes::Config(call.reader.config()?)),
            StateReq::Grants => Ok(StateRes::Grants(call.reader.grants()?)),
            StateReq::History(tid, limit) => {
                let rows = call.reader.history_rows(tid.as_deref(), limit)?;
                let red = call.reader.display_redactor()?;
                let mut out = Vec::with_capacity(rows.len());
                for e in rows {
                    if call.cancel.is_cancelled() {
                        return Err(CoreError::Internal("computer state cancelled".into()));
                    }
                    let d = &e.detail;
                    let dec = detail_str(d, "app_consent")
                        .or_else(|| detail_str(d, "reason"))
                        .or_else(|| e.decision.map(policy_effect_wire))
                        .unwrap_or_else(|| "unknown".to_owned());
                    out.push(ComputerHistoryEntry {
                        id: e.id.to_string(),
                        timestamp: e.ts,
                        actor: e.actor,
                        app_id: detail_str(d, "app_id"),
                        action: detail_str(d, "action").unwrap_or(e.action),
                        target: redact_history_target(&e.target, &red),
                        decision: dec,
                        thread_id: e.thread_id,
                    });
                }
                Ok(StateRes::History(out))
            }
        }
    }
}
pub(crate) fn register_kernel(builder: &mut RegistryBuilder) -> BuildResult<()> {
    builder.register_query::<ComputerStateReadQuery>(COMPUTER_STATE_PLUGIN, |_| {
        Ok(Box::new(ComputerStateHandler) as Box<dyn QueryHandler<ComputerStateReadQuery>>)
    })
}
pub(super) type DenyAudit = (Option<String>, Option<&'static str>, &'static str);
pub(super) type PolicyErr = Box<(KernelError, Option<DenyAudit>)>;
pub(super) struct PolicyEvalInput<'a> {
    pub(super) config: ComputerUseConfig,
    pub(super) app_grant: Option<AppConsentGrant>,
    pub(super) browser_enabled: bool,
    pub(super) action: &'a ComputerAction,
    pub(super) resolved: &'a ResolvedAction,
    pub(super) resolved_target: Option<&'a ResolvedTarget>,
}
fn deny(m: impl Into<String>, a: Option<DenyAudit>) -> PolicyErr {
    Box::new((KernelError::Refused(CoreError::PolicyDenied(m.into())), a))
}
fn ok_gate(id: Option<String>, c: Option<&'static str>, once: Option<String>) -> GateDecision {
    GateDecision {
        app_id: id,
        app_consent: c,
        consume_allow_once: once,
    }
}
/// Strictly pure policy evaluation (zero `&Store`, zero writes); refuses without fallback.
pub(super) fn evaluate_policy_adapter(
    inp: &PolicyEvalInput<'_>,
    cancel: CallCancel<'_>,
) -> std::result::Result<GateDecision, PolicyErr> {
    let plugin = POLICY_EVAL_INTEGRATION.id;
    if cancel.is_timed_out() {
        return Err(Box::new((KernelError::TimedOut { plugin }, None)));
    } else if cancel.is_cancelled() {
        return Err(Box::new((KernelError::Cancelled { plugin }, None)));
    }
    if inp.resolved.kind == ActionKind::Browser && !inp.browser_enabled {
        return Err(deny("Browser & Page Checks plugin is disabled.", None));
    } else if inp.resolved.kind != ActionKind::Computer {
        return Ok(GateDecision::default());
    }
    if !inp.config.enabled || inp.config.mode == ComputerMode::Off {
        return Err(deny("Computer Use (Beta) is turned off.", None));
    }
    let guide_ok = p::is_guide_only_action(&inp.action.action);
    if inp.config.mode == ComputerMode::GuideOnly && !guide_ok {
        let m = "Computer Use is in Guide-only mode; only read and overlay actions are allowed.";
        return Err(deny(m, None));
    }
    let (act, res) = (inp.action, inp.resolved);
    let rf = |e| Box::new((KernelError::Refused(e), None));
    let (app_id, prot) = match inp.resolved_target {
        Some(rt) => {
            let pr = p::is_protected_resolved_target(rt)
                || p::has_protected_target(act, res, Some(&rt.app_id));
            let exp = p::explicit_caller_app_id(act).map_err(rf)?;
            let ok = exp.is_none_or(|i| p::resolved_target_matches(rt, &i));
            if !pr && !ok {
                let a = Some((Some(rt.app_id.clone()), None, "window_app_mismatch"));
                let m = "Target window does not belong to the requested app.";
                return Err(deny(m, a));
            }
            (Some(rt.app_id.clone()), pr)
        }
        None => {
            let id = p::checked_app_id(act).map_err(rf)?;
            (id.clone(), p::has_protected_target(act, res, id.as_deref()))
        }
    };
    if prot {
        let m =
            "Computer Use is blocked on protected password, keychain, and authentication targets.";
        return Err(deny(m, Some((app_id, None, "protected_target_blocked"))));
    }
    if inp.config.mode != ComputerMode::Controlled {
        return Ok(ok_gate(app_id, None, None));
    }
    let Some(id) = app_id else {
        if !guide_ok {
            let m = "Mutating Computer Use actions require an app_id for per-app consent.";
            return Err(deny(m, Some((None, None, "app_id_required"))));
        }
        return Ok(GateDecision::default());
    };
    match &inp.app_grant {
        Some(g) if g.decision == AppConsentDecision::Deny => {
            let m = format!("Computer Use is denied for {}.", g.display_name);
            let a = Some((Some(g.app_id.clone()), Some("deny"), "app_consent_denied"));
            Err(deny(m, a))
        }
        Some(g) => {
            let once = g.decision == AppConsentDecision::AllowOnce;
            let c = Some(if once { "allow_once" } else { "always_allow" });
            let id = g.app_id.clone();
            Ok(ok_gate(Some(id.clone()), c, once.then_some(id)))
        }
        None if !guide_ok => {
            let m = format!("Computer Use requires an explicit per-app consent grant for {id}.");
            Err(deny(m, Some((Some(id), None, "app_consent_missing"))))
        }
        None => Ok(ok_gate(Some(id), Some("ask"), None)),
    }
}
/// Host bridge: pre-reads store inputs, invokes pure adapter, persists deny audit on refusal.
pub(super) fn dispatch_policy_gate(
    store: &Store,
    caller: &Caller<'_>,
    action: &ComputerAction,
    resolved: &ResolvedAction,
    target: Option<&ResolvedTarget>,
    (regs, cancel): (Option<&IntegrationRegistry>, CallCancel<'_>),
) -> Result<GateDecision> {
    if !regs.is_some_and(|r| r.is_active(POLICY_EVAL_ADAPTER_KEY)) {
        return p::check_computer_gate(store, caller, action, resolved, target);
    }
    let id = target.map(|r| r.app_id.clone());
    let app_grant = if let Some(i) = id.or_else(|| p::checked_app_id(action).ok().flatten()) {
        store.find_computer_app_grant(&i)?
    } else {
        None
    };
    let input = PolicyEvalInput {
        config: store.computer_use_config()?,
        app_grant,
        browser_enabled: store.get_plugin_state("browser")?.is_none_or(|s| s.enabled),
        action,
        resolved,
        resolved_target: target,
    };
    match evaluate_policy_adapter(&input, cancel).map_err(|e| *e) {
        Ok(d) => Ok(d),
        Err((KernelError::Refused(e), Some((app, c, r)))) => {
            p::record_gate_deny_audit(store, caller, action, resolved, app.as_deref(), c, r)?;
            Err(e)
        }
        Err((KernelError::Refused(e), None)) => Err(e),
        Err((KernelError::Cancelled { .. } | KernelError::TimedOut { .. }, _)) => Err(
            CoreError::Internal("Computer policy evaluation cancelled.".into()),
        ),
        Err((_, _)) => p::check_computer_gate(store, caller, action, resolved, target),
    }
}
