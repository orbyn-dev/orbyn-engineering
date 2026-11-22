//! Bounded Windows main-window chrome. The native frame remains until the product toolbar is ready.
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tauri::{AppHandle, Manager, WebviewWindow};

#[derive(Default)]
pub struct Chrome {
    enabled: AtomicBool,
    generation: AtomicU64,
    #[cfg(windows)]
    last_click: std::sync::Mutex<Option<(std::time::Instant, i32, i32)>>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    // Empty struct variants reject extra fields; Serde unit variants ignore them.
    Status {},
    Ready { generation: String },
    Release { generation: String },
    Minimize {},
    ToggleMaximize {},
    Close {},
    Drag {},
    ResetDrag {},
    SystemMenu {},
    AppMenu { x: f64, y: f64 },
}

#[derive(Clone, Serialize)]
pub struct State {
    supported: bool,
    enabled: bool,
    maximized: bool,
    fullscreen: bool,
    generation: String,
    snap_probe: serde_json::Value,
}

fn snapshot(window: &WebviewWindow) -> Result<State, &'static str> {
    Ok(State {
        snap_probe: native::probe_state(),
        generation: window
            .state::<Chrome>()
            .generation
            .load(Ordering::SeqCst)
            .to_string(),
        supported: cfg!(windows),
        enabled: window.state::<Chrome>().enabled.load(Ordering::SeqCst),
        maximized: window.is_maximized().map_err(|_| "unavailable")?,
        fullscreen: window.is_fullscreen().map_err(|_| "unavailable")?,
    })
}

fn anchor(
    x: f64,
    y: f64,
    zoom: f64,
    width: f64,
    height: f64,
) -> Result<tauri::LogicalPosition<f64>, &'static str> {
    if ![x, y, zoom, width, height].iter().all(|v| v.is_finite())
        || x < 0.0
        || y < 0.0
        || x > 1_000_000.0
        || y > 1_000_000.0
        || zoom <= 0.0
    {
        return Err("invalid_anchor");
    }
    Ok(tauri::LogicalPosition::new(
        (x * zoom).clamp(0.0, width.max(0.0)),
        (y * zoom).clamp(0.0, height.max(0.0)),
    ))
}

/// All checks and effects execute together on the UI thread, including the current document check.
fn execute(window: &WebviewWindow, request: Request) -> Result<State, &'static str> {
    crate::presence::require_caller(window).map_err(|_| "forbidden")?;
    if !cfg!(windows) {
        return snapshot(window);
    }
    let chrome = window.state::<Chrome>();
    match request {
        Request::Status {} => {}
        Request::Ready { generation } => {
            let current = chrome.generation.load(Ordering::SeqCst);
            if current == u64::MAX || generation != current.to_string() {
                return Err("stale_document");
            }
            native::prepare(window)?;
            if window.set_decorations(false).is_err() {
                native::uninstall();
                return Err("unavailable");
            }
            if window.hide_menu().is_err() {
                native::uninstall();
                let _ = window.set_decorations(true);
                return Err("unavailable");
            }
            chrome.enabled.store(true, Ordering::SeqCst);
            native::refresh(window);
        }
        Request::Release { generation } => {
            if generation != chrome.generation.load(Ordering::SeqCst).to_string() {
                return Err("stale_document");
            }
            restore(window);
        }
        request => {
            if !chrome.enabled.load(Ordering::SeqCst) {
                return Err("not_ready");
            }
            match request {
                Request::Minimize {} => window.minimize().map_err(|_| "unavailable")?,
                Request::ToggleMaximize {} => toggle_maximize(window)?,
                Request::Close {} => window.close().map_err(|_| "unavailable")?,
                Request::AppMenu { x, y } => {
                    let scale = window.scale_factor().map_err(|_| "unavailable")?;
                    let size = window
                        .inner_size()
                        .map_err(|_| "unavailable")?
                        .to_logical::<f64>(scale);
                    let zoom = *window
                        .state::<crate::menu::Zoom>()
                        .0
                        .lock()
                        .map_err(|_| "unavailable")?;
                    crate::menu::popup(window, anchor(x, y, zoom, size.width, size.height)?)?;
                }
                Request::Drag {} => native::drag(window)?,
                Request::ResetDrag {} => native::reset_drag(window),
                Request::SystemMenu {} => native::system_menu(window)?,
                Request::Status {} | Request::Ready { .. } | Request::Release { .. } => {
                    unreachable!()
                }
            }
        }
    }
    snapshot(window)
}

fn toggle_maximize(window: &WebviewWindow) -> Result<(), &'static str> {
    if window.is_fullscreen().map_err(|_| "unavailable")? {
        window.set_fullscreen(false).map_err(|_| "unavailable")
    } else if window.is_maximized().map_err(|_| "unavailable")? {
        window.unmaximize().map_err(|_| "unavailable")
    } else {
        window.maximize().map_err(|_| "unavailable")
    }
}

#[tauri::command]
pub async fn window_chrome(window: WebviewWindow, request: Request) -> Result<State, &'static str> {
    let (answer, reply) = std::sync::mpsc::sync_channel(1);
    let target = window.clone();
    window
        .run_on_main_thread(move || {
            let _ = answer.send(execute(&target, request));
        })
        .map_err(|_| "unavailable")?;
    tauri::async_runtime::spawn_blocking(move || reply.recv().map_err(|_| "unavailable"))
        .await
        .map_err(|_| "unavailable")?
        .and_then(|result| result)
}

/// A new document starts with real OS controls, even if its JavaScript never mounts.
pub fn restore(window: &WebviewWindow) {
    if !cfg!(windows) || window.label() != "main" {
        return;
    }
    native::uninstall();
    let chrome = window.state::<Chrome>();
    // An old product document cannot hide the native frame while its replacement is still loading.
    if chrome
        .generation
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |value| {
            value.checked_add(1)
        })
        .is_err()
    {
        eprintln!("window document generation exhausted");
    }
    if chrome.enabled.swap(false, Ordering::SeqCst) {
        let restored = window
            .set_decorations(true)
            .and_then(|_| window.show_menu());
        if restored.is_err() {
            eprintln!("could not restore native window frame");
        }
    }
    native::reset_drag(window);
}

/// Called on the native event-loop thread before the application exits.
pub fn shutdown() {
    native::uninstall();
}

pub fn notify(app: &AppHandle) {
    if !cfg!(windows) {
        return;
    }
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    if !window.state::<Chrome>().enabled.load(Ordering::SeqCst) {
        return;
    }
    native::refresh(&window);
    if let Ok(state) = snapshot(&window) {
        if let Ok(json) = serde_json::to_string(&state) {
            let _ = window.eval(format!(
                "window.dispatchEvent(new CustomEvent('orbyn-window-chrome', {{detail:{json}}}))"
            ));
        }
    }
}

#[cfg(windows)]
#[path = "window_chrome/windows.rs"]
mod native;

#[cfg(not(windows))]
mod native {
    use super::*;
    pub fn reset_drag(_: &WebviewWindow) {}
    pub fn prepare(_: &WebviewWindow) -> Result<(), &'static str> {
        Err("unsupported")
    }
    pub fn uninstall() {}
    pub fn refresh(_: &WebviewWindow) {}
    pub fn probe_state() -> serde_json::Value {
        serde_json::json!({ "installed": false })
    }
    pub fn drag(_: &WebviewWindow) -> Result<(), &'static str> {
        Err("unsupported")
    }
    pub fn system_menu(_: &WebviewWindow) -> Result<(), &'static str> {
        Err("unsupported")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn requests_are_closed_and_cannot_select_another_window() {
        for action in [
            "status",
            "minimize",
            "toggle_maximize",
            "close",
            "drag",
            "reset_drag",
            "system_menu",
        ] {
            let valid = serde_json::json!({ "action": action });
            assert!(serde_json::from_value::<Request>(valid).is_ok(), "{action}");
            let extra = serde_json::json!({ "action": action, "window": "preview-1" });
            assert!(
                serde_json::from_value::<Request>(extra).is_err(),
                "{action}"
            );
        }
        for raw in [
            r#"{"action":"close","window":"preview-1"}"#,
            r#"{"action":"eval","script":"test"}"#,
            r#"{"action":"ready","path":"test"}"#,
        ] {
            assert!(serde_json::from_str::<Request>(raw).is_err(), "{raw}");
        }
        assert!(matches!(
            serde_json::from_str::<Request>(r#"{"action":"close"}"#).unwrap(),
            Request::Close {}
        ));
    }
    #[test]
    fn popup_anchor_uses_webview_zoom_once_and_clamps_to_logical_client_bounds() {
        let position = anchor(100.0, 44.0, 1.5, 1000.0, 800.0).unwrap();
        assert_eq!((position.x, position.y), (150.0, 66.0));
        let edge = anchor(2000.0, 2000.0, 2.0, 720.0, 480.0).unwrap();
        assert_eq!((edge.x, edge.y), (720.0, 480.0));
        assert!(anchor(f64::NAN, 0.0, 1.0, 720.0, 480.0).is_err());
        assert!(anchor(-1.0, 0.0, 1.0, 720.0, 480.0).is_err());
    }
}
