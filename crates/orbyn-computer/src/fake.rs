use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use async_trait::async_trait;

use crate::DesktopDriver;
use crate::normalize::{
    denormalize_point, is_secure_role, make_element_id, make_snapshot_id, redact_element_value,
};
use crate::stream::{CapturedFrame, FrameRing, StreamConfig};
use crate::types::{
    AxAction, AxElement, AxTreeSnapshot, ComputerError, KeyAction, NativeApp, NativeDisplay,
    NativeWindow, ObserveOptions, OcrTextBox, PasteOptions, PasteResult, PermissionDiagnostics,
    PermissionStatus, PointerAction, WindowObservation, WindowScreenshot,
};

#[derive(Debug, Clone, PartialEq)]
pub enum RecordedAction {
    Ax {
        window_id: u64,
        snapshot_id: String,
        element_id: String,
        action: AxAction,
    },
    Pointer {
        window_id: u64,
        action: PointerAction,
    },
    Key {
        window_id: u64,
        action: KeyAction,
    },
    Paste {
        window_id: u64,
        text: String,
        options: PasteOptions,
    },
    ActivateWindow {
        window_id: u64,
    },
    LaunchApp {
        app_ref: String,
    },
    StreamStart {
        display_id: u32,
        config: StreamConfig,
    },
    StreamStop,
}

#[derive(Debug, Clone)]
pub struct FakeState {
    pub permissions: PermissionDiagnostics,
    pub apps: Vec<NativeApp>,
    pub windows: Vec<NativeWindow>,
    pub displays: Vec<NativeDisplay>,
    pub window_elements: HashMap<u64, Vec<AxElement>>,
    pub latest_snapshots: HashMap<u64, AxTreeSnapshot>,
    pub ocr_boxes: HashMap<u64, Vec<OcrTextBox>>,
    pub screenshots: HashMap<u64, WindowScreenshot>,
    pub display_screenshots: HashMap<u32, WindowScreenshot>,
    pub paste_outcome: PasteResult,
    pub recorded_actions: Vec<RecordedAction>,
    pub stream_active: bool,
    pub stream_display_id: Option<u32>,
    pub stream_ring: Option<FrameRing>,
}

impl Default for FakeState {
    fn default() -> Self {
        Self {
            permissions: PermissionDiagnostics {
                screen_recording: PermissionStatus::Granted,
                accessibility: PermissionStatus::Granted,
                input_monitoring: PermissionStatus::Granted,
                notes: Vec::new(),
            },
            apps: Vec::new(),
            windows: Vec::new(),
            displays: Vec::new(),
            window_elements: HashMap::new(),
            latest_snapshots: HashMap::new(),
            ocr_boxes: HashMap::new(),
            screenshots: HashMap::new(),
            display_screenshots: HashMap::new(),
            paste_outcome: PasteResult::Consumed { restored: true },
            recorded_actions: Vec::new(),
            stream_active: false,
            stream_display_id: None,
            stream_ring: None,
        }
    }
}

/// Deterministic in-memory [`DesktopDriver`] for unit and integration tests.
#[derive(Debug, Clone, Default)]
pub struct FakeDesktopDriver {
    state: Arc<Mutex<FakeState>>,
}

impl FakeDesktopDriver {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_state(state: FakeState) -> Self {
        Self {
            state: Arc::new(Mutex::new(state)),
        }
    }

    pub fn state_handle(&self) -> Arc<Mutex<FakeState>> {
        Arc::clone(&self.state)
    }

    pub fn set_permissions(&self, permissions: PermissionDiagnostics) {
        self.lock().permissions = permissions;
    }

    pub fn add_app(&self, app: NativeApp) {
        self.lock().apps.push(app);
    }

    pub fn add_window(&self, window: NativeWindow) {
        self.lock().windows.push(window);
    }

    pub fn add_display(&self, display: NativeDisplay) {
        self.lock().displays.push(display);
    }

    pub fn set_display_screenshot(&self, display_id: u32, screenshot: WindowScreenshot) {
        self.lock()
            .display_screenshots
            .insert(display_id, screenshot);
    }

    pub fn set_window_elements(&self, window_id: u64, elements: Vec<AxElement>) {
        self.lock().window_elements.insert(window_id, elements);
    }

    pub fn set_ocr_boxes(&self, window_id: u64, boxes: Vec<OcrTextBox>) {
        self.lock().ocr_boxes.insert(window_id, boxes);
    }

    pub fn set_screenshot(&self, window_id: u64, screenshot: WindowScreenshot) {
        self.lock().screenshots.insert(window_id, screenshot);
    }

    pub fn set_paste_outcome(&self, outcome: PasteResult) {
        self.lock().paste_outcome = outcome;
    }

    pub fn recorded_actions(&self) -> Vec<RecordedAction> {
        self.lock().recorded_actions.clone()
    }

    pub fn clear_recorded_actions(&self) {
        self.lock().recorded_actions.clear();
    }

    pub fn is_stream_active(&self) -> bool {
        self.lock().stream_active
    }

    pub fn push_stream_frame(&self, frame: CapturedFrame) -> Option<CapturedFrame> {
        let ring = self.lock().stream_ring.clone()?;
        ring.push_if_changed(frame)
    }

    fn lock(&self) -> MutexGuard<'_, FakeState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn validate_pointer_action(
    action: &PointerAction,
    bounds: crate::types::Rect,
) -> Result<(), ComputerError> {
    match action {
        PointerAction::Move { x, y }
        | PointerAction::Click { x, y, .. }
        | PointerAction::Down { x, y, .. }
        | PointerAction::Up { x, y, .. }
        | PointerAction::Scroll { x, y, .. } => {
            denormalize_point(*x, *y, bounds)?;
        }
        PointerAction::Drag {
            from_x,
            from_y,
            to_x,
            to_y,
            ..
        } => {
            denormalize_point(*from_x, *from_y, bounds)?;
            denormalize_point(*to_x, *to_y, bounds)?;
        }
    }
    Ok(())
}

#[async_trait]
impl DesktopDriver for FakeDesktopDriver {
    async fn permissions(&self) -> Result<PermissionDiagnostics, ComputerError> {
        Ok(self.lock().permissions.clone())
    }

    async fn list_apps(&self) -> Result<Vec<NativeApp>, ComputerError> {
        Ok(self.lock().apps.clone())
    }

    async fn list_windows(&self, app_id: &str) -> Result<Vec<NativeWindow>, ComputerError> {
        let state = self.lock();
        if !state.apps.iter().any(|app| app.id == app_id) {
            return Err(ComputerError::AppNotFound(app_id.to_string()));
        }
        Ok(state
            .windows
            .iter()
            .filter(|w| w.app_id == app_id)
            .cloned()
            .collect())
    }

    async fn resolve_window(&self, window_id: u64) -> Result<NativeWindow, ComputerError> {
        self.lock()
            .windows
            .iter()
            .find(|w| w.id == window_id)
            .cloned()
            .ok_or(ComputerError::WindowNotFound(window_id))
    }

    async fn focused_element(
        &self,
        window_id: Option<u64>,
    ) -> Result<Option<AxElement>, ComputerError> {
        let state = self.lock();
        let wid = window_id.or_else(|| state.windows.iter().find(|w| w.is_focused).map(|w| w.id));
        let el = wid.and_then(|id| state.window_elements.get(&id)?.iter().find(|e| e.focused));
        Ok(el.cloned().map(|mut el| {
            el.is_secure = el.is_secure
                || is_secure_role(&el.role)
                || el.subrole.as_deref().is_some_and(is_secure_role);
            el.value = None;
            el
        }))
    }

    async fn observe_window(
        &self,
        window_id: u64,
        options: ObserveOptions,
    ) -> Result<WindowObservation, ComputerError> {
        let mut state = self.lock();
        let window = state
            .windows
            .iter()
            .find(|w| w.id == window_id)
            .cloned()
            .ok_or(ComputerError::WindowNotFound(window_id))?;

        let snapshot_id = make_snapshot_id();
        let raw_elements = state
            .window_elements
            .get(&window_id)
            .cloned()
            .unwrap_or_default();

        let mut elements = Vec::new();
        let mut truncated = false;
        let mut max_depth_reached = 0usize;

        for raw in raw_elements {
            if raw.depth > options.max_depth {
                truncated = true;
                continue;
            }
            if elements.len() >= options.max_elements {
                truncated = true;
                break;
            }
            max_depth_reached = max_depth_reached.max(raw.depth);
            let is_secure = raw.is_secure || is_secure_role(&raw.role);
            let value = redact_element_value(&raw.role, is_secure, raw.value);
            let element_id = if raw.element_id.is_empty() {
                make_element_id(&snapshot_id, elements.len())
            } else {
                raw.element_id
            };
            elements.push(AxElement {
                element_id,
                role: raw.role,
                subrole: raw.subrole,
                title: raw.title,
                label: raw.label,
                value,
                bounds: raw.bounds,
                enabled: raw.enabled,
                focused: raw.focused,
                is_secure,
                actions: raw.actions,
                depth: raw.depth,
                children: raw.children,
            });
        }

        let snapshot = AxTreeSnapshot {
            snapshot_id,
            window_id,
            elements,
            truncated,
            max_depth_reached,
        };
        state.latest_snapshots.insert(window_id, snapshot.clone());

        let ocr = if options.include_ocr {
            state.ocr_boxes.get(&window_id).cloned().unwrap_or_default()
        } else {
            Vec::new()
        };
        let screenshot = if options.include_screenshot {
            state.screenshots.get(&window_id).cloned()
        } else {
            None
        };

        Ok(WindowObservation {
            window,
            snapshot,
            ocr,
            screenshot,
        })
    }

    async fn ax_action(
        &self,
        window_id: u64,
        snapshot_id: &str,
        element_id: &str,
        action: AxAction,
    ) -> Result<(), ComputerError> {
        let mut state = self.lock();
        if !state.windows.iter().any(|w| w.id == window_id) {
            return Err(ComputerError::WindowNotFound(window_id));
        }
        let latest =
            state
                .latest_snapshots
                .get(&window_id)
                .ok_or_else(|| ComputerError::StaleSnapshot {
                    window_id,
                    expected: "<none>".to_string(),
                    actual: snapshot_id.to_string(),
                })?;
        if latest.snapshot_id != snapshot_id {
            return Err(ComputerError::StaleSnapshot {
                window_id,
                expected: latest.snapshot_id.clone(),
                actual: snapshot_id.to_string(),
            });
        }
        if !latest.elements.iter().any(|el| el.element_id == element_id) {
            return Err(ComputerError::ElementNotFound {
                snapshot_id: snapshot_id.to_string(),
                element_id: element_id.to_string(),
            });
        }

        state.recorded_actions.push(RecordedAction::Ax {
            window_id,
            snapshot_id: snapshot_id.to_string(),
            element_id: element_id.to_string(),
            action,
        });
        Ok(())
    }

    async fn pointer(&self, window_id: u64, action: PointerAction) -> Result<(), ComputerError> {
        let mut state = self.lock();
        let bounds = state
            .windows
            .iter()
            .find(|w| w.id == window_id)
            .map(|w| w.bounds)
            .ok_or(ComputerError::WindowNotFound(window_id))?;
        validate_pointer_action(&action, bounds)?;
        state
            .recorded_actions
            .push(RecordedAction::Pointer { window_id, action });
        Ok(())
    }

    async fn key(&self, window_id: u64, action: KeyAction) -> Result<(), ComputerError> {
        let mut state = self.lock();
        if !state.windows.iter().any(|w| w.id == window_id) {
            return Err(ComputerError::WindowNotFound(window_id));
        }
        state
            .recorded_actions
            .push(RecordedAction::Key { window_id, action });
        Ok(())
    }

    async fn paste(
        &self,
        window_id: u64,
        text: &str,
        options: PasteOptions,
    ) -> Result<PasteResult, ComputerError> {
        let mut state = self.lock();
        if !state.windows.iter().any(|w| w.id == window_id) {
            return Err(ComputerError::WindowNotFound(window_id));
        }
        let outcome = state.paste_outcome.clone();
        state.recorded_actions.push(RecordedAction::Paste {
            window_id,
            text: text.to_string(),
            options,
        });
        Ok(outcome)
    }

    async fn activate_window(&self, window_id: u64) -> Result<(), ComputerError> {
        let mut state = self.lock();
        if !state.windows.iter().any(|w| w.id == window_id) {
            return Err(ComputerError::WindowNotFound(window_id));
        }
        for window in &mut state.windows {
            window.is_focused = window.id == window_id;
        }
        state
            .recorded_actions
            .push(RecordedAction::ActivateWindow { window_id });
        Ok(())
    }

    async fn launch_app(&self, app_ref: &str) -> Result<NativeApp, ComputerError> {
        let trimmed = app_ref.trim();
        if trimmed.is_empty() {
            return Err(ComputerError::InvalidInput(
                "app_ref must not be empty".to_string(),
            ));
        }
        let mut state = self.lock();
        state.recorded_actions.push(RecordedAction::LaunchApp {
            app_ref: trimmed.to_string(),
        });
        if let Some(idx) = state.apps.iter().position(|app| {
            app.id.eq_ignore_ascii_case(trimmed)
                || app
                    .bundle_id
                    .as_deref()
                    .is_some_and(|b| b.eq_ignore_ascii_case(trimmed))
                || app.name.eq_ignore_ascii_case(trimmed)
        }) {
            for (i, app) in state.apps.iter_mut().enumerate() {
                app.is_active = i == idx;
            }
            return Ok(state.apps[idx].clone());
        }
        let next_pid = state
            .apps
            .iter()
            .map(|app| app.pid)
            .max()
            .unwrap_or(5000)
            .saturating_add(1);
        for app in &mut state.apps {
            app.is_active = false;
        }
        let launched = NativeApp {
            id: trimmed.to_string(),
            name: trimmed.to_string(),
            pid: next_pid,
            bundle_id: trimmed.contains('.').then(|| trimmed.to_string()),
            icon_png: None,
            is_active: true,
        };
        state.apps.push(launched.clone());
        Ok(launched)
    }

    async fn list_displays(&self) -> Result<Vec<NativeDisplay>, ComputerError> {
        Ok(self.lock().displays.clone())
    }

    async fn capture_display(
        &self,
        display_id: Option<u32>,
    ) -> Result<WindowScreenshot, ComputerError> {
        let state = self.lock();
        let target_id = match display_id {
            Some(id) => {
                if !state.displays.iter().any(|d| d.id == id)
                    && !state.display_screenshots.contains_key(&id)
                {
                    return Err(ComputerError::PlatformError(format!(
                        "display not found: {id}"
                    )));
                }
                id
            }
            None => state
                .displays
                .iter()
                .find(|d| d.is_main)
                .or_else(|| state.displays.first())
                .map(|d| d.id)
                .or_else(|| state.display_screenshots.keys().copied().min())
                .ok_or_else(|| ComputerError::PlatformError("no displays available".to_string()))?,
        };
        if let Some(shot) = state.display_screenshots.get(&target_id) {
            return Ok(shot.clone());
        }
        let display = state
            .displays
            .iter()
            .find(|d| d.id == target_id)
            .ok_or_else(|| {
                ComputerError::PlatformError(format!("display not found: {target_id}"))
            })?;
        Ok(WindowScreenshot {
            png_bytes: vec![137, 80, 78, 71],
            width: display.bounds.width.max(1.0) as u32,
            height: display.bounds.height.max(1.0) as u32,
            scale_factor: display.scale_factor,
        })
    }

    async fn stream_start(
        &self,
        display_id: Option<u32>,
        config: StreamConfig,
    ) -> Result<u32, ComputerError> {
        let mut state = self.lock();
        let resolved_id = match display_id {
            Some(id) => id,
            None => state
                .displays
                .iter()
                .find(|d| d.is_main)
                .or_else(|| state.displays.first())
                .map(|d| d.id)
                .unwrap_or(1),
        };
        let sanitized = config.sanitized();
        state.stream_active = true;
        state.stream_display_id = Some(resolved_id);
        state.stream_ring = Some(FrameRing::new(
            sanitized.ring_capacity,
            sanitized.change_threshold,
        ));
        state.recorded_actions.push(RecordedAction::StreamStart {
            display_id: resolved_id,
            config: sanitized,
        });
        Ok(resolved_id)
    }

    async fn stream_stop(&self) -> Result<(), ComputerError> {
        self.stop_stream_sync();
        Ok(())
    }

    fn stop_stream_sync(&self) {
        let mut state = self.lock();
        if state.stream_active {
            state.recorded_actions.push(RecordedAction::StreamStop);
        }
        state.stream_active = false;
        state.stream_display_id = None;
        state.stream_ring = None;
    }

    async fn stream_latest(
        &self,
        since_seq: Option<u64>,
    ) -> Result<Option<CapturedFrame>, ComputerError> {
        let ring = self.lock().stream_ring.clone();
        let Some(ring) = ring else {
            return Ok(None);
        };
        Ok(match since_seq {
            Some(seq) => ring.latest_since(seq),
            None => ring.latest(),
        })
    }
}

#[cfg(test)]
#[path = "fake_tests.rs"]
mod tests;
