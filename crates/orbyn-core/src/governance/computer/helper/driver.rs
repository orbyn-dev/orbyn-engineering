//! `DesktopDriver` implementation backed by the authenticated `orbyn-computer-use` helper.

#![cfg(unix)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use orbyn_computer::{
    AxAction, AxElement, CapturedFrame, ComputerError, DesktopDriver, HelperEvent,
    HelperPayload as Hp, HelperPermissionPane, HelperPermissionsStatus, HelperRequest as Hr,
    HelperSafetyStatus, KeyAction, NativeApp, NativeDisplay, NativeWindow, ObserveOptions,
    PasteOptions, PasteResult, PermissionDiagnostics, PointerAction, StreamConfig,
    WindowObservation, WindowScreenshot,
};
use tokio::sync::{Mutex, broadcast};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::HelperStatus;
use super::client::HelperClient;
use super::launcher::{HelperLauncher, LaunchedHelper, RuntimeSessionGuard};

const LAUNCH_FAILURE_BACKOFF: Duration = Duration::from_secs(5);
const RESTART_EXIT_TIMEOUT: Duration = Duration::from_secs(2);
const RESTART_SIGTERM_AFTER: Duration = Duration::from_secs(1);
const RESTART_POLL_INTERVAL: Duration = Duration::from_millis(40);

type DrvRes<T> = Result<T, ComputerError>;

struct ActiveConn {
    client: Arc<HelperClient>,
    staged_app: Option<PathBuf>,
    _runtime_guard: Option<RuntimeSessionGuard>,
    relay: JoinHandle<()>,
}

impl Drop for ActiveConn {
    fn drop(&mut self) {
        self.relay.abort();
    }
}

#[derive(Default)]
struct HelperState {
    active: Option<ActiveConn>,
    last_permissions: Option<HelperPermissionsStatus>,
    last_error: Option<String>,
    last_launch_failure: Option<(Instant, String)>,
    desired_safety: Option<(bool, bool)>,
    safety_epoch: u64,
}

impl HelperState {
    fn clear_desired_safety(&mut self) {
        self.desired_safety = None;
        self.safety_epoch = self.safety_epoch.wrapping_add(1);
    }
}

fn inactive_safety_status(pointer_pause: bool, double_esc_abort: bool) -> HelperSafetyStatus {
    HelperSafetyStatus {
        active: false,
        paused_by_human: false,
        aborted_by_esc: false,
        pointer_pause,
        double_esc_abort,
    }
}

/// [`DesktopDriver`] delegating automation, TCC checks, and safety monitoring to `orbyn-computer-use`.
pub struct HelperDesktopDriver {
    launcher: HelperLauncher,
    lifecycle: Mutex<()>,
    state: Arc<Mutex<HelperState>>,
    events_tx: broadcast::Sender<HelperEvent>,
}

macro_rules! expect {
    ($self:expr, $req:expr, $pat:pat => $out:expr) => {
        match $self.rpc($req).await? {
            $pat => Ok($out),
            o => Err(ComputerError::PlatformError(format!("bad payload: {o:?}"))),
        }
    };
}

impl HelperDesktopDriver {
    pub fn new(launcher: HelperLauncher) -> Self {
        let (events_tx, _) = broadcast::channel(256);
        Self {
            launcher,
            lifecycle: Mutex::new(()),
            state: Arc::new(Mutex::new(HelperState::default())),
            events_tx,
        }
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<HelperEvent> {
        self.events_tx.subscribe()
    }

    async fn ensure_connected(&self, bypass_backoff: bool) -> DrvRes<Arc<HelperClient>> {
        if let Some(c) = self.running_client().await {
            return Ok(c);
        }
        let _lifecycle = self.lifecycle.lock().await;
        self.ensure_connected_locked(bypass_backoff).await
    }

    async fn ensure_connected_locked(&self, bypass_backoff: bool) -> DrvRes<Arc<HelperClient>> {
        {
            let mut g = self.state.lock().await;
            if let Some(a) = g.active.as_ref()
                && a.client.is_connected()
            {
                return Ok(Arc::clone(&a.client));
            }
            g.active = None;
            if !bypass_backoff
                && let Some((at, msg)) = g.last_launch_failure.as_ref()
                && at.elapsed() < LAUNCH_FAILURE_BACKOFF
            {
                return Err(ComputerError::PlatformError(msg.clone()));
            }
        }

        let launched = match self.launcher.connect_or_launch().await {
            Ok(launched) => launched,
            Err(err) => {
                let mut g = self.state.lock().await;
                let msg = err.to_string();
                g.last_error = Some(msg.clone());
                g.last_launch_failure = Some((Instant::now(), msg));
                return Err(err);
            }
        };

        let LaunchedHelper {
            client,
            staged_app,
            runtime_guard,
        } = launched;
        let client = Arc::new(client);
        let mut src = client.subscribe_events();
        let dst = self.events_tx.clone();
        let relay_state = Arc::clone(&self.state);
        let relay = tokio::spawn(async move {
            loop {
                match src.recv().await {
                    Ok(ev) => {
                        if matches!(
                            ev,
                            HelperEvent::PausedByHuman { .. } | HelperEvent::AbortedByEsc
                        ) {
                            relay_state.lock().await.clear_desired_safety();
                        }
                        let _ = dst.send(ev);
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        let (desired_safety, epoch) = {
            let mut g = self.state.lock().await;
            g.active = Some(ActiveConn {
                client: Arc::clone(&client),
                staged_app,
                _runtime_guard: runtime_guard,
                relay,
            });
            g.last_error = None;
            g.last_launch_failure = None;
            (g.desired_safety, g.safety_epoch)
        };

        if let Some((pointer_pause, double_esc_abort)) = desired_safety {
            match client
                .request(Hr::SafetyStart {
                    pointer_pause,
                    double_esc_abort,
                    initial_anchor: None,
                })
                .await
            {
                Ok(_) if self.state.lock().await.safety_epoch != epoch => {
                    let _ = client.request(Hr::SafetyStop).await;
                }
                Ok(_) => {}
                Err(err) => {
                    tracing::warn!(%err, "failed to restore helper safety monitor after connect");
                }
            }
        }
        Ok(client)
    }

    async fn running_client(&self) -> Option<Arc<HelperClient>> {
        let mut g = self.state.lock().await;
        match g.active.as_ref() {
            Some(a) if a.client.is_connected() => Some(Arc::clone(&a.client)),
            Some(_) => {
                g.active = None;
                None
            }
            None => None,
        }
    }

    async fn invalidate_if_disconnected(
        &self,
        client: &Arc<HelperClient>,
        err: Option<&ComputerError>,
    ) {
        if !client.is_connected() {
            let mut g = self.state.lock().await;
            if g.active
                .as_ref()
                .is_some_and(|a| Arc::ptr_eq(&a.client, client))
            {
                if let Some(e) = err {
                    g.last_error = Some(e.to_string());
                }
                g.active = None;
            }
        }
    }

    async fn rpc_inner(&self, req: Hr, bypass_backoff: bool) -> DrvRes<Hp> {
        let client = self.ensure_connected(bypass_backoff).await?;
        let res = client.request(req).await;
        self.invalidate_if_disconnected(&client, res.as_ref().err())
            .await;
        res
    }

    async fn rpc(&self, req: Hr) -> DrvRes<Hp> {
        self.rpc_inner(req, false).await
    }

    pub async fn helper_permissions(&self) -> DrvRes<HelperPermissionsStatus> {
        let s = expect!(self, Hr::PermissionsStatus, Hp::PermissionsStatus(s) => s)?;
        self.state.lock().await.last_permissions = Some(s.clone());
        Ok(s)
    }

    pub async fn open_permission_pane(&self, pane: HelperPermissionPane) -> DrvRes<()> {
        match self
            .rpc_inner(Hr::PermissionsOpenPane { pane }, true)
            .await?
        {
            Hp::Ack => Ok(()),
            o => Err(ComputerError::PlatformError(format!("bad payload: {o:?}"))),
        }
    }

    pub async fn safety_start(
        &self,
        pointer_pause: bool,
        double_esc_abort: bool,
        initial_anchor: Option<(f64, f64)>,
    ) -> DrvRes<HelperSafetyStatus> {
        let epoch = self.state.lock().await.safety_epoch;
        let status = expect!(self, Hr::SafetyStart { pointer_pause, double_esc_abort, initial_anchor }, Hp::SafetyStatus(s) => s)?;
        let mut g = self.state.lock().await;
        if g.safety_epoch != epoch {
            g.desired_safety = None;
            drop(g);
            self.safety_stop_if_running().await;
            return Ok(inactive_safety_status(
                status.pointer_pause,
                status.double_esc_abort,
            ));
        }
        g.desired_safety = status
            .active
            .then_some((status.pointer_pause, status.double_esc_abort));
        Ok(status)
    }

    pub async fn safety_configure(
        &self,
        pointer_pause: Option<bool>,
        double_esc_abort: Option<bool>,
    ) -> DrvRes<HelperSafetyStatus> {
        let epoch = self.state.lock().await.safety_epoch;
        let req = Hr::SafetyConfigure {
            pointer_pause,
            double_esc_abort,
        };
        let status = expect!(self, req, Hp::SafetyStatus(s) => s)?;
        let mut g = self.state.lock().await;
        if g.safety_epoch == epoch {
            g.desired_safety = status
                .active
                .then_some((status.pointer_pause, status.double_esc_abort));
        }
        Ok(status)
    }

    pub async fn safety_stop(&self) -> DrvRes<HelperSafetyStatus> {
        self.state.lock().await.clear_desired_safety();
        expect!(self, Hr::SafetyStop, Hp::SafetyStatus(s) => s)
    }

    pub async fn safety_panic_stop(&self) -> DrvRes<HelperSafetyStatus> {
        self.state.lock().await.clear_desired_safety();
        let Some(c) = self.running_client().await else {
            return Ok(inactive_safety_status(false, false));
        };
        let res = c.request(Hr::SafetyPanicStop).await;
        self.invalidate_if_disconnected(&c, res.as_ref().err())
            .await;
        match res? {
            Hp::SafetyStatus(s) => Ok(s),
            o => Err(ComputerError::PlatformError(format!(
                "bad safety_panic_stop: {o:?}"
            ))),
        }
    }

    pub async fn safety_status(&self) -> DrvRes<HelperSafetyStatus> {
        expect!(self, Hr::SafetyStatus, Hp::SafetyStatus(s) => s)
    }

    pub async fn safety_stop_if_running(&self) {
        self.state.lock().await.clear_desired_safety();
        if let Some(c) = self.running_client().await {
            let res = c.request(Hr::SafetyStop).await;
            self.invalidate_if_disconnected(&c, res.as_ref().err())
                .await;
        }
    }

    pub async fn shutdown_helper(&self) -> DrvRes<()> {
        let _lifecycle = self.lifecycle.lock().await;
        let prev = self.state.lock().await.active.take();
        if let Some(a) = prev {
            a.client.shutdown().await?;
        }
        Ok(())
    }

    pub async fn restart_helper(&self) -> DrvRes<HelperStatus> {
        let _lifecycle = self.lifecycle.lock().await;
        let previous = {
            let mut g = self.state.lock().await;
            g.last_permissions = None;
            g.last_error = None;
            g.last_launch_failure = None;
            g.active.take()
        };
        let old_pid = previous.as_ref().map(|a| a.client.helper_pid());
        if let Some(a) = previous {
            let _ = a.client.shutdown().await;
            drop(a);
        }
        if let Some(pid) = old_pid
            && self.launcher.is_managed_app()
            && pid > 0
            && pid != std::process::id()
        {
            wait_for_pid_exit(pid).await;
        }
        let client = self.ensure_connected_locked(true).await?;
        if let Ok(Hp::PermissionsStatus(perms)) = client.request(Hr::PermissionsStatus).await {
            self.state.lock().await.last_permissions = Some(perms);
        }
        Ok(self.helper_status().await)
    }

    pub async fn helper_status(&self) -> HelperStatus {
        let g = self.state.lock().await;
        let running = g.active.as_ref().filter(|a| a.client.is_connected());
        let perms = g.last_permissions.as_ref();
        let staged_path = g
            .active
            .as_ref()
            .and_then(|a| a.staged_app.clone())
            .or_else(|| self.launcher.staged_app_path());
        HelperStatus {
            installed: self.launcher.installed(),
            staged: self.launcher.is_staged()
                || g.active.as_ref().is_some_and(|a| a.staged_app.is_some()),
            running: running.is_some(),
            bundle_id: perms.and_then(|p| p.bundle_id.clone()),
            bundle_path: perms
                .and_then(|p| p.bundle_path.clone())
                .or_else(|| staged_path.map(|p| p.to_string_lossy().into_owned())),
            pid: running.map(|a| a.client.helper_pid()),
            ad_hoc_signed: perms.and_then(|p| p.ad_hoc_signed),
            error: g.last_error.clone(),
        }
    }
}

#[async_trait]
impl DesktopDriver for HelperDesktopDriver {
    async fn permissions(&self) -> DrvRes<PermissionDiagnostics> {
        expect!(self, Hr::DriverPermissions, Hp::DriverPermissions(d) => d)
    }
    async fn list_apps(&self) -> DrvRes<Vec<NativeApp>> {
        expect!(self, Hr::ListApps, Hp::Apps(a) => a)
    }
    async fn list_windows(&self, id: &str) -> DrvRes<Vec<NativeWindow>> {
        expect!(self, Hr::ListWindows { app_id: Some(id.into()) }, Hp::Windows(w) => w)
    }
    async fn resolve_window(&self, window_id: u64) -> DrvRes<NativeWindow> {
        expect!(self, Hr::ResolveWindow { window_id }, Hp::Window(w) => w)
    }
    async fn observe_window(&self, id: u64, opt: ObserveOptions) -> DrvRes<WindowObservation> {
        expect!(self, Hr::observe_window(id, opt), Hp::Observation(o) => o)
    }
    async fn ax_action(&self, window_id: u64, s: &str, e: &str, a: AxAction) -> DrvRes<()> {
        let req = Hr::AxAction {
            window_id,
            snapshot_id: s.into(),
            element_id: e.into(),
            action: a,
        };
        expect!(self, req, Hp::Ack => ())
    }
    async fn pointer(&self, window_id: u64, action: PointerAction) -> DrvRes<()> {
        expect!(self, Hr::Pointer { window_id, action }, Hp::Ack => ())
    }
    async fn key(&self, window_id: u64, action: KeyAction) -> DrvRes<()> {
        expect!(self, Hr::Key { window_id, action }, Hp::Ack => ())
    }
    async fn paste(&self, window_id: u64, t: &str, options: PasteOptions) -> DrvRes<PasteResult> {
        let req = Hr::Paste {
            window_id,
            text: t.into(),
            options,
        };
        expect!(self, req, Hp::PasteResult(r) => r)
    }
    async fn activate_window(&self, window_id: u64) -> DrvRes<()> {
        expect!(self, Hr::ActivateWindow { window_id }, Hp::Ack => ())
    }
    async fn launch_app(&self, r: &str) -> DrvRes<NativeApp> {
        expect!(self, Hr::LaunchApp { bundle_or_name: r.into() }, Hp::App(a) => a)
    }
    async fn close_app(&self, id: &str) -> DrvRes<()> {
        expect!(self, Hr::CloseApp { app_id: id.into() }, Hp::Ack => ())
    }
    async fn list_displays(&self) -> DrvRes<Vec<NativeDisplay>> {
        expect!(self, Hr::ListDisplays, Hp::Displays(d) => d)
    }
    async fn capture_display(&self, display_id: Option<u32>) -> DrvRes<WindowScreenshot> {
        expect!(self, Hr::CaptureDisplay { display_id }, Hp::Screenshot(s) => s)
    }
    async fn capture_window(&self, window_id: u64) -> DrvRes<WindowScreenshot> {
        expect!(self, Hr::CaptureWindow { window_id }, Hp::Screenshot(s) => s)
    }
    async fn focused_element(&self, window_id: Option<u64>) -> DrvRes<Option<AxElement>> {
        expect!(self, Hr::FocusedElement { window_id }, Hp::FocusedElement(e) => e)
    }
    async fn stream_start(&self, display_id: Option<u32>, config: StreamConfig) -> DrvRes<u32> {
        let req = Hr::StreamStart { display_id, config };
        expect!(self, req, Hp::StreamStarted { display_id } => display_id)
    }

    async fn stream_stop(&self) -> DrvRes<()> {
        let Some(c) = self.running_client().await else {
            return Ok(());
        };
        let res = c.request(Hr::StreamStop).await;
        self.invalidate_if_disconnected(&c, res.as_ref().err())
            .await;
        match res? {
            Hp::Ack => Ok(()),
            o => Err(ComputerError::PlatformError(format!(
                "bad stream_stop: {o:?}"
            ))),
        }
    }

    fn stop_stream_sync(&self) {
        let state = Arc::clone(&self.state);
        if let Ok(h) = tokio::runtime::Handle::try_current() {
            h.spawn(async move {
                let c = {
                    let mut g = state.lock().await;
                    match g.active.as_ref() {
                        Some(a) if a.client.is_connected() => Some(Arc::clone(&a.client)),
                        Some(_) => {
                            g.active = None;
                            None
                        }
                        None => None,
                    }
                };
                if let Some(c) = c {
                    let _ = c.request(Hr::StreamStop).await;
                    if !c.is_connected() {
                        let mut g = state.lock().await;
                        if g.active
                            .as_ref()
                            .is_some_and(|a| Arc::ptr_eq(&a.client, &c))
                        {
                            g.active = None;
                        }
                    }
                }
            });
        }
    }

    async fn stream_latest(&self, since_seq: Option<u64>) -> DrvRes<Option<CapturedFrame>> {
        let Some(c) = self.running_client().await else {
            return Ok(None);
        };
        let res = c.request(Hr::StreamLatest { since_seq }).await;
        self.invalidate_if_disconnected(&c, res.as_ref().err())
            .await;
        match res? {
            Hp::StreamFrame(frame) => Ok(frame),
            o => Err(ComputerError::PlatformError(format!(
                "bad stream_latest: {o:?}"
            ))),
        }
    }
}

async fn wait_for_pid_exit(pid: u32) {
    let start = Instant::now();
    let mut signaled = false;
    loop {
        if !pid_alive(pid) {
            return;
        }
        let elapsed = start.elapsed();
        if elapsed >= RESTART_EXIT_TIMEOUT {
            return;
        }
        if !signaled && elapsed >= RESTART_SIGTERM_AFTER {
            signaled = true;
            // SAFETY: `pid` is a validated positive helper PID different from our own PID.
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGTERM);
            }
        }
        tokio::time::sleep(RESTART_POLL_INTERVAL).await;
    }
}

pub(super) fn pid_alive_from_kill(rc: libc::c_int, errno: Option<i32>) -> bool {
    rc == 0 || errno == Some(libc::EPERM)
}

pub(super) fn pid_alive(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    if pid <= 0 {
        return false;
    }
    // SAFETY: signal 0 only checks process existence without delivering a signal.
    let rc = unsafe { libc::kill(pid, 0) };
    let errno = (rc != 0)
        .then(|| std::io::Error::last_os_error().raw_os_error())
        .flatten();
    pid_alive_from_kill(rc, errno)
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) async fn terminate_pids_gracefully(pids: &[u32], grace: Duration) {
    let targets: Vec<libc::pid_t> = pids
        .iter()
        .filter_map(|&p| libc::pid_t::try_from(p).ok().filter(|&v| v > 0))
        .filter(|&p| p as u32 != std::process::id())
        .collect();
    if targets.is_empty() {
        return;
    }
    for &pid in &targets {
        // SAFETY: validated positive PID distinct from our own process.
        unsafe { libc::kill(pid, libc::SIGTERM) };
    }
    let deadline = Instant::now() + grace;
    while !targets.iter().all(|&pid| !pid_alive(pid as u32)) && Instant::now() < deadline {
        tokio::time::sleep(RESTART_POLL_INTERVAL).await;
    }
    for &pid in &targets {
        if pid_alive(pid as u32) {
            // SAFETY: validated positive PID distinct from our own process.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
    }
}
