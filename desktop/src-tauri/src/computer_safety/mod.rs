//! Computer Use physical input safety monitor, held-key release, panic-stop, and
//! floating macOS System Settings permission guide.

mod commands;
pub mod drag_companion;
#[cfg(target_os = "macos")]
pub mod drag_companion_macos;
pub mod held_keys;
#[cfg(target_os = "macos")]
mod hooks_macos;
#[cfg(windows)]
mod hooks_windows;
pub mod permissions_guide;
#[cfg(target_os = "macos")]
mod permissions_macos;
pub mod preview_emitter;
pub mod state;

use serde::Deserialize;
use serde_json::json;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tauri::ipc::{InvokeBody, Request};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

pub use self::commands::*;
pub use self::drag_companion::DragCompanionController;
pub use self::held_keys::{
    HeldInputRelease, HeldKey, KeyReleaseDispatcher, PlatformKeyReleaseDispatcher,
};
pub use self::permissions_guide::{PermissionPane, PermissionsGuide, PermissionsGuideStatus};
pub use self::preview_emitter::PreviewEmitter;
pub use self::state::{
    ExecutionPhase, PhysicalInputMonitorState, PointerPos, SafetyEvent, SafetyStatus,
};

/// Tauri event emitted when physical human input pauses Computer Use.
pub const EVENT_PAUSED_BY_HUMAN: &str = "computer:paused_by_human";

/// Tauri event emitted on single `Esc` to interrupt the current active action.
pub const EVENT_INTERRUPTED: &str = "computer:interrupted";

/// Tauri event emitted on double `Esc` (within `1000ms`) or explicit panic-stop.
pub const EVENT_ABORTED: &str = "computer:aborted";

const FORBIDDEN: &str = "forbidden";
const INVALID_ARGS: &str = "invalid_args";

/// Optional backwards-compatible payload accepted by `computer_safety_start`.
#[derive(Debug, Default, Deserialize, PartialEq)]
pub struct SafetyStartArgs {
    #[serde(default, alias = "initialAnchor")]
    pub initial_anchor: Option<PointerPos>,
    #[serde(default, alias = "pointerPause")]
    pub pointer_pause: Option<bool>,
    #[serde(default, alias = "doubleEscAbort")]
    pub double_esc_abort: Option<bool>,
}

/// Partial runtime toggle update accepted by `computer_safety_configure`.
#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
pub struct SafetyConfigUpdate {
    #[serde(default, alias = "pointerPause")]
    pub pointer_pause: Option<bool>,
    #[serde(default, alias = "doubleEscAbort")]
    pub double_esc_abort: Option<bool>,
}

pub(super) fn parse_optional_body<T: Default + serde::de::DeserializeOwned>(
    body: &InvokeBody,
) -> Result<T, &'static str> {
    match body {
        InvokeBody::Json(value) if value.is_null() => Ok(T::default()),
        InvokeBody::Json(value) => serde_json::from_value(value.clone()).map_err(|_| INVALID_ARGS),
        InvokeBody::Raw(bytes) if bytes.is_empty() => Ok(T::default()),
        InvokeBody::Raw(_) => Err(INVALID_ARGS),
    }
}

#[cfg(target_os = "macos")]
type PlatformHook = hooks_macos::MacInputHook;

#[cfg(windows)]
type PlatformHook = hooks_windows::WinInputHook;

#[cfg(not(any(target_os = "macos", windows)))]
struct PlatformHook;

#[cfg(not(any(target_os = "macos", windows)))]
impl PlatformHook {
    fn start(
        _state: Arc<Mutex<PhysicalInputMonitorState>>,
        _clock: Arc<Instant>,
        _on_event: Arc<dyn Fn(SafetyEvent) + Send + Sync>,
    ) -> Result<Option<Self>, String> {
        Ok(None)
    }

    fn stop(&self) {}
}

/// Managed Tauri state for Computer Use safety hooks, held-key tracking, permission polling,
/// native macOS drag-to-grant companion, and Awake/Asleep preview thumbnail emitter.
pub struct ComputerSafety {
    clock: Arc<Instant>,
    generation: Arc<AtomicU64>,
    state: Arc<Mutex<PhysicalInputMonitorState>>,
    held: Arc<HeldInputRelease>,
    key_release: Arc<dyn KeyReleaseDispatcher>,
    hooks: Arc<Mutex<Option<PlatformHook>>>,
    permissions: PermissionsGuide,
    drag_companion: DragCompanionController,
    preview: Arc<PreviewEmitter>,
    safety_preview_held: Arc<AtomicBool>,
}

impl Default for ComputerSafety {
    fn default() -> Self {
        Self::with_key_release_dispatcher(Arc::new(PlatformKeyReleaseDispatcher))
    }
}

impl ComputerSafety {
    pub(super) fn with_key_release_dispatcher(key_release: Arc<dyn KeyReleaseDispatcher>) -> Self {
        Self {
            clock: Arc::new(Instant::now()),
            generation: Arc::new(AtomicU64::new(0)),
            state: Arc::new(Mutex::new(PhysicalInputMonitorState::new())),
            held: Arc::new(HeldInputRelease::default()),
            key_release,
            hooks: Arc::new(Mutex::new(None)),
            permissions: PermissionsGuide::default(),
            drag_companion: DragCompanionController::default(),
            preview: Arc::new(PreviewEmitter::default()),
            safety_preview_held: Arc::new(AtomicBool::new(false)),
        }
    }
    /// Monotonic milliseconds since this safety monitor was created (shared with OS hooks).
    #[allow(dead_code)] // Integration API invoked by the Computer Use input driver.
    pub fn elapsed_ms(&self) -> u64 {
        self.clock.elapsed().as_millis() as u64
    }

    /// Records a synthetic pointer move using the same monotonic clock as the native OS hooks.
    #[allow(dead_code)] // Integration API invoked by the Computer Use input driver.
    pub fn record_synthetic_pointer(&self, pos: PointerPos) {
        let now_ms = self.elapsed_ms();
        if let Ok(mut guard) = self.state.lock() {
            guard.record_synthetic_pointer(pos, now_ms);
        }
    }

    /// Records a synthetic key press and marks the key down until released or aborted.
    #[allow(dead_code)] // Integration API invoked by the Computer Use input driver.
    pub fn record_synthetic_key(&self, key_code: u16) {
        let now_ms = self.elapsed_ms();
        if let Ok(mut guard) = self.state.lock() {
            guard.record_synthetic_key(key_code, now_ms);
        }
        self.held
            .mark_down(HeldKey::from_platform_key_code(key_code));
    }

    /// Clears a synthetic key tracked by `record_synthetic_key` once its key-up completes.
    #[allow(dead_code)] // Integration API invoked by the Computer Use input driver.
    pub fn release_synthetic_key(&self, key_code: u16) {
        self.held.mark_up(HeldKey::from_platform_key_code(key_code));
    }

    /// Marks a modifier or key as currently held down by Computer Use.
    #[allow(dead_code)] // Integration API invoked by the Computer Use input driver.
    pub fn mark_key_down(&self, key: HeldKey) {
        self.held.mark_down(key);
    }

    /// Marks a previously held modifier or key as released normally.
    #[allow(dead_code)] // Integration API invoked by the Computer Use input driver.
    pub fn mark_key_up(&self, key: HeldKey) {
        self.held.mark_up(key);
    }

    /// Configures whether non-synthetic external key presses pause execution.
    #[allow(dead_code)] // Integration API configured by the Computer Use driver.
    pub fn set_pause_on_external_key(&self, enabled: bool) {
        if let Ok(mut guard) = self.state.lock() {
            guard.set_pause_on_external_key(enabled);
        }
    }

    /// Updates `pointer_pause` and/or `double_esc_abort` toggles (applies immediately if running
    /// and persists for subsequent runs).
    pub fn configure(
        &self,
        pointer_pause: Option<bool>,
        double_esc_abort: Option<bool>,
    ) -> SafetyStatus {
        if let Ok(mut guard) = self.state.lock() {
            if let Some(enabled) = pointer_pause {
                guard.set_pointer_pause(enabled);
            }
            if let Some(enabled) = double_esc_abort {
                guard.set_double_esc_abort(enabled);
            }
        }
        self.status()
    }

    /// Starts monitoring physical input for an active Computer Use run.
    pub fn start(&self, app: &AppHandle, initial_anchor: Option<PointerPos>) -> SafetyStatus {
        let run_gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.stop_hooks();
        if let Ok(mut guard) = self.state.lock() {
            guard.start(initial_anchor);
        }

        let app_handle = app.clone();
        let held = Arc::clone(&self.held);
        let key_release = Arc::clone(&self.key_release);
        let hooks = Arc::clone(&self.hooks);
        let generation = Arc::clone(&self.generation);
        let preview = Arc::clone(&self.preview);
        let safety_preview_held = Arc::clone(&self.safety_preview_held);
        if !self.safety_preview_held.swap(true, Ordering::SeqCst) {
            let _ = self.preview.acquire(app.clone());
        }
        let on_event: Arc<dyn Fn(SafetyEvent) + Send + Sync> = Arc::new(move |event| {
            handle_safety_event(
                &app_handle,
                &held,
                key_release.as_ref(),
                &hooks,
                &preview,
                &safety_preview_held,
                &generation,
                run_gen,
                event,
            );
        });

        #[cfg(windows)]
        let started = hooks_windows::WinInputHook::start(
            Arc::clone(&self.state),
            Arc::clone(&self.held),
            Arc::clone(&self.clock),
            on_event,
        );
        #[cfg(not(windows))]
        let started =
            PlatformHook::start(Arc::clone(&self.state), Arc::clone(&self.clock), on_event);
        if let Ok(Some(handle)) = started
            && let Ok(mut slot) = self.hooks.lock()
        {
            *slot = Some(handle);
        }

        self.status()
    }

    /// Stops monitoring physical input and emits an Asleep preview frame when an `AppHandle` is present.
    pub fn stop_with_app(&self, app: Option<&AppHandle>) -> SafetyStatus {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.stop_hooks();
        self.held.release_all(self.key_release.as_ref());
        if self.safety_preview_held.swap(false, Ordering::SeqCst) {
            let _ = self.preview.release(app);
        }
        if let Ok(mut guard) = self.state.lock() {
            guard.stop();
        }
        self.status()
    }

    /// Immediate panic-stop: aborts state, unhooks native hooks, releases all held keys,
    /// stops live preview capture, clears & hides `DesktopDrawingOverlay`, and emits `"computer:aborted"`.
    pub fn panic_stop(&self, app: &AppHandle) -> SafetyStatus {
        self.panic_stop_inner(Some(app))
    }

    pub(super) fn panic_stop_inner(&self, app: Option<&AppHandle>) -> SafetyStatus {
        self.generation.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut guard) = self.state.lock() {
            guard.force_abort();
        }
        self.stop_hooks();
        self.held.release_all(self.key_release.as_ref());
        self.safety_preview_held.store(false, Ordering::SeqCst);
        let _ = self.preview.force_sleep(app);
        if let Some(app) = app {
            crate::computer_overlay::clear_and_hide(app);
            emit_safety_event(app, EVENT_ABORTED, json!({}));
        }
        self.status()
    }

    /// Returns the current safety monitor status.
    pub fn status(&self) -> SafetyStatus {
        let (phase, pointer_pause, double_esc_abort, last_message) = self
            .state
            .lock()
            .map(|guard| {
                (
                    guard.phase(),
                    guard.pointer_pause(),
                    guard.double_esc_abort(),
                    guard.last_message().map(str::to_owned),
                )
            })
            .unwrap_or((ExecutionPhase::Idle, true, true, None));
        let hooks_active = self
            .hooks
            .lock()
            .map(|guard| guard.is_some())
            .unwrap_or(false);
        SafetyStatus {
            phase,
            hooks_active,
            held_key_count: self.held.count(),
            pointer_pause,
            double_esc_abort,
            last_message,
        }
    }

    /// Accesses the managed `PermissionsGuide`.
    pub fn permissions(&self) -> &PermissionsGuide {
        &self.permissions
    }

    /// Accesses the managed native macOS `DragCompanionController`.
    pub fn drag_companion(&self) -> &DragCompanionController {
        &self.drag_companion
    }

    /// Accesses the managed refcounted `PreviewEmitter`.
    pub fn preview(&self) -> &PreviewEmitter {
        &self.preview
    }

    fn stop_hooks(&self) {
        let hook = self.hooks.lock().ok().and_then(|mut slot| slot.take());
        if let Some(hook) = hook {
            hook.stop();
        }
    }
}

fn emit_safety_event(app: &AppHandle, event: &str, payload: serde_json::Value) {
    let _ = app.emit_to("main", event, payload.clone());
    let _ = app.emit_to(crate::live_pill::LIVE_PILL_WINDOW, event, payload);
}

#[allow(clippy::too_many_arguments)]
fn handle_safety_event(
    app: &AppHandle,
    held: &HeldInputRelease,
    key_release: &dyn KeyReleaseDispatcher,
    hooks: &Mutex<Option<PlatformHook>>,
    preview: &PreviewEmitter,
    safety_preview_held: &AtomicBool,
    generation: &AtomicU64,
    run_gen: u64,
    event: SafetyEvent,
) {
    // Ignore stale events from a stopped or superseded run.
    if generation.load(Ordering::SeqCst) != run_gen {
        return;
    }
    match event {
        SafetyEvent::PausedByHuman { message } => {
            held.release_all(key_release);
            if generation.load(Ordering::SeqCst) == run_gen
                && let Ok(mut slot) = hooks.lock()
                && let Some(hook) = slot.take()
            {
                drop(slot);
                hook.stop();
            }
            if generation.load(Ordering::SeqCst) == run_gen
                && safety_preview_held.swap(false, Ordering::SeqCst)
            {
                let _ = preview.release(Some(app));
            }
            emit_safety_event(app, EVENT_PAUSED_BY_HUMAN, json!({ "message": message }));
        }
        SafetyEvent::Interrupted => {
            emit_safety_event(app, EVENT_INTERRUPTED, json!({}));
        }
        SafetyEvent::Aborted => {
            held.release_all(key_release);
            if generation.load(Ordering::SeqCst) == run_gen
                && let Ok(mut slot) = hooks.lock()
                && let Some(hook) = slot.take()
            {
                drop(slot);
                hook.stop();
            }
            if generation.load(Ordering::SeqCst) == run_gen {
                safety_preview_held.store(false, Ordering::SeqCst);
                let _ = preview.force_sleep(Some(app));
            }
            crate::computer_overlay::clear_and_hide(app);
            emit_safety_event(app, EVENT_ABORTED, json!({}));
        }
    }
}

/// Refreshes shell facts and emits fresh permission & TCC status to the main window on focus.
pub fn on_focus(app: &AppHandle) {
    crate::system::report(app);
    if let Some(safety) = app.try_state::<ComputerSafety>() {
        let status = safety.permissions().status();
        let _ = app.emit_to(
            "main",
            permissions_guide::EVENT_PERMISSIONS_UPDATED,
            &status,
        );
        let tcc_status = safety.drag_companion().status_for_app(app);
        preview_emitter::invalidate_permission_cache();
        let _ = app.emit_to("main", drag_companion::EVENT_TCC_UPDATED, &tcc_status);
    }
}

/// Clean shutdown called on `RunEvent::Exit` to unhook input monitors, release any held keys,
/// stop permission polling, close the drag companion, force preview Asleep, and destroy the drawing overlay.
pub fn shutdown(app: &AppHandle) {
    if let Some(safety) = app.try_state::<ComputerSafety>() {
        safety.permissions().stop_poll();
        let _ = safety.drag_companion().close(Some(app));
        let _ = safety.preview().force_sleep(Some(app));
        let _ = safety.stop_with_app(Some(app));
    }
    crate::computer_overlay::shutdown(app);
}

pub(super) fn require_caller(window: &WebviewWindow) -> Result<(), &'static str> {
    crate::presence::require_caller(window).map_err(|_| FORBIDDEN)
}

fn require_safety_surface_caller(window: &WebviewWindow) -> Result<(), &'static str> {
    let url = window.url().map_err(|_| FORBIDDEN)?;
    if crate::desktop_origin::is_live_pill_caller(window.label(), &url) {
        Ok(())
    } else {
        Err(FORBIDDEN)
    }
}

#[tauri::command]
pub fn computer_safety_start(
    app: AppHandle,
    window: WebviewWindow,
    safety: State<'_, ComputerSafety>,
    request: Request<'_>,
) -> Result<SafetyStatus, &'static str> {
    require_caller(&window)?;
    let args: SafetyStartArgs = parse_optional_body(request.body())?;
    if args.pointer_pause.is_some() || args.double_esc_abort.is_some() {
        let _ = safety.configure(args.pointer_pause, args.double_esc_abort);
    }
    Ok(safety.start(&app, args.initial_anchor))
}

#[tauri::command]
pub fn computer_safety_configure(
    window: WebviewWindow,
    safety: State<'_, ComputerSafety>,
    request: Request<'_>,
) -> Result<SafetyStatus, &'static str> {
    require_caller(&window)?;
    let args: SafetyConfigUpdate = parse_optional_body(request.body())?;
    Ok(safety.configure(args.pointer_pause, args.double_esc_abort))
}

#[tauri::command]
pub fn computer_safety_stop(
    app: AppHandle,
    window: WebviewWindow,
    safety: State<'_, ComputerSafety>,
) -> Result<SafetyStatus, &'static str> {
    require_safety_surface_caller(&window)?;
    Ok(safety.stop_with_app(Some(&app)))
}

#[tauri::command]
pub fn computer_safety_status(
    window: WebviewWindow,
    safety: State<'_, ComputerSafety>,
) -> Result<SafetyStatus, &'static str> {
    require_safety_surface_caller(&window)?;
    Ok(safety.status())
}

#[tauri::command]
pub fn computer_safety_panic_stop(
    app: AppHandle,
    window: WebviewWindow,
    safety: State<'_, ComputerSafety>,
) -> Result<SafetyStatus, &'static str> {
    require_safety_surface_caller(&window)?;
    Ok(safety.panic_stop(&app))
}

#[tauri::command]
pub fn computer_permissions_status(
    window: WebviewWindow,
    safety: State<'_, ComputerSafety>,
) -> Result<PermissionsGuideStatus, &'static str> {
    require_caller(&window)?;
    Ok(safety.permissions().status())
}

#[tauri::command]
pub async fn computer_permissions_open_pane(
    window: WebviewWindow,
    pane: PermissionPane,
) -> Result<(), String> {
    require_caller(&window).map_err(str::to_owned)?;
    tauri::async_runtime::spawn_blocking(move || PermissionsGuide::open_pane(pane))
        .await
        .map_err(|error| format!("Failed to open System Settings: {error}"))?
}

#[tauri::command]
pub fn computer_permissions_start_poll(
    app: AppHandle,
    window: WebviewWindow,
    safety: State<'_, ComputerSafety>,
    panes: Option<Vec<PermissionPane>>,
) -> Result<PermissionsGuideStatus, &'static str> {
    require_caller(&window)?;
    Ok(safety
        .permissions()
        .start_poll(app, panes.unwrap_or_else(|| PermissionPane::ALL.to_vec())))
}

#[tauri::command]
pub fn computer_permissions_stop_poll(
    window: WebviewWindow,
    safety: State<'_, ComputerSafety>,
) -> Result<PermissionsGuideStatus, &'static str> {
    require_caller(&window)?;
    safety.permissions().stop_poll();
    Ok(safety.permissions().status())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_and_configure_args_accept_empty_snake_and_camel_case() {
        let empty: SafetyStartArgs = parse_optional_body(&InvokeBody::Json(json!({}))).unwrap();
        assert_eq!(empty, SafetyStartArgs::default());

        let null_body: SafetyStartArgs =
            parse_optional_body(&InvokeBody::Json(serde_json::Value::Null)).unwrap();
        assert_eq!(null_body, SafetyStartArgs::default());

        let snake: SafetyStartArgs = parse_optional_body(&InvokeBody::Json(json!({
            "initial_anchor": { "x": 12.0, "y": 34.0 },
            "pointer_pause": false,
            "double_esc_abort": true,
        })))
        .unwrap();
        assert_eq!(snake.initial_anchor, Some(PointerPos { x: 12.0, y: 34.0 }));
        assert_eq!(snake.pointer_pause, Some(false));
        assert_eq!(snake.double_esc_abort, Some(true));

        let camel: SafetyConfigUpdate = parse_optional_body(&InvokeBody::Json(json!({
            "pointerPause": false,
            "doubleEscAbort": false,
        })))
        .unwrap();
        assert_eq!(camel.pointer_pause, Some(false));
        assert_eq!(camel.double_esc_abort, Some(false));

        let safety = ComputerSafety::default();
        assert!(safety.status().pointer_pause);
        assert!(safety.status().double_esc_abort);
        let updated = safety.configure(Some(false), Some(false));
        assert!(!updated.pointer_pause);
        assert!(!updated.double_esc_abort);
    }
}
