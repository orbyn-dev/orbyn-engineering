//! Desktop quick launcher and menu-bar popover: global shortcut registration, floating
//! window lifecycle, and routing actions back to the main application window.

use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::ipc::{InvokeBody, Request};
use tauri::webview::{NewWindowResponse, WebviewWindowBuilder};
use tauri::{AppHandle, Emitter, LogicalPosition, Manager, Rect, WebviewWindow};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::snapshot::{Chord, ShortcutKind, shortcut as chord_helpers};

pub const MENUBAR_WINDOW: &str = "menubar";
pub const LAUNCHER_WINDOW: &str = "quick-launcher";

const MENUBAR_WIDTH: f64 = 340.0;
const MENUBAR_HEIGHT: f64 = 480.0;
const LAUNCHER_WIDTH: f64 = 560.0;
const LAUNCHER_HEIGHT: f64 = 460.0;
const BLUR_DEBOUNCE: Duration = Duration::from_millis(200);
const MAX_DRAFT_CHARS: usize = 4096;

const FORBIDDEN: &str = "forbidden";
const UNAVAILABLE: &str = "unavailable";
const INVALID_SETTINGS: &str = "invalid_settings";
const INVALID_ACTION: &str = "invalid_action";
const NEEDS_MODIFIER: &str = "quick_launcher_shortcut needs at least one modifier";
const BAD_KEY: &str = "quick_launcher_shortcut needs a single-character or named key";

pub fn default_shortcut() -> Chord {
    Chord {
        kind: ShortcutKind::Chord,
        key: " ".to_owned(),
        mod_key: false,
        shift: false,
        alt: true,
        ctrl: false,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct QuickLauncherSettings {
    pub quick_launcher_shortcut: Chord,
}

impl Default for QuickLauncherSettings {
    fn default() -> Self {
        Self {
            quick_launcher_shortcut: default_shortcut(),
        }
    }
}

impl QuickLauncherSettings {
    pub fn validate(&self) -> Result<(), &'static str> {
        let shortcut = &self.quick_launcher_shortcut;
        if !(shortcut.mod_key || shortcut.shift || shortcut.alt || shortcut.ctrl) {
            return Err(NEEDS_MODIFIER);
        }
        chord_helpers::parse_chord(shortcut).map_err(|()| BAD_KEY)?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QuickLauncherState {
    pub supported: bool,
    pub platform: &'static str,
    pub shortcut: Chord,
    pub shortcut_registered: bool,
    pub shortcut_message: Option<String>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuickLauncherSetupAction {
    RetryShortcut,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MenubarAction {
    FocusThread {
        thread_id: String,
    },
    OpenOrbyn,
    OpenQuickLauncher,
    OpenSettingsQuickLauncher,
    NewThread {
        project_id: Option<String>,
        draft: Option<String>,
    },
    Quit,
}

#[derive(Default)]
struct Registration {
    registered: bool,
    message: Option<String>,
    shortcut: Option<Shortcut>,
}

pub struct QuickLauncher {
    settings: Mutex<QuickLauncherSettings>,
    registration: Mutex<Registration>,
    last_menubar_blur: Mutex<Option<Instant>>,
}

impl Default for QuickLauncher {
    fn default() -> Self {
        Self {
            settings: Mutex::new(QuickLauncherSettings::default()),
            registration: Mutex::new(Registration::default()),
            last_menubar_blur: Mutex::new(None),
        }
    }
}

pub const fn current_platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(windows) {
        "windows"
    } else {
        "linux"
    }
}

pub const fn platform_supported() -> bool {
    cfg!(any(target_os = "macos", windows))
}

/// Formats a chord for quick-launcher display and alerts: `⌥ Space` on macOS and `Alt+Space` on Windows.
pub fn format_shortcut_label(chord: &Chord, platform: &str) -> String {
    let key = match chord.key.as_str() {
        " " | "Space" | "space" => "Space".to_owned(),
        other if other.chars().count() == 1 => other.to_uppercase(),
        other => other.to_owned(),
    };
    if platform == "macos" {
        let mut mods = String::new();
        if chord.mod_key {
            mods.push('⌘');
        }
        if chord.ctrl {
            mods.push('⌃');
        }
        if chord.alt {
            mods.push('⌥');
        }
        if chord.shift {
            mods.push('⇧');
        }
        if mods.is_empty() {
            key
        } else if key == "Space" {
            format!("{mods} {key}")
        } else {
            format!("{mods}{key}")
        }
    } else {
        let mut parts: Vec<String> = Vec::new();
        if chord.mod_key || chord.ctrl {
            parts.push("Ctrl".to_owned());
        }
        if chord.alt {
            parts.push("Alt".to_owned());
        }
        if chord.shift {
            parts.push("Shift".to_owned());
        }
        parts.push(key);
        parts.join("+")
    }
}

pub fn shortcut_conflict_message(chord: &Chord, platform: &str) -> String {
    let label = format_shortcut_label(chord, platform);
    format!("Global shortcut {label} is held by another app — choose a new key in Settings.")
}

pub fn compute_state(
    settings: &QuickLauncherSettings,
    registered: bool,
    message: Option<String>,
    supported: bool,
    platform: &'static str,
) -> QuickLauncherState {
    QuickLauncherState {
        supported,
        platform,
        shortcut: settings.quick_launcher_shortcut.clone(),
        shortcut_registered: registered,
        shortcut_message: message,
    }
}

impl QuickLauncher {
    pub fn note_menubar_blur(&self) {
        if let Ok(mut guard) = self.last_menubar_blur.lock() {
            *guard = Some(Instant::now());
        }
    }

    pub fn recently_blurred(&self, window: Duration, now: Instant) -> bool {
        self.last_menubar_blur
            .lock()
            .ok()
            .and_then(|guard| *guard)
            .is_some_and(|at| now.saturating_duration_since(at) < window)
    }

    pub fn state(&self) -> QuickLauncherState {
        let settings = self
            .settings
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        let (registered, message) = self
            .registration
            .lock()
            .map(|guard| (guard.registered, guard.message.clone()))
            .unwrap_or((false, None));
        compute_state(
            &settings,
            registered,
            message,
            platform_supported(),
            current_platform(),
        )
    }

    pub fn configure(
        &self,
        app: &AppHandle,
        settings: QuickLauncherSettings,
    ) -> Result<QuickLauncherState, &'static str> {
        settings.validate()?;
        match self.settings.lock() {
            Ok(mut stored) => *stored = settings,
            Err(_) => return Err(UNAVAILABLE),
        }
        self.apply_shortcut(app);
        let state = self.state();
        emit_state_changed(app);
        Ok(state)
    }

    pub fn apply_shortcut(&self, app: &AppHandle) {
        let settings = self
            .settings
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        let supported = platform_supported();
        let platform = current_platform();
        let Ok(mut registration) = self.registration.lock() else {
            return;
        };
        if let Some(previous) = registration.shortcut.take() {
            let _ = app.global_shortcut().unregister(previous);
        }
        registration.registered = false;
        registration.message = None;
        if !supported {
            return;
        }
        let chord = settings.quick_launcher_shortcut;
        let Ok(shortcut) = chord_helpers::parse_chord(&chord) else {
            registration.message = Some(shortcut_conflict_message(&chord, platform));
            return;
        };
        let result = app
            .global_shortcut()
            .on_shortcut(shortcut, |app, _, event| {
                if event.state != ShortcutState::Pressed {
                    return;
                }
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || toggle_quick_launcher(&handle));
            });
        match result {
            Ok(()) => {
                registration.registered = true;
                registration.shortcut = Some(shortcut);
            }
            Err(_) => {
                registration.message = Some(shortcut_conflict_message(&chord, platform));
            }
        }
    }
}

fn emit_state_changed(app: &AppHandle) {
    for target in ["main", MENUBAR_WINDOW, LAUNCHER_WINDOW] {
        let _ = app.emit_to(target, "quick_launcher://state_changed", json!({}));
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn hide_window(app: &AppHandle, label: &str) {
    if let Some(window) = app.get_webview_window(label) {
        let _ = window.hide();
    }
}

fn hide_overlays(app: &AppHandle) {
    hide_window(app, MENUBAR_WINDOW);
    hide_window(app, LAUNCHER_WINDOW);
}

/// Destroys overlay windows on service restart so the next open reloads from the fresh service URL/token.
pub fn destroy_overlay_windows(app: &AppHandle) -> Result<(), String> {
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    let windows = app.clone();
    app.run_on_main_thread(move || {
        let result = [MENUBAR_WINDOW, LAUNCHER_WINDOW]
            .into_iter()
            .filter_map(|label| windows.get_webview_window(label))
            .try_for_each(|window| window.destroy())
            .map_err(|error| format!("Cannot close an old overlay window: {error}."));
        let _ = sender.send(result);
    })
    .map_err(|error| format!("Cannot close old overlay windows: {error}."))?;
    receiver
        .recv()
        .map_err(|_| "Cannot close old overlay windows: the main thread stopped.".to_owned())?
}

fn build_overlay_window(
    app: &AppHandle,
    label: &str,
    title: &str,
    target: url::Url,
    width: f64,
    height: f64,
) -> tauri::Result<WebviewWindow> {
    let navigating = app.clone();
    let opening = app.clone();
    let navigating_label = label.to_owned();
    let opening_label = label.to_owned();
    WebviewWindowBuilder::new(app, label, tauri::WebviewUrl::External(target))
        .title(title)
        .inner_size(width, height)
        .resizable(false)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible(false)
        .on_navigation(move |url| crate::links::on_navigation(&navigating, &navigating_label, url))
        .on_new_window(move |url, _| {
            crate::links::open_outside(&opening, &opening_label, &url);
            NewWindowResponse::Deny
        })
        .build()
}

/// Logical-pixel bounding rectangle used for tray/monitor placement calculations.
#[derive(Debug, Clone, Copy)]
pub struct LogicalBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Computes the top-left logical position for the menu-bar popover within a monitor's logical bounds.
pub fn popover_position_in_bounds(
    tray: LogicalBounds,
    monitor: LogicalBounds,
    is_macos: bool,
) -> (f64, f64) {
    let margin = 8.0;
    let min_x = monitor.x + margin;
    let max_x = (monitor.x + monitor.width - MENUBAR_WIDTH - margin).max(min_x);
    let centered_x = tray.x + (tray.width / 2.0) - (MENUBAR_WIDTH / 2.0);
    let x = centered_x.clamp(min_x, max_x);
    let min_y = monitor.y + margin;
    let max_y = (monitor.y + monitor.height - MENUBAR_HEIGHT - margin).max(min_y);
    let y = if is_macos {
        (tray.y + tray.height + 6.0).clamp(min_y, max_y)
    } else {
        (tray.y - MENUBAR_HEIGHT - 8.0).clamp(min_y, max_y)
    };
    (x, y)
}

pub fn toggle_menubar_popover(app: &AppHandle, rect: Option<Rect>) {
    hide_window(app, LAUNCHER_WINDOW);
    if let Some(window) = app.get_webview_window(MENUBAR_WINDOW) {
        if window.is_visible().unwrap_or(false) {
            let _ = window.hide();
            return;
        }
        if app
            .state::<QuickLauncher>()
            .recently_blurred(BLUR_DEBOUNCE, Instant::now())
        {
            return;
        }
        position_menubar_window(app, &window, rect);
        let _ = window.show();
        let _ = window.set_focus();
        let _ = app.emit_to(MENUBAR_WINDOW, "menubar://opened", json!({}));
        return;
    }
    let Some(core_url) = crate::core_app_url(app) else {
        crate::reveal(app);
        return;
    };
    let target = crate::desktop_origin::menubar(&core_url);
    if let Ok(window) = build_overlay_window(
        app,
        MENUBAR_WINDOW,
        "Orbyn",
        target,
        MENUBAR_WIDTH,
        MENUBAR_HEIGHT,
    ) {
        position_menubar_window(app, &window, rect);
        let _ = window.show();
        let _ = window.set_focus();
        let _ = app.emit_to(MENUBAR_WINDOW, "menubar://opened", json!({}));
    }
}

fn monitor_for_rect(app: &AppHandle, rect: Option<&Rect>) -> Option<tauri::Monitor> {
    let monitors = app.available_monitors().ok().unwrap_or_default();
    if let Some(rect) = rect
        && let Some(found) = monitors.into_iter().find(|monitor| {
            let scale = monitor.scale_factor();
            let phys = rect.position.to_physical::<f64>(scale);
            let pos = monitor.position();
            let size = monitor.size();
            phys.x >= f64::from(pos.x)
                && phys.x < f64::from(pos.x) + f64::from(size.width)
                && phys.y >= f64::from(pos.y)
                && phys.y < f64::from(pos.y) + f64::from(size.height)
        })
    {
        return Some(found);
    }
    app.primary_monitor().ok().flatten()
}

fn position_menubar_window(app: &AppHandle, window: &WebviewWindow, rect: Option<Rect>) {
    let monitor = monitor_for_rect(app, rect.as_ref());
    let scale = monitor.as_ref().map(|m| m.scale_factor()).unwrap_or(1.0);
    let mon = monitor
        .as_ref()
        .map(|m| {
            let pos = m.position();
            let size = m.size();
            LogicalBounds {
                x: f64::from(pos.x) / scale,
                y: f64::from(pos.y) / scale,
                width: f64::from(size.width) / scale,
                height: f64::from(size.height) / scale,
            }
        })
        .unwrap_or(LogicalBounds {
            x: 0.0,
            y: 0.0,
            width: 1440.0,
            height: 900.0,
        });
    let (x, y) = if let Some(rect) = rect {
        let pos = rect.position.to_logical::<f64>(scale);
        let size = rect.size.to_logical::<f64>(scale);
        let tray = LogicalBounds {
            x: pos.x,
            y: pos.y,
            width: size.width,
            height: size.height,
        };
        popover_position_in_bounds(tray, mon, cfg!(target_os = "macos"))
    } else {
        (
            (mon.x + mon.width - MENUBAR_WIDTH - 16.0).max(mon.x + 8.0),
            mon.y + 32.0,
        )
    };
    let _ = window.set_position(LogicalPosition::new(x, y));
}

pub fn open_quick_launcher(app: &AppHandle) {
    hide_window(app, MENUBAR_WINDOW);
    if let Some(window) = app.get_webview_window(LAUNCHER_WINDOW) {
        position_launcher_window(app, &window);
        let _ = window.show();
        let _ = window.set_focus();
        let _ = app.emit_to(LAUNCHER_WINDOW, "quick_launcher://opened", json!({}));
        return;
    }
    let Some(core_url) = crate::core_app_url(app) else {
        crate::reveal(app);
        return;
    };
    let target = crate::desktop_origin::quick_launcher(&core_url);
    if let Ok(window) = build_overlay_window(
        app,
        LAUNCHER_WINDOW,
        "Quick launcher",
        target,
        LAUNCHER_WIDTH,
        LAUNCHER_HEIGHT,
    ) {
        position_launcher_window(app, &window);
        let _ = window.show();
        let _ = window.set_focus();
    }
}

pub fn toggle_quick_launcher(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LAUNCHER_WINDOW)
        && window.is_visible().unwrap_or(false)
        && window.is_focused().unwrap_or(false)
    {
        let _ = window.hide();
        return;
    }
    open_quick_launcher(app);
}

fn position_launcher_window(app: &AppHandle, window: &WebviewWindow) {
    let monitor = app.primary_monitor().ok().flatten();
    let scale = monitor.as_ref().map(|m| m.scale_factor()).unwrap_or(1.0);
    let screen = monitor
        .as_ref()
        .map(|m| m.size().to_logical::<f64>(scale))
        .unwrap_or_else(|| tauri::LogicalSize::new(1440.0, 900.0));
    let x = ((screen.width - LAUNCHER_WIDTH) / 2.0).max(16.0);
    let y = (screen.height * 0.16).clamp(48.0, (screen.height - LAUNCHER_HEIGHT - 24.0).max(48.0));
    let _ = window.set_position(LogicalPosition::new(x, y));
}

fn require_product_caller(window: &WebviewWindow) -> Result<(), &'static str> {
    crate::presence::require_caller(window).map_err(|_| FORBIDDEN)
}

fn require_shell_surface_caller(window: &WebviewWindow) -> Result<(), &'static str> {
    let url = window.url().map_err(|_| FORBIDDEN)?;
    if crate::desktop_origin::is_shell_surface_caller(window.label(), &url) {
        Ok(())
    } else {
        Err(FORBIDDEN)
    }
}

fn settings_from_body(body: &InvokeBody) -> Result<QuickLauncherSettings, &'static str> {
    match body {
        InvokeBody::Json(value) => {
            serde_json::from_value(value.clone()).map_err(|_| INVALID_SETTINGS)
        }
        InvokeBody::Raw(_) => Err(INVALID_SETTINGS),
    }
}

#[tauri::command]
pub fn quick_launcher_state(
    window: WebviewWindow,
    launcher: tauri::State<'_, QuickLauncher>,
) -> Result<QuickLauncherState, &'static str> {
    require_shell_surface_caller(&window)?;
    Ok(launcher.state())
}

#[tauri::command]
pub async fn quick_launcher_configure(
    app: AppHandle,
    window: WebviewWindow,
    request: Request<'_>,
) -> Result<QuickLauncherState, &'static str> {
    require_product_caller(&window)?;
    let settings = settings_from_body(request.body())?;
    tauri::async_runtime::spawn_blocking(move || {
        let launcher = app.state::<QuickLauncher>();
        launcher.configure(&app, settings)
    })
    .await
    .map_err(|_| UNAVAILABLE)?
}

#[tauri::command]
pub async fn quick_launcher_setup(
    app: AppHandle,
    window: WebviewWindow,
    action: QuickLauncherSetupAction,
) -> Result<QuickLauncherState, &'static str> {
    require_product_caller(&window)?;
    tauri::async_runtime::spawn_blocking(move || {
        let launcher = app.state::<QuickLauncher>();
        match action {
            QuickLauncherSetupAction::RetryShortcut => {
                launcher.apply_shortcut(&app);
                emit_state_changed(&app);
                Ok(launcher.state())
            }
        }
    })
    .await
    .map_err(|_| UNAVAILABLE)?
}

#[tauri::command]
pub fn quick_launcher_open(app: AppHandle, window: WebviewWindow) -> Result<(), &'static str> {
    require_shell_surface_caller(&window)?;
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || open_quick_launcher(&handle));
    Ok(())
}

#[tauri::command]
pub fn quick_launcher_hide(app: AppHandle, window: WebviewWindow) -> Result<(), &'static str> {
    require_shell_surface_caller(&window)?;
    hide_window(&app, LAUNCHER_WINDOW);
    Ok(())
}

fn validate_action(action: &MenubarAction) -> Result<(), &'static str> {
    match action {
        MenubarAction::FocusThread { thread_id } if !valid_id(thread_id) => Err(INVALID_ACTION),
        MenubarAction::NewThread { project_id, draft } => {
            if let Some(pid) = project_id
                && !valid_id(pid)
            {
                return Err(INVALID_ACTION);
            }
            if draft
                .as_ref()
                .is_some_and(|text| text.chars().count() > MAX_DRAFT_CHARS)
            {
                return Err(INVALID_ACTION);
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

#[tauri::command]
pub fn menubar_action(
    app: AppHandle,
    window: WebviewWindow,
    action: MenubarAction,
) -> Result<(), &'static str> {
    require_shell_surface_caller(&window)?;
    validate_action(&action)?;
    match action {
        MenubarAction::FocusThread { thread_id } => {
            hide_overlays(&app);
            crate::reveal(&app);
            let _ = app.emit_to(
                "main",
                "launcher://navigate",
                json!({ "href": format!("#/threads/{thread_id}") }),
            );
        }
        MenubarAction::OpenOrbyn => {
            hide_overlays(&app);
            crate::reveal(&app);
        }
        MenubarAction::OpenQuickLauncher => {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || open_quick_launcher(&handle));
        }
        MenubarAction::OpenSettingsQuickLauncher => {
            hide_overlays(&app);
            crate::reveal(&app);
            let _ = app.emit_to(
                "main",
                "launcher://navigate",
                json!({ "href": "#/settings/general/quick-launcher" }),
            );
        }
        MenubarAction::NewThread { project_id, draft } => {
            hide_overlays(&app);
            crate::reveal(&app);
            let _ = app.emit_to(
                "main",
                "launcher://new-thread",
                json!({ "project_id": project_id, "draft": draft }),
            );
        }
        MenubarAction::Quit => {
            hide_overlays(&app);
            app.exit(0);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_shortcut_is_option_space_on_mac_and_alt_space_on_windows() {
        let chord = default_shortcut();
        assert_eq!(chord.key, " ");
        assert!(chord.alt);
        assert!(!chord.mod_key);
        assert!(!chord.shift);
        assert!(!chord.ctrl);
        assert_eq!(format_shortcut_label(&chord, "macos"), "⌥ Space");
        assert_eq!(format_shortcut_label(&chord, "windows"), "Alt+Space");
        assert!(chord_helpers::parse_chord(&chord).is_ok());
    }

    #[test]
    fn conflict_message_names_shortcut_and_settings() {
        let chord = default_shortcut();
        assert_eq!(
            shortcut_conflict_message(&chord, "macos"),
            "Global shortcut ⌥ Space is held by another app — choose a new key in Settings."
        );
        assert_eq!(
            shortcut_conflict_message(&chord, "windows"),
            "Global shortcut Alt+Space is held by another app — choose a new key in Settings."
        );
    }

    #[test]
    fn settings_validation_requires_modifier_and_valid_key() {
        let mut settings = QuickLauncherSettings::default();
        assert!(settings.validate().is_ok());

        settings.quick_launcher_shortcut.alt = false;
        assert_eq!(settings.validate(), Err(NEEDS_MODIFIER));

        settings.quick_launcher_shortcut.mod_key = true;
        settings.quick_launcher_shortcut.key = "nope".to_owned();
        assert_eq!(settings.validate(), Err(BAD_KEY));
    }

    #[test]
    fn popover_position_clamps_within_monitor_bounds_for_macos_and_windows() {
        let primary = LogicalBounds {
            x: 0.0,
            y: 0.0,
            width: 1440.0,
            height: 900.0,
        };
        let (mx, my) = popover_position_in_bounds(
            LogicalBounds {
                x: 1200.0,
                y: 0.0,
                width: 32.0,
                height: 24.0,
            },
            primary,
            true,
        );
        assert!(mx >= 8.0 && mx + MENUBAR_WIDTH <= 1432.0);
        assert_eq!(my, 30.0);

        let (wx, wy) = popover_position_in_bounds(
            LogicalBounds {
                x: 1380.0,
                y: 860.0,
                width: 24.0,
                height: 40.0,
            },
            primary,
            false,
        );
        assert_eq!(wx, 1440.0 - MENUBAR_WIDTH - 8.0);
        assert_eq!(wy, 860.0 - MENUBAR_HEIGHT - 8.0);

        // Secondary monitor with negative X origin.
        let (sx, sy) = popover_position_in_bounds(
            LogicalBounds {
                x: -120.0,
                y: 0.0,
                width: 28.0,
                height: 24.0,
            },
            LogicalBounds {
                x: -1920.0,
                y: 0.0,
                width: 1920.0,
                height: 1080.0,
            },
            true,
        );
        assert_eq!(sx, -MENUBAR_WIDTH - 8.0);
        assert_eq!(sy, 30.0);
    }

    #[test]
    fn blur_debounce_only_suppresses_clicks_within_window() {
        let launcher = QuickLauncher::default();
        let now = Instant::now();
        assert!(!launcher.recently_blurred(BLUR_DEBOUNCE, now));
        launcher.note_menubar_blur();
        let recorded = launcher
            .last_menubar_blur
            .lock()
            .unwrap()
            .expect("blur instant");
        assert!(launcher.recently_blurred(BLUR_DEBOUNCE, recorded + Duration::from_millis(50)));
        assert!(!launcher.recently_blurred(BLUR_DEBOUNCE, recorded + Duration::from_millis(250)));
    }

    #[test]
    fn valid_id_accepts_alphanumeric_and_rejects_traversal() {
        assert!(valid_id("thread-1_abc"));
        assert!(!valid_id(""));
        assert!(!valid_id("../etc/passwd"));
        assert!(!valid_id("a/b"));
        assert!(!valid_id(&"x".repeat(129)));
    }

    #[test]
    fn validate_action_rejects_oversized_draft_and_bad_ids() {
        assert!(
            validate_action(&MenubarAction::NewThread {
                project_id: Some("p1".to_owned()),
                draft: Some("x".repeat(MAX_DRAFT_CHARS)),
            })
            .is_ok()
        );
        assert_eq!(
            validate_action(&MenubarAction::NewThread {
                project_id: Some("p1".to_owned()),
                draft: Some("x".repeat(MAX_DRAFT_CHARS + 1)),
            }),
            Err(INVALID_ACTION)
        );
        assert_eq!(
            validate_action(&MenubarAction::FocusThread {
                thread_id: "../bad".to_owned(),
            }),
            Err(INVALID_ACTION)
        );
    }

    #[test]
    fn state_serializes_expected_fields() {
        let settings = QuickLauncherSettings::default();
        let state = compute_state(
            &settings,
            false,
            Some(shortcut_conflict_message(
                &settings.quick_launcher_shortcut,
                "macos",
            )),
            true,
            "macos",
        );
        let value = serde_json::to_value(&state).unwrap();
        assert_eq!(value["supported"], true);
        assert_eq!(value["platform"], "macos");
        assert_eq!(value["shortcut_registered"], false);
        assert_eq!(
            value["shortcut_message"],
            "Global shortcut ⌥ Space is held by another app — choose a new key in Settings."
        );
        assert_eq!(value["shortcut"]["key"], " ");
        assert_eq!(value["shortcut"]["alt"], true);
    }
}
