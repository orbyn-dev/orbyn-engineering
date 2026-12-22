//! The computer gateway. The order is fixed and is the point of this module:
//! resolve the target, evaluate policy, write audit, then act. A denied action
//! never reaches a backend.

mod browser_stderr;
pub mod cdp;
pub mod desktop;
pub mod native;
mod overlay;
pub mod policy;
mod policy_audit;
mod redact;

#[cfg(test)]
mod gateway_tests;
#[cfg(test)]
mod policy_tests;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use orbyn_computer::DesktopDriver;
use orbyn_contracts::{
    ActionKind, ComputerAction, ComputerResult, ComputerStatus, ComputerUseConfig,
};
use serde_json::Value;
use tokio::sync::{Mutex, Notify};

use crate::error::{CoreError, Result};
use crate::governance::approvals::{ApprovalGate, RunScope, Verdict};
use crate::host::shell::ShellBridge;
use crate::plugins::kernel::CallCancel;
use crate::store::Store;
use cdp::{BrowserSession, LaunchOptions};
use policy::string_args;

/// Driver-verified owning app and window metadata resolved prior to policy evaluation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedTarget {
    pub app_id: String,
    pub bundle_id: Option<String>,
    pub app_name: Option<String>,
    pub window_title: Option<String>,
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

    async fn perform(&self, action: &ResolvedAction) -> Result<Value>;

    /// Lists non-protected running desktop applications (including icons) for the UI app picker.
    async fn list_apps(&self) -> Result<Value> {
        Ok(serde_json::json!([]))
    }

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
        Self {
            store,
            gate,
            backend,
            in_flight: AtomicUsize::new(0),
            idle: Notify::new(),
        }
    }

    pub fn status(&self) -> ComputerStatus {
        self.backend.status()
    }

    pub fn config(&self) -> ComputerUseConfig {
        self.store.computer_use_config().unwrap_or_default()
    }

    /// Lists running non-protected desktop apps (with icons) for the per-app consent picker.
    pub async fn list_running_apps(&self) -> Result<Value> {
        self.backend.list_apps().await
    }

    pub async fn shutdown(&self) {
        self.backend.shutdown().await;
    }

    /// Counts an action before its final gate check so a disabling config write can wait for
    /// every dispatch that could still inject input to finish before confirming a pause.
    fn begin_action(&self) -> InFlightGuard<'_> {
        self.in_flight.fetch_add(1, Ordering::SeqCst);
        InFlightGuard { gateway: self }
    }

    /// Waits until no action that already passed its final gate can still be dispatching.
    /// Call this after persisting a disabled config, before reporting a pause as confirmed.
    pub async fn wait_for_idle(&self) {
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
        let check_cancel = || {
            (!cancel.is_cancelled())
                .then_some(())
                .ok_or_else(|| CoreError::Internal("Computer action cancelled.".into()))
        };
        check_cancel()?;
        let resolved = self.backend.resolve(&action).await?;
        let resolved_target = self.backend.resolve_target(&action).await?;
        let initial = policy::check_computer_gate_phase(
            &self.store,
            &caller,
            &action,
            &resolved,
            resolved_target.as_ref(),
            policy::GatePhase::PreApproval,
        )?;
        let redacted_target = policy::redact_target(&action.action, &resolved.target);
        let redacted_args = policy::redact_args(&action.action, &action.args);
        let ask = policy::build_ask(
            &action,
            &resolved,
            &redacted_target,
            &redacted_args,
            resolved_target.as_ref(),
            initial.app_id.as_deref(),
        );
        let (thread_id, run_id, actor, gate_decision, _in_flight) = match &caller {
            Caller::Run(scope) => {
                check_cancel()?;
                let skip_gate = resolved.kind == ActionKind::Computer
                    && initial.app_consent == Some("always_allow")
                    && !policy::is_sensitive_computer_action(&action.action)
                    && !policy::has_explicit_deny_rule(
                        &self.store,
                        ask.kind,
                        &ask.target,
                        &scope.engine,
                    )?;
                if !skip_gate && let Verdict::Deny(reason) = self.gate.request(scope, ask).await {
                    return Err(CoreError::PolicyDenied(reason));
                }
                // Register before the final gate check: pause writes disabled config first
                // and then waits for in-flight actions, so an action that passes this check
                // either finishes before pause confirms or sees the disabled config here.
                let in_flight = self.begin_action();
                let gate_decision = policy::check_computer_gate(
                    &self.store,
                    &caller,
                    &action,
                    &resolved,
                    resolved_target.as_ref(),
                )?;
                if initial.consume_allow_once.is_some() && gate_decision.app_consent == Some("ask")
                {
                    return Err(CoreError::PolicyDenied(ALLOW_ONCE_REVOKED.into()));
                }
                (
                    scope.thread_id.clone(),
                    Some(scope.run_id.clone()),
                    format!("engine:{}", scope.engine),
                    gate_decision,
                    in_flight,
                )
            }
            Caller::Direct { thread_id, actor } => {
                check_cancel()?;
                policy::check_direct(&self.store, thread_id, actor, &ask)?;
                let in_flight = self.begin_action();
                let gate_decision = policy::check_computer_gate(
                    &self.store,
                    &caller,
                    &action,
                    &resolved,
                    resolved_target.as_ref(),
                )?;
                (
                    (*thread_id).to_owned(),
                    None,
                    (*actor).to_owned(),
                    gate_decision,
                    in_flight,
                )
            }
        };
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
}

#[derive(Clone, Debug, Default)]
pub struct ComputerConfig {
    pub desktop_program: Option<String>,
    pub browser_path: Option<PathBuf>,
    pub profile_dir: PathBuf,
    pub headless: bool,
    pub in_process_gpu: bool,
}

/// Desktop through the native Rust driver (with `agent-desktop` sidecar fallback), browser through CDP.
pub struct LocalBackend {
    config: ComputerConfig,
    driver: Arc<dyn DesktopDriver>,
    native_available: bool,
    browser: Mutex<Option<BrowserSession>>,
    shell: Option<Arc<ShellBridge>>,
}

impl LocalBackend {
    pub fn new(config: ComputerConfig) -> Self {
        Self {
            config,
            driver: Arc::from(orbyn_computer::native_driver()),
            native_available: cfg!(any(target_os = "macos", windows)),
            browser: Mutex::new(None),
            shell: None,
        }
    }

    pub fn with_driver(config: ComputerConfig, driver: Arc<dyn DesktopDriver>) -> Self {
        Self {
            config,
            driver,
            native_available: true,
            browser: Mutex::new(None),
            shell: None,
        }
    }

    /// Routes overlay drawing to the attached desktop shell, which must acknowledge it.
    pub fn with_shell(mut self, shell: Arc<ShellBridge>) -> Self {
        self.shell = Some(shell);
        self
    }

    fn browser_path(&self) -> Option<PathBuf> {
        self.config.browser_path.clone().or_else(cdp::find_browser)
    }

    fn desktop(&self) -> Option<crate::host::process::ResolvedCommand> {
        desktop::find(self.config.desktop_program.as_deref())
    }

    async fn current_url(&self) -> Result<String> {
        let mut browser = self.browser.lock().await;
        match browser.as_mut() {
            Some(session) => session.current_url().await,
            None => Ok("about:blank".to_owned()),
        }
    }

    async fn with_browser<T>(
        &self,
        work: impl AsyncFnOnce(&mut BrowserSession) -> Result<T>,
    ) -> Result<T> {
        let mut browser = self.browser.lock().await;
        if browser.is_none() {
            let path = self.browser_path().ok_or_else(|| {
                CoreError::Computer("Install Chrome or Edge to use browser control.".into())
            })?;
            let options = LaunchOptions {
                headless: self.config.headless,
                in_process_gpu: self.config.in_process_gpu,
            };
            *browser =
                Some(BrowserSession::launch(&path, &self.config.profile_dir, options).await?);
        }
        let session = browser
            .as_mut()
            .ok_or_else(|| CoreError::Internal("browser session vanished".into()))?;
        let outcome = work(session).await;
        if matches!(outcome, Err(CoreError::Computer(_))) && !session.is_alive().await {
            *browser = None;
        }
        outcome
    }
}

#[async_trait]
impl ComputerBackend for LocalBackend {
    async fn resolve(&self, action: &ComputerAction) -> Result<ResolvedAction> {
        let name = action.action.as_str();
        let args = string_args(&action.args);
        if let Some(command) = name.strip_prefix("desktop.") {
            let is_native = native::is_native_command(command);
            let is_sidecar = desktop::is_known(command);
            if !is_native && !is_sidecar {
                return Err(CoreError::Invalid(format!(
                    "{command} is not a desktop action Orbyn offers."
                )));
            }
            let trimmed_target = action.target.trim();
            let target = format!("{command} {trimmed_target}").trim().to_owned();
            if is_native && (self.config.desktop_program.is_none() || !is_sidecar) {
                return Ok(ResolvedAction {
                    kind: ActionKind::Computer,
                    summary: format!("Desktop: {target}"),
                    target,
                    command: ComputerCommand::NativeDesktop {
                        command: command.to_owned(),
                        target: trimmed_target.to_owned(),
                        args: action.args.clone(),
                    },
                });
            }
            let mut command_args = Vec::new();
            if !trimmed_target.is_empty() {
                command_args.push(trimmed_target.to_owned());
            }
            command_args.extend(args);
            return Ok(ResolvedAction {
                kind: ActionKind::Computer,
                summary: format!("Desktop: {target}"),
                target,
                command: ComputerCommand::Desktop {
                    command: command.to_owned(),
                    args: command_args,
                },
            });
        }
        let browser = |target: String, summary: String, command| ResolvedAction {
            kind: ActionKind::Browser,
            target,
            summary,
            command,
        };
        match name {
            "browser.navigate" => {
                let url = cdp::normalize_url(&action.target)?;
                Ok(browser(
                    url.clone(),
                    format!("Open {url}"),
                    ComputerCommand::BrowserNavigate { url },
                ))
            }
            "browser.text" => {
                let url = self.current_url().await?;
                Ok(browser(
                    url.clone(),
                    format!("Read {url}"),
                    ComputerCommand::BrowserText,
                ))
            }
            "browser.screenshot" => {
                let url = self.current_url().await?;
                Ok(browser(
                    url.clone(),
                    format!("Capture {url}"),
                    ComputerCommand::BrowserScreenshot,
                ))
            }
            "browser.click" => {
                let url = self.current_url().await?;
                if action.target.is_empty() {
                    return Err(CoreError::Invalid("A click needs a CSS selector.".into()));
                }
                Ok(browser(
                    url.clone(),
                    format!("Click {} on {url}", action.target),
                    ComputerCommand::BrowserClick {
                        selector: action.target.clone(),
                    },
                ))
            }
            "overlay.annotate" | "overlay.clear" | "overlay.stop" => {
                let target = format!("{name} {}", action.target).trim().to_owned();
                Ok(ResolvedAction {
                    kind: ActionKind::Computer,
                    summary: format!("Overlay: {target}"),
                    target,
                    command: ComputerCommand::DesktopOverlay {
                        command: name.to_owned(),
                        payload: action.args.clone(),
                    },
                })
            }
            other => Err(CoreError::Invalid(format!("Unknown action {other}."))),
        }
    }

    async fn resolve_target(&self, action: &ComputerAction) -> Result<Option<ResolvedTarget>> {
        let Some(command) = action.action.strip_prefix("desktop.") else {
            return Ok(None);
        };
        if !native::is_native_command(command) {
            return Ok(None);
        }
        if self.config.desktop_program.is_some() && desktop::is_known(command) {
            return Ok(None);
        }
        native::resolve_target(self.driver.as_ref(), command, &action.target, &action.args).await
    }

    async fn perform(&self, action: &ResolvedAction) -> Result<Value> {
        match &action.command {
            ComputerCommand::BrowserNavigate { url } => {
                self.with_browser(async |session| session.navigate(url).await)
                    .await
            }
            ComputerCommand::BrowserText => {
                self.with_browser(async |session| session.text().await)
                    .await
            }
            ComputerCommand::BrowserScreenshot => {
                self.with_browser(async |session| session.screenshot().await)
                    .await
            }
            ComputerCommand::BrowserClick { selector } => {
                self.with_browser(async |session| session.click(selector).await)
                    .await
            }
            ComputerCommand::NativeDesktop {
                command,
                target,
                args,
            } => native::perform_native(self.driver.as_ref(), command, target, args).await,
            ComputerCommand::Desktop { command, args } => {
                let sidecar = self
                    .desktop()
                    .ok_or_else(|| CoreError::Computer("agent-desktop is not installed.".into()))?;
                desktop::run(&sidecar, command, args).await
            }
            ComputerCommand::DesktopOverlay { command, payload } => {
                overlay::dispatch_to_shell(self.shell.as_ref(), command, payload).await
            }
        }
    }

    async fn list_apps(&self) -> Result<Value> {
        native::list_non_protected_apps(self.driver.as_ref()).await
    }

    fn status(&self) -> ComputerStatus {
        let desktop = self.desktop();
        let browser = self.browser_path();
        let native_supported = self.native_available && self.config.desktop_program.is_none();
        ComputerStatus {
            desktop_control: native_supported || desktop.is_some(),
            desktop_path: desktop.map(|command| display(&command.path)),
            desktop_version: if native_supported {
                Some("native-rust".to_owned())
            } else {
                None
            },
            browser_control: browser.is_some(),
            browser_path: browser.as_deref().map(display),
            problem: None,
        }
    }

    async fn shutdown(&self) {
        *self.browser.lock().await = None;
    }
}

fn display(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}
