//! Native Rust desktop driver dispatch and overlay command validation.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use orbyn_computer::{
    ComputerError, DesktopDriver, NativeApp, NativeWindow, ObserveOptions, PasteOptions,
    PermissionDiagnostics, PermissionStatus, WindowObservation,
};
use orbyn_contracts::SystemPermissionStatus;
use serde_json::{Value, json};

use super::ResolvedTarget;
use super::native_parse::{
    opt_str, opt_u64, parse_ax_action, parse_key_action, parse_observe_options,
    parse_pointer_action,
};
pub use super::overlay::validate_overlay_command;
use super::resolver::{self, VisionGrounder};
use crate::error::{CoreError, Result};

const NATIVE_COMMANDS: &[&str] = &[
    "status",
    "list-apps",
    "list-windows",
    "list-displays",
    "observe-window",
    "find",
    "screenshot",
    "launch",
    "wait",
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

/// Resolves the currently active application and its focused window without filtering protected apps,
/// so Layer 3 policy always sees and blocks protected foreground windows.
pub async fn active_window_target(driver: &dyn DesktopDriver) -> Result<Option<(String, u64)>> {
    let apps = match driver.list_apps().await {
        Ok(apps) => apps,
        Err(ComputerError::UnsupportedPlatform(_)) => return Ok(None),
        Err(err) => return Err(map_error(err)),
    };
    let Some(active) = apps.iter().find(|app| app.is_active) else {
        return Ok(None);
    };
    let windows = match driver.list_windows(&active.id).await {
        Ok(windows) => windows,
        Err(ComputerError::AppNotFound(_)) => return Ok(None),
        Err(err) => return Err(map_error(err)),
    };
    let Some(win) = windows
        .iter()
        .find(|w| w.is_focused)
        .or_else(|| windows.first())
    else {
        return Ok(None);
    };
    Ok(Some((active.id.clone(), win.id)))
}

async fn resolve_window_target(
    driver: &dyn DesktopDriver,
    window_id: u64,
) -> Result<ResolvedTarget> {
    let win = driver.resolve_window(window_id).await.map_err(map_error)?;
    let apps = driver.list_apps().await.ok().unwrap_or_default();
    let app = find_app_for_window(&apps, &win);
    let app_id = app
        .map(|a| a.id.clone())
        .filter(|id| !id.trim().is_empty())
        .unwrap_or_else(|| win.app_id.clone());
    Ok(ResolvedTarget {
        app_id,
        bundle_id: app.and_then(|a| a.bundle_id.clone()),
        app_name: app.map(|a| a.name.clone()),
        window_title: (!win.title.trim().is_empty()).then_some(win.title),
    })
}

fn app_resolved_target(app: &NativeApp) -> ResolvedTarget {
    ResolvedTarget {
        app_id: app.id.clone(),
        bundle_id: app.bundle_id.clone(),
        app_name: Some(app.name.clone()),
        window_title: None,
    }
}

/// Resolves the authoritative owning app/window metadata from the native driver before policy checks.
pub async fn resolve_target(
    driver: &dyn DesktopDriver,
    command: &str,
    target: &str,
    args: &Value,
) -> Result<Option<ResolvedTarget>> {
    match command {
        "observe-window" | "find" | "screenshot" | "ax-action" | "pointer" | "key" | "paste"
        | "activate-window" | "focus-window" => {
            if let Some(window_id) = explicit_window_id(target, args)? {
                return Ok(Some(resolve_window_target(driver, window_id).await?));
            }
            if let Some(app_ref) = resolve_app_id(target, args) {
                let apps = driver.list_apps().await.map_err(map_error)?;
                return Ok(find_app_by_ref(&apps, &app_ref).map(app_resolved_target));
            }
            if command == "find"
                && let Some((_, window_id)) = active_window_target(driver).await?
            {
                return Ok(Some(resolve_window_target(driver, window_id).await?));
            }
            Ok(None)
        }
        "list-windows" => {
            let Some(app_ref) = resolve_app_id(target, args) else {
                return Ok(None);
            };
            let apps = driver.list_apps().await.map_err(map_error)?;
            Ok(find_app_by_ref(&apps, &app_ref).map(app_resolved_target))
        }
        "launch" => {
            let Some(app_ref) = resolve_app_id(target, args) else {
                return Ok(None);
            };
            let apps = driver.list_apps().await.map_err(map_error)?;
            if let Some(app) = find_app_by_ref(&apps, &app_ref) {
                return Ok(Some(app_resolved_target(app)));
            }
            Ok(Some(ResolvedTarget {
                app_id: app_ref.clone(),
                bundle_id: app_ref.contains('.').then(|| app_ref.clone()),
                app_name: Some(app_ref),
                window_title: None,
            }))
        }
        _ => Ok(None),
    }
}

fn resolve_app_id(target: &str, args: &Value) -> Option<String> {
    if let Some(id) = opt_str(args, "app_id")
        .or_else(|| opt_str(args, "bundle_or_aumid"))
        .or_else(|| opt_str(args, "app"))
    {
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

pub async fn perform_native(
    driver: &dyn DesktopDriver,
    vision: &dyn VisionGrounder,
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
        "list-displays" => {
            let displays = driver.list_displays().await.map_err(map_error)?;
            Ok(json!({ "displays": displays }))
        }
        "launch" => {
            let app_ref = resolve_app_id(target, args)
                .ok_or_else(|| CoreError::Invalid("launch requires an app_id.".into()))?;
            let app = driver.launch_app(&app_ref).await.map_err(map_error)?;
            Ok(json!({
                "ok": true,
                "app": app_to_json(&app),
            }))
        }
        "screenshot" => {
            let screenshot = if explicit_window_id(target, args)?.is_some()
                || resolve_app_id(target, args).is_some()
            {
                let window_id = resolve_window_id(driver, target, args).await?;
                let obs = driver
                    .observe_window(
                        window_id,
                        ObserveOptions {
                            max_elements: 0,
                            max_depth: 0,
                            include_screenshot: true,
                            include_ocr: false,
                        },
                    )
                    .await
                    .map_err(map_error)?;
                obs.screenshot.ok_or_else(|| {
                    CoreError::Computer(format!("No screenshot captured for window {window_id}."))
                })?
            } else {
                let display_id = opt_u64(args, "display_id")?
                    .map(|id| {
                        u32::try_from(id)
                            .map_err(|_| CoreError::Invalid("display_id must fit in u32.".into()))
                    })
                    .transpose()?;
                driver
                    .capture_display(display_id)
                    .await
                    .map_err(map_error)?
            };
            Ok(json!({
                "png_base64": STANDARD.encode(&screenshot.png_bytes),
                "mime_type": orbyn_computer::screenshot::detect_mime_type(&screenshot.png_bytes),
                "width": screenshot.width,
                "height": screenshot.height,
                "scale_factor": screenshot.scale_factor,
            }))
        }
        "wait" => {
            let ms = opt_u64(args, "ms")?
                .or(opt_u64(args, "duration_ms")?)
                .or_else(|| target.trim().parse::<u64>().ok())
                .unwrap_or(500);
            if ms > 30_000 {
                return Err(CoreError::Invalid(
                    "wait duration must be between 0 and 30000 ms.".into(),
                ));
            }
            tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
            Ok(json!({
                "ok": true,
                "waited_ms": ms,
            }))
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
        "find" => {
            let semantic_target = opt_str(args, "target").ok_or_else(|| {
                CoreError::Invalid("find requires a `target` description.".into())
            })?;
            let window_id = if explicit_window_id(target, args)?.is_some()
                || resolve_app_id(target, args).is_some()
            {
                resolve_window_id(driver, target, args).await?
            } else {
                active_window_target(driver)
                    .await?
                    .map(|(_, wid)| wid)
                    .ok_or_else(|| {
                        CoreError::Computer("No active desktop window found to search.".into())
                    })?
            };
            let hit =
                resolver::resolve_target_in_window(driver, vision, window_id, semantic_target)
                    .await?;
            Ok(match hit {
                Some(h) => json!({
                    "found": true, "window_id": window_id, "target": semantic_target,
                    "center_x": h.center_x, "center_y": h.center_y,
                    "snapshot_id": h.snapshot_id, "element_id": h.element_id,
                    "role": h.role, "label": h.label, "bounds": h.bounds,
                    "confidence": h.confidence, "source": h.source, "match": h,
                }),
                None => json!({
                    "found": false, "window_id": window_id, "target": semantic_target, "match": null,
                }),
            })
        }
        "ax-action" => {
            let window_id = resolve_window_id(driver, target, args).await?;
            let (action_name, action) = parse_ax_action(args)?;
            let snap = opt_str(args, "snapshot_id").map(str::to_owned);
            let elem = opt_str(args, "element_id")
                .or_else(|| opt_str(args, "element_ref"))
                .map(str::to_owned);
            let (snapshot_id, element_id, resolved_hit) = match (snap, elem) {
                (Some(sid), Some(eid)) => (sid, eid, None),
                _ => {
                    let semantic = opt_str(args, "target").ok_or_else(|| {
                        CoreError::Invalid(
                            "ax-action requires `snapshot_id` and `element_id`, or `target`."
                                .into(),
                        )
                    })?;
                    let hit =
                        resolver::resolve_target_in_window(driver, vision, window_id, semantic)
                            .await?
                            .ok_or_else(|| {
                                CoreError::Computer(format!(
                                    "Could not find target `{semantic}` in window {window_id}."
                                ))
                            })?;
                    let (Some(sid), Some(eid)) = (hit.snapshot_id.clone(), hit.element_id.clone())
                    else {
                        return Err(CoreError::Computer(format!(
                            "Target `{semantic}` in window {window_id} has no accessibility element reference."
                        )));
                    };
                    (sid, eid, Some(hit))
                }
            };
            driver
                .ax_action(window_id, &snapshot_id, &element_id, action)
                .await
                .map_err(map_error)?;
            let mut out = json!({
                "ok": true, "window_id": window_id,
                "snapshot_id": snapshot_id, "element_id": element_id, "action": action_name,
            });
            if let Some(hit) = resolved_hit {
                out["resolved"] = json!(hit);
            }
            Ok(out)
        }
        "pointer" => {
            let window_id = resolve_window_id(driver, target, args).await?;
            let has_coords = args.get("x").is_some_and(|v| !v.is_null())
                && args.get("y").is_some_and(|v| !v.is_null());
            let mut resolved_hit = None;
            let effective_args = if !has_coords && let Some(semantic) = opt_str(args, "target") {
                let hit = resolver::resolve_target_in_window(driver, vision, window_id, semantic)
                    .await?
                    .ok_or_else(|| {
                        CoreError::Computer(format!(
                            "Could not find target `{semantic}` in window {window_id}."
                        ))
                    })?;
                let mut patched = args.as_object().cloned().unwrap_or_default();
                patched.insert("x".into(), json!(hit.center_x));
                patched.insert("y".into(), json!(hit.center_y));
                resolved_hit = Some(hit);
                Value::Object(patched)
            } else {
                args.clone()
            };
            let (kind, action) = parse_pointer_action(&effective_args)?;
            driver.pointer(window_id, action).await.map_err(map_error)?;
            let mut out = json!({ "ok": true, "window_id": window_id, "kind": kind });
            if let Some(hit) = resolved_hit {
                out["resolved"] = json!(hit);
            }
            Ok(out)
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
