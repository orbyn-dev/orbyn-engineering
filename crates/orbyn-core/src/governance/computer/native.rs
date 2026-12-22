//! Native Rust desktop driver dispatch and overlay command validation.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use orbyn_computer::{
    AxAction, ComputerError, DesktopDriver, KeyAction, KeyModifier, NativeApp, NativeWindow,
    ObserveOptions, PasteOptions, PermissionDiagnostics, PermissionStatus, PointerAction,
    PointerButton, WindowObservation,
};
use orbyn_contracts::SystemPermissionStatus;
use serde_json::{Value, json};

use super::ResolvedTarget;
pub use super::overlay::validate_overlay_command;
use crate::error::{CoreError, Result};

const NATIVE_COMMANDS: &[&str] = &[
    "status",
    "list-apps",
    "list-windows",
    "observe-window",
    "ax-action",
    "pointer",
    "key",
    "paste",
    "activate-window",
    "focus-window",
];

pub fn is_native_command(cmd: &str) -> bool {
    NATIVE_COMMANDS.contains(&cmd)
}

pub fn permissions_to_contract(diag: &PermissionDiagnostics) -> SystemPermissionStatus {
    let detail = if diag.notes.is_empty() {
        None
    } else {
        Some(diag.notes.join("; "))
    };
    SystemPermissionStatus {
        accessibility: diag.accessibility == PermissionStatus::Granted,
        screen_recording: diag.screen_recording == PermissionStatus::Granted,
        microphone: false,
        platform: std::env::consts::OS.to_owned(),
        detail,
    }
}

pub fn app_to_json(app: &NativeApp) -> Value {
    let icon_data_url = app
        .icon_png
        .as_deref()
        .filter(|bytes| !bytes.is_empty())
        .map(|bytes| format!("data:image/png;base64,{}", STANDARD.encode(bytes)));
    json!({
        "id": app.id,
        "name": app.name,
        "pid": app.pid,
        "bundle_id": app.bundle_id,
        "is_active": app.is_active,
        "icon_data_url": icon_data_url,
    })
}

/// Lists running non-protected desktop applications (with icons) for the UI consent picker.
pub async fn list_non_protected_apps(driver: &dyn DesktopDriver) -> Result<Value> {
    match driver.list_apps().await {
        Ok(mut apps) => {
            apps.retain(|app| {
                !crate::store::Store::is_protected_computer_app(&app.id)
                    && !app
                        .bundle_id
                        .as_deref()
                        .is_some_and(crate::store::Store::is_protected_computer_app)
                    && !crate::store::Store::is_protected_computer_app(&app.name)
            });
            apps.sort_by(|a, b| {
                b.is_active
                    .cmp(&a.is_active)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
            Ok(Value::Array(apps.iter().map(app_to_json).collect()))
        }
        Err(ComputerError::UnsupportedPlatform(_)) => Ok(Value::Array(Vec::new())),
        Err(err) => Err(map_error(err)),
    }
}

pub fn observation_to_json(obs: &WindowObservation) -> Value {
    let landmarks = super::overlay::derive_landmarks(&obs.snapshot.elements);
    let screenshot = obs.screenshot.as_ref().map(|shot| {
        json!({
            "png_base64": STANDARD.encode(&shot.png_bytes),
            "mime_type": orbyn_computer::screenshot::detect_mime_type(&shot.png_bytes),
            "width": shot.width,
            "height": shot.height,
            "scale_factor": shot.scale_factor,
        })
    });
    json!({
        "window": obs.window,
        "snapshot": {
            "snapshot_id": obs.snapshot.snapshot_id,
            "window_id": obs.snapshot.window_id,
            "elements": obs.snapshot.elements,
            "truncated": obs.snapshot.truncated,
            "max_depth_reached": obs.snapshot.max_depth_reached,
            "landmarks": landmarks,
        },
        "ocr": obs.ocr,
        "screenshot": screenshot,
    })
}

pub fn map_error(err: ComputerError) -> CoreError {
    match err {
        ComputerError::InvalidCoordinates(msg) | ComputerError::InvalidInput(msg) => {
            CoreError::Invalid(msg)
        }
        ComputerError::PermissionDenied { permission, detail } => CoreError::PolicyDenied(format!(
            "Desktop permission denied ({permission}): {detail}"
        )),
        other => CoreError::Computer(other.to_string()),
    }
}

fn parse_pid_target(raw: &str) -> Option<u32> {
    let (prefix, rest) = raw.trim().split_once(':')?;
    if prefix.eq_ignore_ascii_case("pid") {
        return rest.trim().parse::<u32>().ok();
    }
    None
}

fn find_app_for_window<'a>(apps: &'a [NativeApp], win: &NativeWindow) -> Option<&'a NativeApp> {
    if !win.app_id.trim().is_empty()
        && let Some(app) = apps.iter().find(|app| {
            app.id.eq_ignore_ascii_case(&win.app_id)
                || app
                    .bundle_id
                    .as_deref()
                    .is_some_and(|b| b.eq_ignore_ascii_case(&win.app_id))
        })
    {
        return Some(app);
    }
    if win.pid != 0 {
        return apps.iter().find(|app| app.pid == win.pid);
    }
    None
}

fn find_app_by_ref<'a>(apps: &'a [NativeApp], app_ref: &str) -> Option<&'a NativeApp> {
    if let Some(pid) = parse_pid_target(app_ref) {
        return apps.iter().find(|app| app.pid == pid);
    }
    apps.iter().find(|app| {
        app.id.eq_ignore_ascii_case(app_ref)
            || app
                .bundle_id
                .as_deref()
                .is_some_and(|b| b.eq_ignore_ascii_case(app_ref))
            || app.name.eq_ignore_ascii_case(app_ref)
    })
}

fn explicit_window_id(target: &str, args: &Value) -> Result<Option<u64>> {
    if let Some(id) = opt_u64(args, "window_id")? {
        return Ok(Some(id));
    }
    let trimmed = target.trim();
    if let Ok(id) = trimmed.parse::<u64>() {
        return Ok(Some(id));
    }
    Ok(None)
}

/// Resolves the authoritative owning app/window metadata from the native driver before policy checks.
pub async fn resolve_target(
    driver: &dyn DesktopDriver,
    command: &str,
    target: &str,
    args: &Value,
) -> Result<Option<ResolvedTarget>> {
    match command {
        "observe-window" | "ax-action" | "pointer" | "key" | "paste" | "activate-window"
        | "focus-window" => {
            if let Some(window_id) = explicit_window_id(target, args)? {
                let win = driver.resolve_window(window_id).await.map_err(map_error)?;
                let apps = driver.list_apps().await.ok().unwrap_or_default();
                let app = find_app_for_window(&apps, &win);
                let app_id = app
                    .map(|a| a.id.clone())
                    .filter(|id| !id.trim().is_empty())
                    .unwrap_or_else(|| win.app_id.clone());
                return Ok(Some(ResolvedTarget {
                    app_id,
                    bundle_id: app.and_then(|a| a.bundle_id.clone()),
                    app_name: app.map(|a| a.name.clone()),
                    window_title: (!win.title.trim().is_empty()).then_some(win.title),
                }));
            }
            let Some(app_ref) = resolve_app_id(target, args) else {
                return Ok(None);
            };
            let apps = driver.list_apps().await.map_err(map_error)?;
            Ok(find_app_by_ref(&apps, &app_ref).map(|app| ResolvedTarget {
                app_id: app.id.clone(),
                bundle_id: app.bundle_id.clone(),
                app_name: Some(app.name.clone()),
                window_title: None,
            }))
        }
        "list-windows" => {
            let Some(app_ref) = resolve_app_id(target, args) else {
                return Ok(None);
            };
            let apps = driver.list_apps().await.map_err(map_error)?;
            Ok(find_app_by_ref(&apps, &app_ref).map(|app| ResolvedTarget {
                app_id: app.id.clone(),
                bundle_id: app.bundle_id.clone(),
                app_name: Some(app.name.clone()),
                window_title: None,
            }))
        }
        _ => Ok(None),
    }
}

fn opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn opt_u64(args: &Value, key: &str) -> Result<Option<u64>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n
            .as_u64()
            .map(Some)
            .ok_or_else(|| CoreError::Invalid(format!("{key} must be a non-negative integer."))),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            trimmed
                .parse::<u64>()
                .map(Some)
                .map_err(|_| CoreError::Invalid(format!("{key} must be an integer window id.")))
        }
        _ => Err(CoreError::Invalid(format!("{key} must be an integer."))),
    }
}

fn req_f64(args: &Value, key: &str) -> Result<f64> {
    let val = args
        .get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| CoreError::Invalid(format!("Missing numeric field {key}.")))?;
    if !val.is_finite() {
        return Err(CoreError::Invalid(format!("Field {key} must be finite.")));
    }
    Ok(val)
}

fn opt_f64(args: &Value, key: &str, default: f64) -> Result<f64> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => {
            let val = v
                .as_f64()
                .ok_or_else(|| CoreError::Invalid(format!("Field {key} must be numeric.")))?;
            if !val.is_finite() {
                return Err(CoreError::Invalid(format!("Field {key} must be finite.")));
            }
            Ok(val)
        }
    }
}

fn resolve_app_id(target: &str, args: &Value) -> Option<String> {
    if let Some(id) = opt_str(args, "app_id").or_else(|| opt_str(args, "bundle_or_aumid")) {
        return Some(id.to_owned());
    }
    let trimmed = target.trim();
    if !trimmed.is_empty() && trimmed.parse::<u64>().is_err() {
        return Some(trimmed.to_owned());
    }
    super::string_args(args)
        .into_iter()
        .map(|s| s.trim().to_owned())
        .find(|s| !s.is_empty())
}

async fn resolve_window_id(driver: &dyn DesktopDriver, target: &str, args: &Value) -> Result<u64> {
    if let Some(id) = opt_u64(args, "window_id")? {
        return Ok(id);
    }
    let trimmed = target.trim();
    if let Ok(id) = trimmed.parse::<u64>() {
        return Ok(id);
    }
    if let Some(app_id) = resolve_app_id(target, args) {
        let windows = driver.list_windows(&app_id).await.map_err(map_error)?;
        if let Some(win) = windows
            .iter()
            .find(|w| w.is_focused)
            .or_else(|| windows.first())
        {
            return Ok(win.id);
        }
        return Err(CoreError::Computer(format!(
            "No open windows found for {app_id}."
        )));
    }
    Err(CoreError::Invalid(
        "Desktop command requires a window_id or app_id.".into(),
    ))
}

fn parse_observe_options(args: &Value) -> ObserveOptions {
    let mut opts = ObserveOptions::default();
    if let Some(v) = args.get("include_screenshot").and_then(Value::as_bool) {
        opts.include_screenshot = v;
    }
    if let Some(v) = args.get("include_ocr").and_then(Value::as_bool) {
        opts.include_ocr = v;
    }
    if let Some(v) = args.get("max_elements").and_then(Value::as_u64) {
        opts.max_elements = v as usize;
    }
    if let Some(v) = args.get("max_depth").and_then(Value::as_u64) {
        opts.max_depth = v as usize;
    }
    opts
}

fn parse_ax_action(args: &Value) -> Result<(String, AxAction)> {
    let action_name = opt_str(args, "action")
        .ok_or_else(|| CoreError::Invalid("ax-action requires an `action` field.".into()))?;
    let action = match action_name.to_ascii_lowercase().as_str() {
        "press" | "confirm" => AxAction::Press,
        "set_value" | "set-value" => {
            let value = args
                .get("text")
                .or_else(|| args.get("value"))
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    CoreError::Invalid("ax-action `set_value` requires a `text` field.".into())
                })?
                .to_owned();
            AxAction::SetValue { value }
        }
        "focus" => AxAction::Focus,
        "raise" => AxAction::Raise,
        "show_menu" | "show-menu" => AxAction::ShowMenu,
        "increment" => AxAction::Increment,
        "decrement" => AxAction::Decrement,
        "scroll_to_visible" | "scroll-to-visible" => AxAction::ScrollToVisible,
        other => {
            return Err(CoreError::Invalid(format!(
                "Unsupported ax-action `{other}`."
            )));
        }
    };
    Ok((action_name.to_owned(), action))
}

fn parse_pointer_action(args: &Value) -> Result<(String, PointerAction)> {
    let kind = opt_str(args, "kind")
        .or_else(|| opt_str(args, "type"))
        .or_else(|| opt_str(args, "action"))
        .ok_or_else(|| CoreError::Invalid("pointer requires a `kind` field.".into()))?;
    let action = match kind.to_ascii_lowercase().as_str() {
        "click" => PointerAction::Click {
            x: req_f64(args, "x")?,
            y: req_f64(args, "y")?,
            button: PointerButton::Left,
            click_count: 1,
        },
        "double_click" | "double-click" => PointerAction::Click {
            x: req_f64(args, "x")?,
            y: req_f64(args, "y")?,
            button: PointerButton::Left,
            click_count: 2,
        },
        "right_click" | "right-click" => PointerAction::Click {
            x: req_f64(args, "x")?,
            y: req_f64(args, "y")?,
            button: PointerButton::Right,
            click_count: 1,
        },
        "hover" | "move" => PointerAction::Move {
            x: req_f64(args, "x")?,
            y: req_f64(args, "y")?,
        },
        "drag" => PointerAction::Drag {
            from_x: req_f64(args, "from_x")?,
            from_y: req_f64(args, "from_y")?,
            to_x: req_f64(args, "to_x")?,
            to_y: req_f64(args, "to_y")?,
            button: PointerButton::Left,
        },
        "scroll" => PointerAction::Scroll {
            x: opt_f64(args, "x", 500.0)?,
            y: opt_f64(args, "y", 500.0)?,
            delta_x: opt_f64(args, "delta_x", 0.0)?,
            delta_y: opt_f64(args, "delta_y", 0.0)?,
        },
        other => {
            return Err(CoreError::Invalid(format!(
                "Unsupported pointer kind `{other}`."
            )));
        }
    };
    Ok((kind.to_owned(), action))
}

fn parse_modifiers(args: &Value) -> Result<Vec<KeyModifier>> {
    let Some(items) = args.get("modifiers").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let raw = item
            .as_str()
            .ok_or_else(|| CoreError::Invalid("Key modifier must be a string.".into()))?;
        let modifier = match raw.to_ascii_lowercase().as_str() {
            "shift" => KeyModifier::Shift,
            "control" | "ctrl" => KeyModifier::Control,
            "alt" | "option" => KeyModifier::Alt,
            "meta" | "cmd" | "command" | "super" => KeyModifier::Meta,
            other => {
                return Err(CoreError::Invalid(format!(
                    "Unsupported key modifier `{other}`."
                )));
            }
        };
        out.push(modifier);
    }
    Ok(out)
}

fn parse_key_action(args: &Value) -> Result<KeyAction> {
    let kind = opt_str(args, "kind")
        .or_else(|| opt_str(args, "type"))
        .or_else(|| opt_str(args, "action"));
    match kind.map(str::to_ascii_lowercase).as_deref() {
        Some("press_key" | "press") => {
            let key = opt_str(args, "key")
                .ok_or_else(|| CoreError::Invalid("key press requires a `key` field.".into()))?
                .to_owned();
            let modifiers = parse_modifiers(args)?;
            Ok(KeyAction::Press { key, modifiers })
        }
        Some("type_text" | "type") => {
            let text = args
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| CoreError::Invalid("key type_text requires a `text` field.".into()))?
                .to_owned();
            Ok(KeyAction::TypeText { text })
        }
        None => {
            if let Some(key) = opt_str(args, "key") {
                let modifiers = parse_modifiers(args)?;
                Ok(KeyAction::Press {
                    key: key.to_owned(),
                    modifiers,
                })
            } else if let Some(text) = args.get("text").and_then(Value::as_str) {
                Ok(KeyAction::TypeText {
                    text: text.to_owned(),
                })
            } else {
                Err(CoreError::Invalid(
                    "key action requires either `key` or `text`.".into(),
                ))
            }
        }
        Some(other) => Err(CoreError::Invalid(format!(
            "Unsupported key action `{other}`."
        ))),
    }
}

pub async fn perform_native(
    driver: &dyn DesktopDriver,
    command: &str,
    target: &str,
    args: &Value,
) -> Result<Value> {
    match command {
        "status" => {
            let diag = driver.permissions().await.map_err(map_error)?;
            Ok(json!({
                "permissions": permissions_to_contract(&diag),
                "diagnostics": diag,
            }))
        }
        "list-apps" => {
            let apps = driver.list_apps().await.map_err(map_error)?;
            let mapped: Vec<Value> = apps.iter().map(app_to_json).collect();
            Ok(json!({ "apps": mapped }))
        }
        "list-windows" => {
            let app_id = resolve_app_id(target, args)
                .ok_or_else(|| CoreError::Invalid("list-windows requires an app_id.".into()))?;
            let windows = driver.list_windows(&app_id).await.map_err(map_error)?;
            Ok(json!({ "windows": windows }))
        }
        "observe-window" => {
            let window_id = resolve_window_id(driver, target, args).await?;
            let options = parse_observe_options(args);
            let obs = driver
                .observe_window(window_id, options)
                .await
                .map_err(map_error)?;
            Ok(observation_to_json(&obs))
        }
        "ax-action" => {
            let window_id = resolve_window_id(driver, target, args).await?;
            let snapshot_id = opt_str(args, "snapshot_id")
                .ok_or_else(|| CoreError::Invalid("ax-action requires `snapshot_id`.".into()))?;
            let element_id = opt_str(args, "element_id")
                .ok_or_else(|| CoreError::Invalid("ax-action requires `element_id`.".into()))?;
            let (action_name, action) = parse_ax_action(args)?;
            driver
                .ax_action(window_id, snapshot_id, element_id, action)
                .await
                .map_err(map_error)?;
            Ok(json!({
                "ok": true,
                "window_id": window_id,
                "snapshot_id": snapshot_id,
                "element_id": element_id,
                "action": action_name,
            }))
        }
        "pointer" => {
            let window_id = resolve_window_id(driver, target, args).await?;
            let (kind, action) = parse_pointer_action(args)?;
            driver.pointer(window_id, action).await.map_err(map_error)?;
            Ok(json!({
                "ok": true,
                "window_id": window_id,
                "kind": kind,
            }))
        }
        "key" => {
            let window_id = resolve_window_id(driver, target, args).await?;
            let action = parse_key_action(args)?;
            driver.key(window_id, action).await.map_err(map_error)?;
            Ok(json!({
                "ok": true,
                "window_id": window_id,
            }))
        }
        "paste" => {
            let window_id = resolve_window_id(driver, target, args).await?;
            let text = args
                .get("text")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| super::string_args(args).into_iter().next())
                .ok_or_else(|| CoreError::Invalid("paste requires a `text` field.".into()))?;
            let options = PasteOptions {
                paste_read_timeout_ms: args
                    .get("paste_read_timeout_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(1000),
                restore_clipboard: args
                    .get("restore_clipboard")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
            };
            let result = driver
                .paste(window_id, &text, options)
                .await
                .map_err(map_error)?;
            serde_json::to_value(result).map_err(|err| CoreError::Internal(err.to_string()))
        }
        "activate-window" | "focus-window" => {
            let window_id = resolve_window_id(driver, target, args).await?;
            driver.activate_window(window_id).await.map_err(map_error)?;
            Ok(json!({
                "ok": true,
                "window_id": window_id,
            }))
        }
        other => Err(CoreError::Invalid(format!(
            "{other} is not a native desktop command."
        ))),
    }
}
