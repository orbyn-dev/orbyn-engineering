//! Argument and action payload parsers and JSON converters for native desktop commands.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use orbyn_computer::{
    AxAction, ComputerError, KeyAction, KeyModifier, NativeApp, ObserveOptions,
    PermissionDiagnostics, PermissionStatus, PointerAction, PointerButton, WindowObservation,
};
use orbyn_contracts::SystemPermissionStatus;
use serde_json::{Value, json};

use crate::error::{CoreError, Result};

pub fn plain_permission_status(
    accessibility: bool,
    screen_recording: bool,
    microphone: bool,
    detail: Option<String>,
) -> SystemPermissionStatus {
    SystemPermissionStatus {
        accessibility,
        screen_recording,
        microphone,
        platform: std::env::consts::OS.to_owned(),
        detail,
        helper_running: None,
        helper_bundle_id: None,
        helper_bundle_path: None,
        helper_installed: None,
        ad_hoc_signed: None,
        screen_recording_requires_relaunch: None,
    }
}

pub fn permissions_to_contract(diag: &PermissionDiagnostics) -> SystemPermissionStatus {
    let detail = if diag.notes.is_empty() {
        None
    } else {
        Some(diag.notes.join("; "))
    };
    plain_permission_status(
        diag.accessibility == PermissionStatus::Granted,
        diag.screen_recording == PermissionStatus::Granted,
        false,
        detail,
    )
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

pub(super) fn opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub(super) fn opt_u64(args: &Value, key: &str) -> Result<Option<u64>> {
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

pub(super) fn parse_observe_options(args: &Value) -> ObserveOptions {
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

pub(super) fn parse_ax_action(args: &Value) -> Result<(String, AxAction)> {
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

/// Validates `pointer` kind and coordinate pairing before invoking semantic target grounding.
pub(super) fn pointer_needs_target_grounding(args: &Value) -> Result<bool> {
    let kind = opt_str(args, "kind")
        .or_else(|| opt_str(args, "type"))
        .or_else(|| opt_str(args, "action"))
        .ok_or_else(|| CoreError::Invalid("pointer requires a `kind` field.".into()))?;
    let lower = kind.to_ascii_lowercase();
    if !matches!(
        lower.as_str(),
        "click"
            | "double_click"
            | "double-click"
            | "right_click"
            | "right-click"
            | "hover"
            | "move"
            | "drag"
            | "scroll"
    ) {
        return Err(CoreError::Invalid(format!(
            "Unsupported pointer kind `{kind}`."
        )));
    }
    let has_x = args.get("x").is_some_and(|v| !v.is_null());
    let has_y = args.get("y").is_some_and(|v| !v.is_null());
    if has_x != has_y {
        return Err(CoreError::Invalid(
            "pointer requires both `x` and `y`, or omit both when using `target`.".into(),
        ));
    }
    Ok(lower != "drag" && !has_x && opt_str(args, "target").is_some())
}

pub(super) fn parse_pointer_action(args: &Value) -> Result<(String, PointerAction)> {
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

pub(super) fn parse_key_action(args: &Value) -> Result<KeyAction> {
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
