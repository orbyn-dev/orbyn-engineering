//! Guide-Only `computer_draw` (`overlay.draw`) command resolver and dispatcher.
//!
//! Translates high-level visual guidance intents (`circle`, `arrow`, `step`, `label`, `answer`,
//! `clear`) — with optional semantic `@"target"` grounding via [`super::resolver`] — into
//! validated [`DesktopOverlayCommand`]s rendered on the click-through desktop overlay.

use std::sync::Arc;

use orbyn_computer::DesktopDriver;
use orbyn_computer::normalize::denormalize_point;
use orbyn_contracts::{DesktopOverlayCommand, OverlayLandmark, OverlayPoint, OverlayRect};
use serde_json::{Value, json};

use super::super::ResolvedTarget;
use super::super::native::{self, map_error};
use super::super::native_parse::{opt_str, opt_u64};
use super::super::resolver::{self, ResolvedUiTarget, VisionGrounder};
use super::dispatch_command_to_shell;
use super::feedback::normalized_rect_to_screen;
use crate::error::{CoreError, Result};
use crate::host::shell::ShellBridge;

const DEFAULT_CIRCLE_RADIUS: f64 = 28.0;
const DEFAULT_LABEL_WIDTH: f64 = 120.0;
const DEFAULT_LABEL_HEIGHT: f64 = 36.0;
const DEFAULT_STEP_SIZE: f64 = 40.0;
const DEFAULT_ARROW_OFFSET_X: f64 = 80.0;
const DEFAULT_ARROW_OFFSET_Y: f64 = 60.0;
const ARROW_DISPLAY_MARGIN: f64 = 16.0;

fn is_finite_positive_rect(b: &orbyn_computer::Rect) -> bool {
    b.x.is_finite()
        && b.y.is_finite()
        && b.width.is_finite()
        && b.height.is_finite()
        && b.width > 0.0
        && b.height > 0.0
}

fn containing_display_bounds(
    point: &OverlayPoint,
    displays: &[orbyn_computer::NativeDisplay],
) -> Option<orbyn_computer::Rect> {
    displays.iter().map(|d| d.bounds).find(|b| {
        is_finite_positive_rect(b)
            && point.x >= b.x
            && point.x < b.x + b.width
            && point.y >= b.y
            && point.y < b.y + b.height
    })
}

/// Computes a default arrow tail near `to` without clamping negative multi-monitor coordinates
/// into positive space; keeps the tail inside the target display when bounds are known.
fn default_arrow_tail(
    to: &OverlayPoint,
    display_bounds: Option<orbyn_computer::Rect>,
) -> OverlayPoint {
    let Some(b) = display_bounds.filter(is_finite_positive_rect) else {
        return OverlayPoint {
            x: to.x - DEFAULT_ARROW_OFFSET_X,
            y: to.y - DEFAULT_ARROW_OFFSET_Y,
        };
    };
    let axis = |v: f64, off: f64, origin: f64, span: f64| {
        let lo = origin + ARROW_DISPLAY_MARGIN;
        let hi = (origin + span - ARROW_DISPLAY_MARGIN).max(lo);
        let raw = v - off;
        if raw < lo {
            (v + off).clamp(lo, hi)
        } else {
            raw.clamp(lo, hi)
        }
    };
    OverlayPoint {
        x: axis(to.x, DEFAULT_ARROW_OFFSET_X, b.x, b.width),
        y: axis(to.y, DEFAULT_ARROW_OFFSET_Y, b.y, b.height),
    }
}

fn opt_f64_opt(args: &Value, key: &str) -> Result<Option<f64>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let val = v
                .as_f64()
                .ok_or_else(|| CoreError::Invalid(format!("Field {key} must be numeric.")))?;
            if !val.is_finite() {
                return Err(CoreError::Invalid(format!("Field {key} must be finite.")));
            }
            Ok(Some(val))
        }
    }
}

fn draw_needs_window(args: &Value) -> bool {
    opt_str(args, "target").is_some()
        || opt_str(args, "from_target").is_some()
        || opt_str(args, "to_target").is_some()
        || args.get("window_id").is_some_and(|v| !v.is_null())
        || opt_str(args, "app_id").is_some()
        || args
            .get("steps")
            .and_then(Value::as_array)
            .is_some_and(|items| items.iter().any(|item| opt_str(item, "target").is_some()))
}

/// Authoritatively resolves the owning app and concrete `window_id` before policy checks
/// when `overlay.draw` references a window, app, or semantic target, preserving Layer 3
/// protected-app / protected-window-title checks with zero TOCTOU.
pub(crate) async fn resolve_draw_target(
    driver: &dyn DesktopDriver,
    target: &str,
    args: &Value,
) -> Result<Option<ResolvedTarget>> {
    if !draw_needs_window(args) {
        return Ok(None);
    }
    let has_explicit_window =
        opt_u64(args, "window_id")?.is_some() || target.trim().parse::<u64>().is_ok();
    if !has_explicit_window {
        let app_ref = opt_str(args, "app_id").or_else(|| {
            let trimmed = target.trim();
            (!trimmed.is_empty()).then_some(trimmed)
        });
        if let Some(app_id) = app_ref
            && let Ok(windows) = driver.list_windows(app_id).await
            && let Some(win) = windows
                .iter()
                .find(|w| w.is_focused)
                .or_else(|| windows.first())
        {
            let win_id_str = win.id.to_string();
            let pinned_args = json!({ "window_id": win.id });
            return native::resolve_target(driver, "find", &win_id_str, &pinned_args).await;
        }
    }
    native::resolve_target(driver, "find", target, args).await
}

struct GroundedScreenTarget {
    center: OverlayPoint,
    rect: Option<OverlayRect>,
    hit: ResolvedUiTarget,
}

/// Reads the concrete `window_id` already resolved and pinned before policy evaluation.
/// Never re-queries the active window or window list to prevent Layer 3 TOCTOU bypass.
fn pinned_draw_window_id(target: &str, args: &Value) -> Result<u64> {
    if let Some(id) = opt_u64(args, "window_id")? {
        return Ok(id);
    }
    if let Ok(id) = target.trim().parse::<u64>() {
        return Ok(id);
    }
    Err(CoreError::Invalid(
        "Semantic draw target requires a pinned window_id (no open window was resolved before policy evaluation).".into(),
    ))
}

async fn ground_semantic_to_screen(
    driver: &dyn DesktopDriver,
    vision: &dyn VisionGrounder,
    target: &str,
    args: &Value,
    semantic: &str,
) -> Result<GroundedScreenTarget> {
    let window_id = pinned_draw_window_id(target, args)?;
    let window = driver.resolve_window(window_id).await.map_err(map_error)?;
    let hit = resolver::resolve_target_in_window(driver, vision, window_id, semantic)
        .await?
        .ok_or_else(|| {
            CoreError::Computer(format!(
                "Could not find target `{semantic}` in window {window_id}."
            ))
        })?;
    let (cx, cy) =
        denormalize_point(hit.center_x, hit.center_y, window.bounds).map_err(map_error)?;
    let rect = hit
        .bounds
        .map(|b| normalized_rect_to_screen(b, window.bounds));
    Ok(GroundedScreenTarget {
        center: OverlayPoint { x: cx, y: cy },
        rect,
        hit,
    })
}

fn rect_around_point(x: f64, y: f64, width: f64, height: f64) -> OverlayRect {
    OverlayRect {
        x: x - width * 0.5,
        y: y - height * 0.5,
        width,
        height,
    }
}

async fn build_step_landmarks(
    driver: &dyn DesktopDriver,
    vision: &dyn VisionGrounder,
    target: &str,
    args: &Value,
    resolved: &mut Vec<ResolvedUiTarget>,
) -> Result<DesktopOverlayCommand> {
    if let Some(raw_steps) = args.get("steps").and_then(Value::as_array) {
        if raw_steps.is_empty() {
            return Err(CoreError::Invalid(
                "draw `step` with `steps` requires at least one step item.".into(),
            ));
        }
        let mut items = Vec::with_capacity(raw_steps.len());
        for (idx, step) in raw_steps.iter().enumerate() {
            let id = opt_u64(step, "step_number")?
                .or(opt_u64(step, "id")?)
                .unwrap_or((idx + 1) as u64);
            let id = u32::try_from(id)
                .map_err(|_| CoreError::Invalid("step id must fit in u32.".into()))?;
            let label = opt_str(step, "label")
                .or_else(|| opt_str(step, "text"))
                .map(str::to_owned);
            let rect = if let Some(semantic) = opt_str(step, "target") {
                let grounded =
                    ground_semantic_to_screen(driver, vision, target, args, semantic).await?;
                resolved.push(grounded.hit);
                grounded.rect.unwrap_or_else(|| {
                    rect_around_point(
                        grounded.center.x,
                        grounded.center.y,
                        DEFAULT_STEP_SIZE,
                        DEFAULT_STEP_SIZE,
                    )
                })
            } else {
                let x = opt_f64_opt(step, "x")?.ok_or_else(|| {
                    CoreError::Invalid("step item requires `target` or `x`/`y`.".into())
                })?;
                let y = opt_f64_opt(step, "y")?.ok_or_else(|| {
                    CoreError::Invalid("step item requires `target` or `x`/`y`.".into())
                })?;
                let w = opt_f64_opt(step, "width")?.unwrap_or(DEFAULT_STEP_SIZE);
                let h = opt_f64_opt(step, "height")?.unwrap_or(DEFAULT_STEP_SIZE);
                OverlayRect {
                    x,
                    y,
                    width: w,
                    height: h,
                }
            };
            items.push(OverlayLandmark { id, rect, label });
        }
        return Ok(DesktopOverlayCommand::Landmarks { items });
    }

    let id = opt_u64(args, "step_number")?
        .or(opt_u64(args, "id")?)
        .unwrap_or(1);
    let id =
        u32::try_from(id).map_err(|_| CoreError::Invalid("step id must fit in u32.".into()))?;
    let label = opt_str(args, "label")
        .or_else(|| opt_str(args, "text"))
        .map(str::to_owned);
    let rect = if let Some(semantic) = opt_str(args, "target") {
        let grounded = ground_semantic_to_screen(driver, vision, target, args, semantic).await?;
        resolved.push(grounded.hit);
        grounded.rect.unwrap_or_else(|| {
            rect_around_point(
                grounded.center.x,
                grounded.center.y,
                DEFAULT_STEP_SIZE,
                DEFAULT_STEP_SIZE,
            )
        })
    } else {
        let x = opt_f64_opt(args, "x")?.ok_or_else(|| {
            CoreError::Invalid("draw `step` requires `target` or `x`/`y`.".into())
        })?;
        let y = opt_f64_opt(args, "y")?.ok_or_else(|| {
            CoreError::Invalid("draw `step` requires `target` or `x`/`y`.".into())
        })?;
        let w = opt_f64_opt(args, "width")?.unwrap_or(DEFAULT_STEP_SIZE);
        let h = opt_f64_opt(args, "height")?.unwrap_or(DEFAULT_STEP_SIZE);
        OverlayRect {
            x,
            y,
            width: w,
            height: h,
        }
    };
    Ok(DesktopOverlayCommand::Landmarks {
        items: vec![OverlayLandmark { id, rect, label }],
    })
}

/// Executes one Guide-Only `overlay.draw` (`computer_draw`) command.
pub(crate) async fn perform_draw(
    driver: &dyn DesktopDriver,
    vision: &dyn VisionGrounder,
    shell: Option<&Arc<ShellBridge>>,
    target: &str,
    args: &Value,
) -> Result<Value> {
    let kind = opt_str(args, "kind")
        .ok_or_else(|| CoreError::Invalid("computer_draw requires a `kind` field.".into()))?;
    let mut resolved = Vec::new();
    let label = opt_str(args, "label").map(str::to_owned);

    let overlay_cmd = match kind.to_ascii_lowercase().as_str() {
        "clear" => DesktopOverlayCommand::Clear,
        "circle" => {
            let (center, auto_radius) = if let Some(semantic) = opt_str(args, "target") {
                let grounded =
                    ground_semantic_to_screen(driver, vision, target, args, semantic).await?;
                let auto_r = grounded
                    .rect
                    .map(|r| (r.width.max(r.height) * 0.5 + 8.0).clamp(16.0, 160.0))
                    .unwrap_or(DEFAULT_CIRCLE_RADIUS);
                resolved.push(grounded.hit);
                (grounded.center, auto_r)
            } else {
                let x = opt_f64_opt(args, "x")?.ok_or_else(|| {
                    CoreError::Invalid("draw `circle` requires `target` or `x`/`y`.".into())
                })?;
                let y = opt_f64_opt(args, "y")?.ok_or_else(|| {
                    CoreError::Invalid("draw `circle` requires `target` or `x`/`y`.".into())
                })?;
                let w = opt_f64_opt(args, "width")?;
                let h = opt_f64_opt(args, "height")?;
                let auto_r = match (w, h) {
                    (Some(w), Some(h)) => (w.max(h) * 0.5).max(8.0),
                    _ => DEFAULT_CIRCLE_RADIUS,
                };
                (OverlayPoint { x, y }, auto_r)
            };
            let radius = opt_f64_opt(args, "radius")?.unwrap_or(auto_radius);
            DesktopOverlayCommand::Circle {
                x: center.x,
                y: center.y,
                radius,
                label: label.or_else(|| opt_str(args, "text").map(str::to_owned)),
            }
        }
        "arrow" => {
            let to = if let Some(semantic) =
                opt_str(args, "to_target").or_else(|| opt_str(args, "target"))
            {
                let grounded =
                    ground_semantic_to_screen(driver, vision, target, args, semantic).await?;
                resolved.push(grounded.hit);
                grounded.center
            } else {
                let tx = opt_f64_opt(args, "to_x")?
                    .or(opt_f64_opt(args, "x")?)
                    .ok_or_else(|| {
                        CoreError::Invalid(
                            "draw `arrow` requires `to_target`/`target` or `to_x`/`to_y`.".into(),
                        )
                    })?;
                let ty = opt_f64_opt(args, "to_y")?
                    .or(opt_f64_opt(args, "y")?)
                    .ok_or_else(|| {
                        CoreError::Invalid(
                            "draw `arrow` requires `to_target`/`target` or `to_x`/`to_y`.".into(),
                        )
                    })?;
                OverlayPoint { x: tx, y: ty }
            };
            let from = if let Some(semantic) = opt_str(args, "from_target") {
                let grounded =
                    ground_semantic_to_screen(driver, vision, target, args, semantic).await?;
                resolved.push(grounded.hit);
                grounded.center
            } else if let (Some(fx), Some(fy)) =
                (opt_f64_opt(args, "from_x")?, opt_f64_opt(args, "from_y")?)
            {
                OverlayPoint { x: fx, y: fy }
            } else {
                let displays = driver.list_displays().await.unwrap_or_default();
                default_arrow_tail(&to, containing_display_bounds(&to, &displays))
            };
            DesktopOverlayCommand::Arrow {
                from,
                to,
                label: label.or_else(|| opt_str(args, "text").map(str::to_owned)),
            }
        }
        "step" => build_step_landmarks(driver, vision, target, args, &mut resolved).await?,
        "label" => {
            let text = label
                .or_else(|| opt_str(args, "text").map(str::to_owned))
                .ok_or_else(|| {
                    CoreError::Invalid("draw `label` requires a `label` or `text` field.".into())
                })?;
            let rect = if let Some(semantic) = opt_str(args, "target") {
                let grounded =
                    ground_semantic_to_screen(driver, vision, target, args, semantic).await?;
                resolved.push(grounded.hit);
                grounded.rect.unwrap_or_else(|| {
                    rect_around_point(
                        grounded.center.x,
                        grounded.center.y,
                        DEFAULT_LABEL_WIDTH,
                        DEFAULT_LABEL_HEIGHT,
                    )
                })
            } else {
                let x = opt_f64_opt(args, "x")?.ok_or_else(|| {
                    CoreError::Invalid("draw `label` requires `target` or `x`/`y`.".into())
                })?;
                let y = opt_f64_opt(args, "y")?.ok_or_else(|| {
                    CoreError::Invalid("draw `label` requires `target` or `x`/`y`.".into())
                })?;
                let w = opt_f64_opt(args, "width")?.unwrap_or(DEFAULT_LABEL_WIDTH);
                let h = opt_f64_opt(args, "height")?.unwrap_or(DEFAULT_LABEL_HEIGHT);
                OverlayRect {
                    x,
                    y,
                    width: w,
                    height: h,
                }
            };
            DesktopOverlayCommand::Mark {
                rect,
                label: Some(text),
            }
        }
        "answer" => {
            let body = opt_str(args, "body")
                .or_else(|| opt_str(args, "text"))
                .or_else(|| opt_str(args, "label"))
                .ok_or_else(|| {
                    CoreError::Invalid("draw `answer` requires a `body` or `text` field.".into())
                })?
                .to_owned();
            let title = opt_str(args, "title").map(str::to_owned);
            let pos = if let Some(semantic) = opt_str(args, "target") {
                let grounded =
                    ground_semantic_to_screen(driver, vision, target, args, semantic).await?;
                let anchor = grounded
                    .rect
                    .map(|r| OverlayPoint {
                        x: r.x,
                        y: r.y + r.height + 10.0,
                    })
                    .unwrap_or(grounded.center);
                resolved.push(grounded.hit);
                anchor
            } else {
                OverlayPoint {
                    x: opt_f64_opt(args, "x")?.unwrap_or(40.0),
                    y: opt_f64_opt(args, "y")?.unwrap_or(64.0),
                }
            };
            DesktopOverlayCommand::AnswerCard {
                x: pos.x,
                y: pos.y,
                title,
                body,
            }
        }
        other => {
            return Err(CoreError::Invalid(format!(
                "Unsupported computer_draw kind `{other}`."
            )));
        }
    };

    let mut out = dispatch_command_to_shell(shell, overlay_cmd, false).await?;
    if !resolved.is_empty()
        && let Some(obj) = out.as_object_mut()
    {
        obj.insert("resolved".into(), json!(resolved));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_computer::{NativeDisplay, Rect};

    #[test]
    fn default_arrow_tail_preserves_negative_secondary_monitor_coordinates() {
        let disp = |id, x, y, w, h| NativeDisplay {
            id,
            bounds: Rect::new(x, y, w, h),
            is_main: id == 1,
            scale_factor: 1.0,
        };
        let pt = |x, y| OverlayPoint { x, y };
        let displays = [
            disp(1, 0.0, 0.0, 1440.0, 900.0),
            disp(2, -1920.0, -180.0, 1920.0, 1080.0),
            disp(3, 0.0, -1080.0, 1920.0, 1080.0),
        ];

        // Interior negative-X, top-left corner flip inside negative monitor, negative-Y stacked monitor.
        for (to, expected) in [
            (pt(-600.0, 200.0), pt(-680.0, 140.0)),
            (pt(-1900.0, -160.0), pt(-1820.0, -100.0)),
            (pt(400.0, -500.0), pt(320.0, -560.0)),
        ] {
            let tail = default_arrow_tail(&to, containing_display_bounds(&to, &displays));
            assert_eq!(tail, expected);
        }
        // Fallback when display list is unavailable or bounds are non-finite preserves negative coordinates.
        assert_eq!(
            default_arrow_tail(&pt(-600.0, 200.0), None),
            pt(-680.0, 140.0)
        );
        assert_eq!(
            default_arrow_tail(
                &pt(-600.0, 200.0),
                Some(Rect::new(f64::NAN, 0.0, 1920.0, 1080.0))
            ),
            pt(-680.0, 140.0)
        );
        assert_eq!(
            containing_display_bounds(&pt(10.0, 10.0), &[disp(9, 0.0, 0.0, f64::INFINITY, 100.0)]),
            None
        );
    }
}
