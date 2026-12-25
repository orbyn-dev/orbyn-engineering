//! Local [`ComputerBackend`] wiring the native Rust desktop driver, CDP browser session,
//! vision grounder, and desktop shell overlay bridge.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use orbyn_computer::{CapturedFrame, DesktopDriver, StreamConfig};
#[cfg(unix)]
use orbyn_computer::{HelperEvent, HelperPermissionPane, HelperPermissionsStatus};
use orbyn_contracts::{ActionKind, ComputerAction, ComputerStatus};
#[cfg(unix)]
use orbyn_contracts::{ComputerMode, ComputerUseConfig};
use serde_json::Value;
use tokio::sync::Mutex;
#[cfg(unix)]
use tokio::sync::broadcast;

use super::cdp::{BrowserSession, LaunchOptions};
#[cfg(unix)]
use super::helper::HelperStatus;
use super::overlay::{self, draw};
use super::policy::string_args;
use super::{ComputerBackend, ComputerCommand, ResolvedAction, ResolvedTarget};
use super::{cdp, desktop, native, resolver, risk};
use crate::error::{CoreError, Result};
use crate::host::shell::ShellBridge;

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
    #[cfg(unix)]
    helper_driver: Option<Arc<super::helper::HelperDesktopDriver>>,
    #[cfg(unix)]
    safety_sync_lock: Mutex<()>,
    native_available: bool,
    browser: Mutex<Option<BrowserSession>>,
    shell: Option<Arc<ShellBridge>>,
    pub(super) vision_grounder: Arc<dyn resolver::VisionGrounder>,
    snapshots: risk::hint::SnapshotCache,
}

impl LocalBackend {
    fn build(
        config: ComputerConfig,
        driver: Arc<dyn DesktopDriver>,
        #[cfg(unix)] helper_driver: Option<Arc<super::helper::HelperDesktopDriver>>,
        native_available: bool,
    ) -> Self {
        Self {
            config,
            driver,
            #[cfg(unix)]
            helper_driver,
            #[cfg(unix)]
            safety_sync_lock: Mutex::new(()),
            native_available,
            browser: Mutex::new(None),
            shell: None,
            vision_grounder: Arc::new(resolver::NoopVisionGrounder),
            snapshots: risk::hint::SnapshotCache::default(),
        }
    }

    pub fn new(config: ComputerConfig) -> Self {
        #[cfg(target_os = "macos")]
        if config.desktop_program.is_none()
            && let Some(launcher) = super::helper::HelperLauncher::discover()
        {
            let helper_driver = Arc::new(super::helper::HelperDesktopDriver::new(launcher));
            let driver: Arc<dyn DesktopDriver> = helper_driver.clone();
            return Self::build(config, driver, Some(helper_driver), true);
        }

        Self::build(
            config,
            Arc::from(orbyn_computer::native_driver()),
            #[cfg(unix)]
            None,
            cfg!(any(target_os = "macos", windows)),
        )
    }

    pub fn with_driver(config: ComputerConfig, driver: Arc<dyn DesktopDriver>) -> Self {
        Self::build(
            config,
            driver,
            #[cfg(unix)]
            None,
            true,
        )
    }

    /// Constructs a backend wired directly to a [`HelperDesktopDriver`] (for tests or forced helper mode).
    #[cfg(unix)]
    pub fn with_helper_driver(
        config: ComputerConfig,
        helper_driver: Arc<super::helper::HelperDesktopDriver>,
    ) -> Self {
        let driver: Arc<dyn DesktopDriver> = helper_driver.clone();
        Self::build(config, driver, Some(helper_driver), true)
    }

    /// Routes overlay drawing to the attached desktop shell, which must acknowledge it.
    pub fn with_shell(mut self, shell: Arc<ShellBridge>) -> Self {
        self.shell = Some(shell);
        self
    }

    /// Immediately halts any active capture stream and panic-stops a running helper safety monitor
    /// without launching a disconnected helper.
    pub async fn panic_stop(&self) {
        let _ = self.driver.stream_stop().await;
        #[cfg(unix)]
        if let Some(h) = self.helper_driver.as_ref() {
            let _sync = self.safety_sync_lock.lock().await;
            let _ = h.safety_panic_stop().await;
        }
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
            return desktop::resolve_desktop_action(
                command,
                action,
                args,
                self.config.desktop_program.is_some(),
            );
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
            "overlay.annotate" | "overlay.draw" | "overlay.clear" | "overlay.stop" => {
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
        if action.action == "overlay.draw" {
            return draw::resolve_draw_target(self.driver.as_ref(), &action.target, &action.args)
                .await;
        }
        let Some(command) = action.action.strip_prefix("desktop.") else {
            return Ok(None);
        };
        if !native::is_native_command(command) {
            return Ok(None);
        }
        if command != "find" && self.config.desktop_program.is_some() && desktop::is_known(command)
        {
            return Ok(None);
        }
        native::resolve_target(self.driver.as_ref(), command, &action.target, &action.args).await
    }

    async fn resolve_target_label(
        &self,
        action: &ComputerAction,
        resolved_target: Option<&ResolvedTarget>,
    ) -> Result<Option<String>> {
        Ok(risk::hint::resolve_element_label_hint(
            self.driver.as_ref(),
            &self.snapshots,
            action,
            resolved_target,
            self.config.desktop_program.is_some(),
        )
        .await)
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
            } => {
                let out = native::perform_native(
                    self.driver.as_ref(),
                    self.vision_grounder.as_ref(),
                    self.shell.as_ref(),
                    command,
                    target,
                    args,
                )
                .await?;
                self.snapshots.record_native_output(command, &out);
                Ok(out)
            }
            ComputerCommand::Desktop { command, args } => {
                let sidecar = self
                    .desktop()
                    .ok_or_else(|| CoreError::Computer("agent-desktop is not installed.".into()))?;
                desktop::run(&sidecar, command, args).await
            }
            ComputerCommand::DesktopOverlay { command, payload } => {
                if command == "overlay.draw" {
                    let raw_target = action
                        .target
                        .strip_prefix("overlay.draw")
                        .map(str::trim)
                        .unwrap_or("");
                    return draw::perform_draw(
                        self.driver.as_ref(),
                        self.vision_grounder.as_ref(),
                        self.shell.as_ref(),
                        raw_target,
                        payload,
                    )
                    .await;
                }
                if command == "overlay.stop" {
                    self.panic_stop().await;
                } else if command == "overlay.clear"
                    && payload.get("stopped").and_then(Value::as_bool) == Some(true)
                {
                    let _ = self.driver.stream_stop().await;
                }
                overlay::dispatch_to_shell(self.shell.as_ref(), command, payload).await
            }
        }
    }

    async fn list_apps(&self) -> Result<Value> {
        native::list_non_protected_apps(self.driver.as_ref()).await
    }

    async fn active_window_target(&self) -> Result<Option<(String, u64)>> {
        native::active_window_target(self.driver.as_ref()).await
    }

    async fn start_stream(&self, display_id: Option<u32>, config: StreamConfig) -> Result<u32> {
        self.driver
            .stream_start(display_id, config)
            .await
            .map_err(native::map_error)
    }

    async fn stop_stream(&self) {
        let _ = self.driver.stream_stop().await;
    }

    fn stop_stream_sync(&self) {
        self.driver.stop_stream_sync();
    }

    async fn latest_stream_frame(&self, since_seq: Option<u64>) -> Result<Option<CapturedFrame>> {
        self.driver
            .stream_latest(since_seq)
            .await
            .map_err(native::map_error)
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

    #[cfg(unix)]
    fn subscribe_helper_events(&self) -> Option<broadcast::Receiver<HelperEvent>> {
        self.helper_driver.as_ref().map(|h| h.subscribe_events())
    }

    #[cfg(unix)]
    async fn helper_permissions(&self) -> Option<Result<HelperPermissionsStatus>> {
        let h = self.helper_driver.as_ref()?;
        Some(h.helper_permissions().await.map_err(native::map_error))
    }

    #[cfg(unix)]
    async fn open_permission_pane(&self, pane: HelperPermissionPane) -> Result<()> {
        let Some(h) = self.helper_driver.as_ref() else {
            return Err(CoreError::Unsupported(
                "Orbyn Computer Use helper is not installed.".into(),
            ));
        };
        h.open_permission_pane(pane)
            .await
            .map_err(native::map_error)
    }

    #[cfg(unix)]
    async fn restart_helper(&self) -> Result<HelperStatus> {
        let Some(h) = self.helper_driver.as_ref() else {
            return Err(CoreError::Unsupported(
                "Orbyn Computer Use helper is not installed.".into(),
            ));
        };
        h.restart_helper().await.map_err(native::map_error)
    }

    #[cfg(unix)]
    async fn helper_status(&self) -> Option<HelperStatus> {
        Some(self.helper_driver.as_ref()?.helper_status().await)
    }

    #[cfg(unix)]
    async fn sync_safety_monitor(&self, config: &ComputerUseConfig) {
        let Some(h) = self.helper_driver.as_ref() else {
            return;
        };
        let _sync = self.safety_sync_lock.lock().await;
        if config.enabled && config.mode != ComputerMode::Off {
            if let Err(error) = h
                .safety_start(config.pointer_pause, config.double_esc_abort, None)
                .await
            {
                tracing::warn!(%error, "could not start computer-use safety monitor");
            }
        } else {
            h.safety_stop_if_running().await;
        }
    }

    async fn shutdown(&self) {
        self.panic_stop().await;
        #[cfg(unix)]
        if let Some(h) = self.helper_driver.as_ref() {
            let _ = h.shutdown_helper().await;
        }
        *self.browser.lock().await = None;
    }
}

fn display(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}
