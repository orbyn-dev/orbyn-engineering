//! The computer gateway. The order is fixed and is the point of this module:
//! gate capability/mode first, resolve the target, evaluate policy, write audit, then act.
//! A disabled or denied action never wakes a helper or reaches a backend.

mod backend;
mod browser_stderr;
pub mod cdp;
pub mod desktop;
pub mod helper;
pub mod instant;
pub mod native;
mod native_parse;
mod overlay;
pub mod policy;
mod policy_audit;
mod redact;
pub mod resolver;
pub mod risk;

#[cfg(test)]
mod gateway_tests;
#[cfg(test)]
mod policy_tests;
#[cfg(test)]
#[path = "tests/stream_overlay_tests.rs"]
mod stream_overlay_tests;
#[cfg(test)]
#[path = "tests/support.rs"]
mod test_support;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use async_trait::async_trait;
use orbyn_computer::{
    CapturedFrame, HelperEvent, HelperPermissionPane as ProtocolPermissionPane,
    HelperPermissionsStatus, StreamConfig,
};
use orbyn_contracts::{
    ActionKind, ComputerAction, ComputerMode, ComputerResult, ComputerStatus, ComputerUseConfig,
    PolicyEffect,
};
use serde_json::Value;
use tokio::sync::{Notify, broadcast, watch};

use crate::error::{CoreError, Result};
use crate::governance::approvals::{ActionAsk, ApprovalGate, RunScope, Verdict};
use crate::plugins::kernel::CallCancel;
use crate::store::Store;
pub use backend::{ComputerConfig, LocalBackend};
pub use helper::{HelperInterrupt, HelperStatus, launcher as helper_launcher};
#[cfg(unix)]
pub use helper::{client as helper_client, driver as helper_driver};
pub use orbyn_computer::HelperPermissionPane;
use policy::string_args;

/// Driver-verified owning app and window metadata resolved prior to policy evaluation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedTarget {
    pub app_id: String,
    pub bundle_id: Option<String>,
    pub app_name: Option<String>,
    pub window_title: Option<String>,
    pub window_id: Option<u64>,
}

/// A concrete action after its target is known.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedAction {
    pub kind: ActionKind,
    pub target: String,
    pub summary: String,
    pub command: ComputerCommand,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ComputerCommand {
    BrowserNavigate {
        url: String,
    },
    BrowserText,
    BrowserScreenshot,
    BrowserClick {
        selector: String,
    },
    NativeDesktop {
        command: String,
        target: String,
        args: Value,
    },
    Desktop {
        command: String,
        args: Vec<String>,
    },
    DesktopOverlay {
        command: String,
        payload: Value,
    },
}

/// The actor side of the gateway, separated so its ordering is testable.
#[async_trait]
pub trait ComputerBackend: Send + Sync {
    /// Finds what an action touches. Reads only: it may ask the browser where it
    /// is, and must not change anything.
    async fn resolve(&self, action: &ComputerAction) -> Result<ResolvedAction>;

    /// Authoritatively resolves owning app/window metadata from the native driver
    /// prior to policy and consent evaluation.
    async fn resolve_target(&self, _action: &ComputerAction) -> Result<Option<ResolvedTarget>> {
        Ok(None)
    }

    /// Resolves the target UI element's accessibility label/title prior to risk classification.
    async fn resolve_target_label(
        &self,
        _action: &ComputerAction,
        _resolved_target: Option<&ResolvedTarget>,
    ) -> Result<Option<String>> {
        Ok(None)
    }

    async fn perform(&self, action: &ResolvedAction) -> Result<Value>;

    /// Lists non-protected running desktop applications (including icons) for the UI app picker.
    async fn list_apps(&self) -> Result<Value> {
        Ok(serde_json::json!([]))
    }

    /// Resolves the currently active app id and focused window id for windowless instant commands.
    async fn active_window_target(&self) -> Result<Option<(String, u64)>> {
        Ok(None)
    }

    /// Starts a bounded, change-gated continuous display capture stream.
    async fn start_stream(&self, _display_id: Option<u32>, _config: StreamConfig) -> Result<u32> {
        Err(CoreError::Unsupported(
            "Continuous display streaming is not available on this backend.".into(),
        ))
    }

    /// Immediately stops any active continuous display capture stream.
    async fn stop_stream(&self) {}

    /// Synchronous best-effort hook to immediately halt any active capture stream.
    fn stop_stream_sync(&self) {}

    /// Returns the latest change-gated frame from the active display capture stream.
    async fn latest_stream_frame(&self, _since_seq: Option<u64>) -> Result<Option<CapturedFrame>> {
        Ok(None)
    }

    fn subscribe_helper_events(&self) -> Option<broadcast::Receiver<HelperEvent>> {
        None
    }
    async fn helper_permissions(&self) -> Option<Result<HelperPermissionsStatus>> {
        None
    }
    async fn open_permission_pane(&self, _: ProtocolPermissionPane) -> Result<()> {
        Err(CoreError::Unsupported(
            "Orbyn Computer Use helper is not installed.".into(),
        ))
    }
    async fn restart_helper(&self) -> Result<HelperStatus> {
        Err(CoreError::Unsupported(
            "Orbyn Computer Use helper is not installed.".into(),
        ))
    }
    async fn helper_status(&self) -> Option<HelperStatus> {
        None
    }
    async fn sync_safety_monitor(&self, _: &ComputerUseConfig) {}

    fn status(&self) -> ComputerStatus;

    async fn shutdown(&self) {}
}

const ALLOW_ONCE_REVOKED: &str =
    "One-time Computer Use consent grant was already consumed or revoked.";

pub struct ComputerGateway {
    store: Arc<Store>,
    gate: Arc<ApprovalGate>,
    backend: Arc<dyn ComputerBackend>,
    /// Actions that have passed their final gate and may still dispatch input.
    in_flight: AtomicUsize,
    /// Wakes waiters when `in_flight` reaches zero.
    idle: Notify,
    instant_scroll: std::sync::Mutex<instant::InstantScrollMemory>,
    helper_events: helper::HelperEventBridge,
    safety_sync_lock: tokio::sync::Mutex<()>,
}

/// Keeps an action counted until its dispatch and result audit finish.
struct InFlightGuard<'a> {
    gateway: &'a ComputerGateway,
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        if self.gateway.in_flight.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.gateway.idle.notify_waiters();
        }
    }
}

/// Who is acting. A run can wait for a person; a direct call cannot.
#[derive(Clone, Copy)]
pub enum Caller<'a> {
    Run(&'a RunScope),
    Direct { thread_id: &'a str, actor: &'a str },
}

impl ComputerGateway {
    pub fn new(
        store: Arc<Store>,
        gate: Arc<ApprovalGate>,
        backend: Arc<dyn ComputerBackend>,
    ) -> Self {
        let helper_events = helper::HelperEventBridge::new(
            backend.subscribe_helper_events(),
            Arc::clone(&store),
            Arc::clone(&backend),
        );
        Self {
            store,
            gate,
            backend,
            in_flight: AtomicUsize::new(0),
            idle: Notify::new(),
            instant_scroll: std::sync::Mutex::new(instant::InstantScrollMemory::new()),
            helper_events,
            safety_sync_lock: tokio::sync::Mutex::new(()),
        }
    }

    pub fn ensure_helper_listener(&self) {
        self.helper_events
            .ensure_started(&self.store, &self.backend);
    }
    pub fn last_interrupt(&self) -> Option<HelperInterrupt> {
        self.helper_events.last()
    }
    pub fn clear_interrupt(&self) {
        self.helper_events.clear();
    }
    pub fn subscribe_interrupts(&self) -> watch::Receiver<Option<HelperInterrupt>> {
        self.helper_events.subscribe()
    }
    pub async fn helper_permissions(&self) -> Option<Result<HelperPermissionsStatus>> {
        self.ensure_helper_listener();
        self.backend.helper_permissions().await
    }
    pub async fn open_permission_pane(&self, pane: ProtocolPermissionPane) -> Result<()> {
        self.ensure_helper_listener();
        self.backend.open_permission_pane(pane).await
    }
    pub async fn restart_helper(&self) -> Result<HelperStatus> {
        self.ensure_helper_listener();
        self.backend.restart_helper().await
    }
    pub async fn helper_status(&self) -> Option<HelperStatus> {
        self.backend.helper_status().await
    }
    pub async fn sync_safety_monitor_from_store(&self) {
        self.ensure_helper_listener();
        let _guard = self.safety_sync_lock.lock().await;
        let cfg = self.store.computer_use_config().unwrap_or_default();
        self.backend.sync_safety_monitor(&cfg).await;
    }

    pub async fn sync_safety_monitor(&self, config: &ComputerUseConfig) {
        self.ensure_helper_listener();
        let _guard = self.safety_sync_lock.lock().await;
        let cfg = self
            .store
            .computer_use_config()
            .unwrap_or_else(|_| config.clone());
        self.backend.sync_safety_monitor(&cfg).await;
    }

    pub fn status(&self) -> ComputerStatus {
        self.backend.status()
    }

    pub fn config(&self) -> ComputerUseConfig {
        self.store.computer_use_config().unwrap_or_default()
    }

    /// Lists running non-protected desktop apps (with icons) for the per-app consent picker.
    pub async fn list_running_apps(&self) -> Result<Value> {
        self.ensure_helper_listener();
        self.backend.list_apps().await
    }

    pub async fn shutdown(&self) {
        self.helper_events.abort();
        self.backend.stop_stream().await;
        self.backend.shutdown().await;
    }

    /// Starts a bounded, change-gated continuous display stream while Computer Use is enabled.
    pub async fn start_stream(&self, display_id: Option<u32>, config: StreamConfig) -> Result<u32> {
        let cfg = self.config();
        if !cfg.enabled || cfg.mode == ComputerMode::Off {
            return Err(CoreError::PolicyDenied(
                "Computer Use (Beta) is turned off.".into(),
            ));
        }
        self.backend.start_stream(display_id, config).await
    }

    /// Stops any active continuous display capture stream immediately.
    pub async fn stop_stream(&self) {
        self.backend.stop_stream().await;
    }

    /// Synchronous best-effort stop for non-async disable/mode-change paths.
    pub fn stop_stream_sync(&self) {
        self.backend.stop_stream_sync();
    }

    /// Reads the latest change-gated frame from the active capture stream.
    pub async fn latest_stream_frame(
        &self,
        since_seq: Option<u64>,
    ) -> Result<Option<CapturedFrame>> {
        self.backend.latest_stream_frame(since_seq).await
    }

    /// Pauses Computer Use by immediately halting any active capture stream and waiting for
    /// in-flight actions to finish.
    pub async fn pause(&self) {
        self.backend.stop_stream().await;
        self.wait_for_idle().await;
    }

    /// Aborts active Computer Use work by immediately halting capture and waiting for idle.
    pub async fn abort(&self) {
        self.backend.stop_stream().await;
        self.wait_for_idle().await;
    }

    /// Counts an action before its final gate check so a disabling config write can wait for
    /// every dispatch that could still inject input to finish before confirming a pause.
    fn begin_action(&self) -> InFlightGuard<'_> {
        self.in_flight.fetch_add(1, Ordering::SeqCst);
        InFlightGuard { gateway: self }
    }

    /// Waits until no action that already passed its final gate can still be dispatching,
    /// halting any active continuous screen capture stream first.
    /// Call this after persisting a disabled config, before reporting a pause as confirmed.
    pub async fn wait_for_idle(&self) {
        self.backend.stop_stream().await;
        loop {
            let notified = self.idle.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.in_flight.load(Ordering::SeqCst) == 0 {
                return;
            }
            notified.await;
        }
    }

    pub async fn act(&self, caller: Caller<'_>, action: ComputerAction) -> Result<ComputerResult> {
        self.act_with_cancel(caller, action, CallCancel::default())
            .await
    }

    pub(crate) async fn act_with_cancel(
        &self,
        caller: Caller<'_>,
        action: ComputerAction,
        cancel: CallCancel<'_>,
    ) -> Result<ComputerResult> {
        self.ensure_helper_listener();
        let check_cancel = || {
            (!cancel.is_cancelled())
                .then_some(())
                .ok_or_else(|| CoreError::Internal("Computer action cancelled.".into()))
        };
        check_cancel()?;
        // Gate capability/mode BEFORE resolve/resolve_target so Computer Use never wakes or
        // launches the helper app when Computer Use is Off or a mutating action is blocked.
        let kind_hint = self.check_action_kind_gate(&action.action)?;
        let mut resolved = self.backend.resolve(&action).await?;
        if kind_hint != Some(resolved.kind) {
            policy::check_action_gate_enabled(&self.store, resolved.kind, &action.action)?;
        }
        let resolved_target = self.backend.resolve_target(&action).await?;
        desktop::pin_resolved_window_id(&mut resolved, resolved_target.as_ref());
        let initial = policy::check_computer_gate_phase(
            &self.store,
            &caller,
            &action,
            &resolved,
            resolved_target.as_ref(),
            policy::GatePhase::PreApproval,
        )?;
        let label_hint =
            if resolved.kind == ActionKind::Computer && initial.app_consent != Some("ask") {
                self.backend
                    .resolve_target_label(&action, resolved_target.as_ref())
                    .await?
            } else {
                None
            };
        let (risk_tier, redacted_target, redacted_args, mut ask) = policy::prepare_action_ask(
            &self.store,
            &caller,
            &action,
            &resolved,
            resolved_target.as_ref(),
            initial.app_id.as_deref(),
            label_hint.as_deref(),
        )?;
        harden_risky_pointer_ask(&self.store, &caller, &action, &risk_tier, &mut ask)?;
        let (thread_id, run_id, actor, is_run) = match &caller {
            Caller::Run(scope) => {
                check_cancel()?;
                let read_only_computer = resolved.kind == ActionKind::Computer
                    && policy::is_guide_only_action(&action.action)
                    && risk_tier.is_safe();
                let app_grant_allows = resolved.kind == ActionKind::Computer
                    && risk_tier.is_safe()
                    && (read_only_computer || initial.app_consent == Some("always_allow"));
                let mut interrupt_rx = self.helper_events.subscribe();
                let verdict = tokio::select! {
                    biased;
                    _ = async {
                        while interrupt_rx.changed().await.is_ok() {
                            if interrupt_rx.borrow().is_some() {
                                break;
                            }
                        }
                    } => {
                        let reason = interrupt_rx
                            .borrow()
                            .as_ref()
                            .map_or_else(|| "Computer Use interrupted.".to_owned(), HelperInterrupt::denial_reason);
                        return Err(CoreError::PolicyDenied(reason));
                    }
                    verdict = self.gate.request_with_app_grant(scope, ask, app_grant_allows) => verdict,
                };
                if let Verdict::Deny(reason) = verdict {
                    return Err(CoreError::PolicyDenied(reason));
                }
                (
                    scope.thread_id.clone(),
                    Some(scope.run_id.clone()),
                    format!("engine:{}", scope.engine),
                    true,
                )
            }
            Caller::Direct { thread_id, actor } => {
                check_cancel()?;
                policy::check_direct(&self.store, thread_id, actor, &ask)?;
                ((*thread_id).to_owned(), None, (*actor).to_owned(), false)
            }
        };
        // Register before the final gate check: pause writes disabled config first
        // and then waits for in-flight actions, so an action that passes this check
        // either finishes before pause confirms or sees the disabled config here.
        let _in_flight = self.begin_action();
        let gate_decision = policy::check_computer_gate(
            &self.store,
            &caller,
            &action,
            &resolved,
            resolved_target.as_ref(),
        )?;
        if is_run
            && initial.consume_allow_once.is_some()
            && gate_decision.app_consent == Some("ask")
        {
            return Err(CoreError::PolicyDenied(ALLOW_ONCE_REVOKED.into()));
        }
        check_cancel()?;
        if let Some(ref id) = gate_decision.consume_allow_once
            && !self.store.consume_allow_once_grant(id)?
        {
            return Err(CoreError::PolicyDenied(ALLOW_ONCE_REVOKED.into()));
        }
        policy::record_act_audit(
            &self.store,
            &policy::ActAudit {
                actor: &actor,
                thread_id: &thread_id,
                run_id: run_id.as_deref(),
                target: &redacted_target,
                action: &action.action,
                kind: resolved.kind,
                decision: &gate_decision,
                redacted_args: &redacted_args,
            },
        )?;
        let outcome = self.backend.perform(&resolved).await;
        policy::record_result_audit(
            &self.store,
            &actor,
            &thread_id,
            run_id.as_deref(),
            &redacted_target,
            &outcome,
        )?;
        Ok(ComputerResult {
            ok: true,
            target: redacted_target,
            data: outcome?,
        })
    }
    pub(super) fn check_action_kind_gate(&self, action: &str) -> Result<Option<ActionKind>> {
        let kind_hint = match action.split('.').next() {
            Some("desktop" | "overlay") => Some(ActionKind::Computer),
            Some("browser") => Some(ActionKind::Browser),
            _ => None,
        };
        if let Some(kind) = kind_hint {
            policy::check_action_gate_enabled(&self.store, kind, action)?;
        }
        Ok(kind_hint)
    }
}

/// Ensures remembered coarse `=pointer` / `=pointer <wid>` Allow rules (or a caller passing
/// `remember=true` on a raw click) can never silently bypass `Risky` pointer confirmation,
/// while preserving explicit `Deny` rules and wildcard `*` rules.
fn harden_risky_pointer_ask(
    store: &Store,
    caller: &Caller<'_>,
    action: &ComputerAction,
    risk_tier: &policy::ActionRiskTier,
    ask: &mut ActionAsk,
) -> Result<()> {
    if action.action != "desktop.pointer" || !risk_tier.is_risky() {
        return Ok(());
    }
    let engine = match caller {
        Caller::Run(scope) => scope.family.as_str(),
        Caller::Direct { .. } => "direct",
    };
    let rules = store.list_rules()?;
    if crate::governance::policy::evaluate(&rules, ask.kind, &ask.target, engine).effect
        == PolicyEffect::Deny
    {
        return Ok(());
    }
    static RAW_POINTER_NONCE: AtomicU64 = AtomicU64::new(1);
    let nonce = RAW_POINTER_NONCE.fetch_add(1, Ordering::Relaxed);
    ask.target = format!("{}#raw-{nonce}", ask.target);
    Ok(())
}

#[cfg(test)]
#[path = "tests/instant_gate_tests.rs"]
mod instant_gate_tests;
