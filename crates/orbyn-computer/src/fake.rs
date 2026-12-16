use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use async_trait::async_trait;

use crate::DesktopDriver;
use crate::normalize::{
    denormalize_point, is_secure_role, make_element_id, make_snapshot_id, redact_element_value,
};
use crate::types::{
    AxAction, AxElement, AxTreeSnapshot, ComputerError, KeyAction, NativeApp, NativeWindow,
    ObserveOptions, OcrTextBox, PasteOptions, PasteResult, PermissionDiagnostics, PermissionStatus,
    PointerAction, WindowObservation, WindowScreenshot,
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
}

#[derive(Debug, Clone)]
pub struct FakeState {
    pub permissions: PermissionDiagnostics,
    pub apps: Vec<NativeApp>,
    pub windows: Vec<NativeWindow>,
    pub window_elements: HashMap<u64, Vec<AxElement>>,
    pub latest_snapshots: HashMap<u64, AxTreeSnapshot>,
    pub ocr_boxes: HashMap<u64, Vec<OcrTextBox>>,
    pub screenshots: HashMap<u64, WindowScreenshot>,
    pub paste_outcome: PasteResult,
    pub recorded_actions: Vec<RecordedAction>,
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
            window_elements: HashMap::new(),
            latest_snapshots: HashMap::new(),
            ocr_boxes: HashMap::new(),
            screenshots: HashMap::new(),
            paste_outcome: PasteResult::Consumed { restored: true },
            recorded_actions: Vec::new(),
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{KeyModifier, NormalizedRect, PointerButton, Rect};

    fn sample_element(role: &str, value: Option<&str>, depth: usize, is_secure: bool) -> AxElement {
        AxElement {
            element_id: String::new(),
            role: role.to_string(),
            subrole: None,
            title: Some(format!("{role}-{depth}")),
            label: None,
            value: value.map(ToString::to_string),
            bounds: Some(NormalizedRect::new(10.0, 20.0, 100.0, 40.0)),
            enabled: true,
            focused: false,
            is_secure,
            actions: vec!["AXPress".to_string()],
            depth,
            children: Vec::new(),
        }
    }

    fn seeded_driver() -> FakeDesktopDriver {
        let driver = FakeDesktopDriver::new();
        driver.add_app(NativeApp {
            id: "com.example.app".to_string(),
            name: "Example".to_string(),
            pid: 4242,
            bundle_id: Some("com.example.app".to_string()),
            icon_png: None,
            is_active: true,
        });
        driver.add_window(NativeWindow {
            id: 101,
            app_id: "com.example.app".to_string(),
            pid: 4242,
            title: "Main".to_string(),
            bounds: Rect::new(0.0, 0.0, 1200.0, 800.0),
            is_focused: false,
            is_minimized: false,
        });
        driver.set_ocr_boxes(
            101,
            vec![OcrTextBox {
                text: "Sign In".to_string(),
                bounds: NormalizedRect::new(100.0, 200.0, 80.0, 30.0),
                confidence: 0.99,
            }],
        );
        driver.set_screenshot(
            101,
            WindowScreenshot {
                png_bytes: vec![1, 2, 3],
                width: 1200,
                height: 800,
                scale_factor: 2.0,
            },
        );
        driver
    }

    #[tokio::test]
    async fn observe_enforces_limits_and_redacts_secure_fields() {
        let driver = seeded_driver();
        driver.set_window_elements(
            101,
            vec![
                sample_element("AXTextField", Some("alice"), 0, false),
                sample_element("AXSecureTextField", Some("top-secret"), 1, false),
                sample_element("AXButton", Some("Submit"), 2, true),
                sample_element("AXStaticText", Some("deep"), 5, false),
            ],
        );

        let obs = driver
            .observe_window(
                101,
                ObserveOptions {
                    max_elements: 2,
                    max_depth: 3,
                    include_screenshot: true,
                    include_ocr: true,
                },
            )
            .await
            .expect("observe window");

        assert!(obs.snapshot.truncated);
        assert_eq!(obs.snapshot.elements.len(), 2);
        assert_eq!(obs.snapshot.max_depth_reached, 1);
        assert_eq!(obs.snapshot.elements[0].value.as_deref(), Some("alice"));
        assert!(!obs.snapshot.elements[0].is_secure);
        assert_eq!(obs.snapshot.elements[1].value, None);
        assert!(obs.snapshot.elements[1].is_secure);
        assert_eq!(obs.ocr.len(), 1);
        assert!(obs.screenshot.is_some());
    }

    #[tokio::test]
    async fn ax_action_rejects_stale_snapshots_and_unknown_elements() {
        let driver = seeded_driver();
        driver.set_window_elements(101, vec![sample_element("AXButton", None, 0, false)]);

        let first = driver
            .observe_window(101, ObserveOptions::default())
            .await
            .expect("first observe");
        let second = driver
            .observe_window(101, ObserveOptions::default())
            .await
            .expect("second observe");

        let stale = driver
            .ax_action(
                101,
                &first.snapshot.snapshot_id,
                &first.snapshot.elements[0].element_id,
                AxAction::Press,
            )
            .await;
        assert!(matches!(stale, Err(ComputerError::StaleSnapshot { .. })));

        let missing = driver
            .ax_action(
                101,
                &second.snapshot.snapshot_id,
                "missing",
                AxAction::Press,
            )
            .await;
        assert!(matches!(
            missing,
            Err(ComputerError::ElementNotFound { .. })
        ));

        driver
            .ax_action(
                101,
                &second.snapshot.snapshot_id,
                &second.snapshot.elements[0].element_id,
                AxAction::Press,
            )
            .await
            .expect("fresh ax action succeeds");
        assert_eq!(driver.recorded_actions().len(), 1);
    }

    #[tokio::test]
    async fn pointer_key_paste_and_activate_record_actions_and_validate() {
        let driver = seeded_driver();
        driver.set_paste_outcome(PasteResult::PasteNotConsumed {
            restored: true,
            reason: "timed out waiting for target app read".to_string(),
        });

        let bad_click = driver
            .pointer(
                101,
                PointerAction::Click {
                    x: 1001.0,
                    y: 500.0,
                    button: PointerButton::Left,
                    click_count: 1,
                },
            )
            .await;
        assert!(matches!(
            bad_click,
            Err(ComputerError::InvalidCoordinates(_))
        ));

        driver
            .pointer(101, PointerAction::Move { x: 500.0, y: 250.0 })
            .await
            .expect("valid move");
        driver
            .key(
                101,
                KeyAction::Press {
                    key: "Enter".to_string(),
                    modifiers: vec![KeyModifier::Meta],
                },
            )
            .await
            .expect("key press");
        let paste_res = driver
            .paste(101, "hello", PasteOptions::default())
            .await
            .expect("paste");
        assert!(matches!(
            paste_res,
            PasteResult::PasteNotConsumed { restored: true, .. }
        ));
        driver.activate_window(101).await.expect("activate");

        let windows = driver
            .list_windows("com.example.app")
            .await
            .expect("windows");
        assert!(windows[0].is_focused);
        assert_eq!(driver.resolve_window(101).await.expect("resolve").id, 101);
        assert!(matches!(
            driver.resolve_window(999).await,
            Err(ComputerError::WindowNotFound(999))
        ));
        assert_eq!(driver.recorded_actions().len(), 4);
    }
}
