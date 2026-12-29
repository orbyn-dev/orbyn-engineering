//! The prompt is a short-lived view of a single capture session owned by main.
//! It has no service URL, workspace token, capture command or general navigation.
mod anchor;
use anchor::Anchor;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::{Arc, Mutex};
use tauri::ipc::{Channel, JavaScriptChannelId};
use tauri::webview::{NewWindowResponse, WebviewWindowBuilder};
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow};
use url::Url;

const PANEL: &str = "point-chat";
const UNAVAILABLE: &str = "point_chat_unavailable";
const FORBIDDEN: &str = "forbidden";

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    Show { anchor: Option<Anchor> },
    Hide,
    Update { view: Value },
    Close { reveal: bool },
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Ready,
    Add,
    Replace { index: usize },
    Text { enabled: bool },
    Discard,
    Remove { index: usize },
    Preview { index: usize },
    Choose { index: usize },
    Draft { prompt: String },
    Send { prompt: String },
    Cancel,
    OpenThread,
    OpenSettings,
    Retry,
    Collapse,
    Expand,
    Resize { height: u32 },
}

struct Session {
    // Desired content height survives hide/show and temporary screen clamping.
    height: u32,
    #[cfg(target_os = "macos")]
    placement: Option<(Anchor, Anchor)>,
    id: Arc<str>,
    actions: Channel<Value>,
    views: Option<Channel<Value>>,
}

#[derive(Default)]
pub struct PanelOwner(Mutex<Option<Session>>);

impl PanelOwner {
    fn bind(&self, session: &str, actions: Channel<Value>) -> Result<Arc<str>, &'static str> {
        let id = Arc::<str>::from(session);
        *self.0.lock().map_err(|_| UNAVAILABLE)? = Some(Session {
            height: 228,
            #[cfg(target_os = "macos")]
            placement: None,
            id: id.clone(),
            actions,
            views: None,
        });
        Ok(id)
    }

    fn with<T>(&self, session: &str, f: impl FnOnce(&mut Session) -> T) -> Result<T, &'static str> {
        let mut owner = self.0.lock().map_err(|_| UNAVAILABLE)?;
        owner
            .as_mut()
            .filter(|current| &*current.id == session)
            .map(f)
            .ok_or(FORBIDDEN)
    }

    fn height(&self, session: &str, measured: Option<u32>) -> Result<u32, &'static str> {
        self.with(session, |owner| {
            if let Some(height) = measured {
                owner.height = height.clamp(64, 680);
            }
            owner.height
        })
    }

    fn allows_action(&self, label: &str, url: &Url, session: &str) -> bool {
        self.with(session, |_| ()).is_ok() && matches_panel(label, url, session)
    }

    fn release(&self, id: &Arc<str>) {
        // A delayed Destroyed can arrive after a retry with the same session.
        if let Ok(mut owner) = self.0.lock()
            && owner
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(&current.id, id))
        {
            *owner = None;
        }
    }
}

fn valid_session(session: &str) -> bool {
    (16..=64).contains(&session.len())
        && session
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
}

fn matches_panel(label: &str, url: &Url, session: &str) -> bool {
    label == PANEL
        && valid_session(session)
        && crate::desktop_origin::is_application(url)
        && url.query().is_none()
        && url.fragment().and_then(|s| s.strip_prefix("/point-chat/")) == Some(session)
}

// Global physical coordinates can be negative on secondary displays. Prefer
// the side away from the pointer and clamp the entire prompt to the work area.
fn placement(start: f64, span: f64, pointer: f64, wanted: f64, margin: f64) -> (f64, f64) {
    let pad = margin.min((span - 1.).max(0.) / 2.);
    let size = wanted.min((span - 2. * pad).max(1.));
    let after = pointer + pad;
    let end = start + span - pad - size;
    let pos = if after <= end {
        after
    } else {
        pointer - size - pad
    };
    (pos.max(start + pad).min(end), size)
}

fn position(window: &WebviewWindow, height: u32, initial: bool) -> Result<(), &'static str> {
    let cursor = window.cursor_position().map_err(|_| UNAVAILABLE)?;
    let (x, y) = if initial {
        (cursor.x, cursor.y)
    } else {
        let pos = window.outer_position().map_err(|_| UNAVAILABLE)?;
        (f64::from(pos.x), f64::from(pos.y))
    };
    let screen = window
        .monitor_from_point(x, y)
        .map_err(|_| UNAVAILABLE)?
        .or_else(|| window.primary_monitor().ok().flatten())
        .ok_or(UNAVAILABLE)?;
    let area = screen.work_area();
    let scale = screen.scale_factor();
    let axis = |start: i32, span: u32, point: f64, length: f64| {
        let start = f64::from(start);
        let span = f64::from(span);
        let pad = 12. * scale;
        let (offset, size) = placement(start, span, point, length * scale, pad);
        let origin = if initial {
            offset
        } else {
            point.min(start + span - size - pad).max(start)
        };
        (origin.round() as i32, size.floor() as u32)
    };
    let (left, width) = axis(area.position.x, area.size.width, x, 540.);
    let (top, height) = axis(
        area.position.y,
        area.size.height,
        y,
        f64::from(height.clamp(64, 680)),
    );
    window
        .set_size(PhysicalSize::new(width, height))
        .map_err(|_| UNAVAILABLE)?;
    window
        .set_position(PhysicalPosition::new(left, top))
        .map_err(|_| UNAVAILABLE)
}

fn create(
    app: &AppHandle,
    session: &str,
    actions: Channel<Value>,
) -> Result<WebviewWindow, &'static str> {
    let target = WebviewUrl::App(format!("index.html#/point-chat/{session}").into());
    let owner = app.state::<PanelOwner>();
    let id = owner.bind(session, actions)?;
    let route = id.clone();
    let panel = WebviewWindowBuilder::new(app, PANEL, target)
        .title("Point and Chat")
        .inner_size(540., 228.)
        .decorations(false)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .content_protected(true)
        .resizable(false)
        .skip_taskbar(true)
        .visible(false)
        .focused(false)
        .on_navigation(move |url| matches_panel(PANEL, url, &route))
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .build()
        .map_err(|_| {
            owner.release(&id);
            UNAVAILABLE
        })?;
    crate::quick_launcher::window_placement::configure_window(&panel);
    let main = app.clone();
    panel.on_window_event(move |event| {
        if matches!(event, tauri::WindowEvent::Destroyed) {
            main.state::<PanelOwner>().release(&id);
        } else if let tauri::WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            let _ = forward(&main, &id, Action::Cancel);
        }
    });
    Ok(panel)
}

fn show(panel: &WebviewWindow, session: &str, anchor: Option<Anchor>) -> Result<(), &'static str> {
    let hidden = !panel.is_visible().map_err(|_| UNAVAILABLE)?;
    if hidden || anchor.is_some() {
        let height = panel.state::<PanelOwner>().height(session, None)?;
        #[cfg(target_os = "macos")]
        let placed = {
            let placement = match anchor {
                Some(target) => anchor::place(panel, target, height)?.map(|rect| (target, rect)),
                None => None,
            };
            panel
                .state::<PanelOwner>()
                .with(session, |owner| owner.placement = placement)?;
            placement.is_some()
        };
        #[cfg(not(target_os = "macos"))]
        let placed = false;
        if !placed && hidden {
            position(panel, height, true)?;
        }
    }
    if hidden {
        panel.show().map_err(|_| UNAVAILABLE)?;
    }
    panel.set_focus().map_err(|_| UNAVAILABLE)
}

fn resize(panel: &WebviewWindow, session: &str, height: u32) -> Result<(), &'static str> {
    let height = panel.state::<PanelOwner>().height(session, Some(height))?;
    #[cfg(target_os = "macos")]
    {
        let owner = panel.state::<PanelOwner>();
        if let Some((target, last)) = owner.with(session, |s| s.placement)? {
            let next = if anchor::unmoved(panel, last) {
                anchor::place(panel, target, height)?.map(|rect| (target, rect))
            } else {
                None
            };
            owner.with(session, |s| s.placement = next)?;
            if next.is_some() {
                return Ok(());
            }
        }
    }
    position(panel, height, false)
}

fn apply(
    app: &AppHandle,
    session: &str,
    operation: Operation,
    actions: impl FnOnce() -> Option<Channel<Value>>,
) -> Result<(), &'static str> {
    if !valid_session(session) {
        return Err(FORBIDDEN);
    }
    let existing = app.get_webview_window(PANEL);
    if let Some(window) = &existing {
        app.state::<PanelOwner>().with(session, |_| ())?;
        // Main must be able to tear down a loading or misrouted document.
        if !matches!(operation, Operation::Close { .. } | Operation::Hide)
            && !matches_panel(
                window.label(),
                &window.url().map_err(|_| FORBIDDEN)?,
                session,
            )
        {
            return Err(FORBIDDEN);
        }
    }
    match operation {
        Operation::Show { anchor } => {
            let panel = match existing {
                Some(panel) => panel,
                None => create(app, session, actions().ok_or(UNAVAILABLE)?)?,
            };
            show(&panel, session, anchor).inspect_err(|_| {
                let _ = panel.destroy();
            })
        }
        Operation::Hide => existing.ok_or(UNAVAILABLE)?.hide().map_err(|_| UNAVAILABLE),
        Operation::Update { view } => {
            existing.ok_or(UNAVAILABLE)?;
            app.state::<PanelOwner>()
                .with(session, |owner| owner.views.clone())?
                .ok_or(UNAVAILABLE)?
                .send(view)
                .map_err(|_| UNAVAILABLE)
        }
        Operation::Close { reveal } => {
            if let Some(panel) = existing {
                panel.destroy().map_err(|_| UNAVAILABLE)?;
            }
            if reveal {
                crate::reveal(app);
            }
            Ok(())
        }
    }
}

#[tauri::command]
pub async fn point_chat_panel(
    app: AppHandle,
    window: WebviewWindow,
    session: String,
    operation: Operation,
    actions: Option<JavaScriptChannelId>,
) -> Result<(), &'static str> {
    crate::presence::require_product_caller(&window)?;
    let actions = move || actions.map(|id| id.channel_on(window.as_ref().clone()));
    let handle = app.clone();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    app.run_on_main_thread(move || {
        let _ = tx.send(apply(&handle, &session, operation, actions));
    })
    .map_err(|_| UNAVAILABLE)?;
    tauri::async_runtime::spawn_blocking(move || rx.recv().map_err(|_| UNAVAILABLE))
        .await
        .map_err(|_| UNAVAILABLE)??
}

fn forward(app: &AppHandle, session: &str, action: Action) -> Result<(), &'static str> {
    app.state::<PanelOwner>()
        .with(session, |owner| owner.actions.clone())?
        .send(serde_json::json!({"session":session, "action":action}))
        .map_err(|_| UNAVAILABLE)
}

#[tauri::command]
pub fn point_chat_action(
    app: AppHandle,
    window: WebviewWindow,
    session: String,
    action: Action,
    views: Option<JavaScriptChannelId>,
) -> Result<(), &'static str> {
    if !app.state::<PanelOwner>().allows_action(
        window.label(),
        &window.url().map_err(|_| FORBIDDEN)?,
        &session,
    ) {
        return Err(FORBIDDEN);
    }
    match action {
        Action::Ready => {
            let views = views
                .ok_or(UNAVAILABLE)?
                .channel_on(window.as_ref().clone());
            app.state::<PanelOwner>()
                .with(&session, |owner| owner.views = Some(views))?;
            forward(&app, &session, action)
        }
        Action::Discard => {
            // A closed main callback may still acknowledge IPC at the transport layer.
            let _ = forward(&app, &session, action);
            window.destroy().map_err(|_| UNAVAILABLE)
        }
        Action::Resize { height } => resize(&window, &session, height),
        Action::Draft { ref prompt } | Action::Send { ref prompt }
            if prompt.chars().count() > 120_000 =>
        {
            Err("too_long")
        }
        _ => forward(&app, &session, action),
    }
}

pub fn destroy_window(app: &AppHandle) -> Result<(), String> {
    if let Some(panel) = app.get_webview_window(PANEL) {
        panel
            .destroy()
            .map_err(|error| format!("Cannot close Point and Chat: {error}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn panel_cannot_route_another_session_or_take_a_capture() {
        let id = "f849ed4c-0537-4dda-9be9";
        let mut url =
            crate::desktop_origin::application(&Url::parse("http://127.0.0.1:9000/").unwrap());
        url.set_query(None);
        url.set_fragment(Some(&format!("/point-chat/{id}")));
        assert!(matches_panel(PANEL, &url, id));
        assert!(!matches_panel("main", &url, id));
        assert!(!matches_panel(PANEL, &url, "5ff8ac21-baf3-4bb0-912b"));
        assert!(!matches_panel(
            PANEL,
            &Url::parse("https://example.org/index.html").unwrap(),
            id
        ));
        assert!(!valid_session("../../somewhere/evil"));
        assert!(serde_json::from_str::<Action>(r#"{"kind":"capture"}"#).is_err());
        assert!(
            serde_json::from_str::<Action>(r#"{"kind":"send","prompt":"Look","thread":"hidden"}"#)
                .is_err()
        );
        assert!(serde_json::from_str::<Action>(r#"{"kind":"send","prompt":"Look"}"#).is_ok());
        let cap: Value =
            serde_json::from_str(include_str!("../../capabilities/point-chat.json")).unwrap();
        assert_eq!(cap["windows"], serde_json::json!([PANEL]));
        assert_eq!(
            cap["permissions"],
            serde_json::json!([
                "core:window:allow-start-dragging",
                "allow-point-chat-action"
            ])
        );
    }
    #[test]
    fn repeated_show_keeps_the_measured_height_until_the_session_changes() {
        let owner = PanelOwner::default();
        let id = owner
            .bind("first-session-id", Channel::new(|_| Ok(())))
            .unwrap();
        assert_eq!(owner.height(&id, None), Ok(228));
        assert_eq!(owner.height(&id, Some(514)), Ok(514));
        assert_eq!(owner.height(&id, None), Ok(514));
        assert_eq!(owner.height(&id, None), Ok(514));
        assert_eq!(owner.height(&id, Some(900)), Ok(680));
        owner.release(&id);
        let next = owner
            .bind("second-session-id", Channel::new(|_| Ok(())))
            .unwrap();
        assert_eq!(owner.height(&id, Some(500)), Err(FORBIDDEN));
        assert_eq!(owner.height(&next, None), Ok(228));
    }

    #[test]
    fn native_owner_survives_fragment_changes_and_late_destruction() {
        let owner = PanelOwner::default();
        let original = owner
            .bind("f849ed4c-0537-4dda-9be9", Channel::new(|_| Ok(())))
            .unwrap();
        let other = "5ff8ac21-baf3-4bb0-912b";
        let mut url =
            crate::desktop_origin::application(&Url::parse("http://127.0.0.1:9000/").unwrap());
        url.set_query(None);
        url.set_fragment(Some(&format!("/point-chat/{other}")));
        assert!(matches_panel(PANEL, &url, other));
        assert!(!owner.allows_action(PANEL, &url, other));
        assert!(!owner.allows_action(PANEL, &url, &original));
        url.set_fragment(Some(&format!("/point-chat/{original}")));
        assert!(owner.allows_action(PANEL, &url, &original));

        assert!(
            owner
                .with(other, |s| s.views = Some(Channel::new(|_| Ok(()))))
                .is_err()
        );
        assert!(owner.with(&original, |s| s.views.is_none()).unwrap());
        let retry = owner.bind(&original, Channel::new(|_| Ok(()))).unwrap();
        owner.release(&original);
        assert!(owner.allows_action(PANEL, &url, &retry));
        owner.release(&retry);
        assert!(!owner.allows_action(PANEL, &url, &retry));
    }

    #[test]
    fn accepts_only_typed_edit_actions() {
        for value in [
            serde_json::json!({"kind":"replace","index":1}),
            serde_json::json!({"kind":"text","enabled":false}),
            serde_json::json!({"kind":"discard"}),
        ] {
            let action = serde_json::from_value::<Action>(value.clone()).unwrap();
            assert_eq!(serde_json::to_value(action).unwrap(), value);
        }
        assert!(serde_json::from_str::<Action>(r#"{"kind":"replace","index":-1}"#).is_err());
        assert!(serde_json::from_str::<Action>(r#"{"kind":"text","enabled":1}"#).is_err());
    }

    #[test]
    fn flips_and_clamps_to_the_active_display() {
        assert_eq!(placement(-1440., 1440., -10., 540., 12.), (-562., 540.));
        assert_eq!(placement(0., 320., 165., 540., 12.), (12., 296.));
        assert_eq!(placement(2560., 1920., 2600., 1080., 24.), (2624., 1080.));
    }
}
