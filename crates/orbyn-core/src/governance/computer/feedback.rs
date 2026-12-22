//! Automatic non-blocking visual feedback (`PreClickRipple` + target highlight) emitted to
//! the click-through overlay right before mutating pointer or accessibility actions execute.

use std::sync::Arc;

use orbyn_computer::normalize::denormalize_point;
use orbyn_computer::{AxAction, DesktopDriver, NormalizedRect, PointerAction, Rect};
use orbyn_contracts::{DesktopOverlayCommand, OverlayPoint, OverlayRect};

use super::overlay::send_visual_feedback;
use super::resolver::ResolvedUiTarget;
use crate::host::shell::ShellBridge;

/// Converts a normalized `0..=1000` window rect into logical desktop screen coordinates.
pub(super) fn normalized_rect_to_screen(rect: NormalizedRect, window_bounds: Rect) -> OverlayRect {
    let x = window_bounds.x + (rect.x.clamp(0.0, 1000.0) / 1000.0) * window_bounds.width.max(0.0);
    let y = window_bounds.y + (rect.y.clamp(0.0, 1000.0) / 1000.0) * window_bounds.height.max(0.0);
    let width = (rect.width.clamp(0.0, 1000.0) / 1000.0) * window_bounds.width.max(0.0);
    let height = (rect.height.clamp(0.0, 1000.0) / 1000.0) * window_bounds.height.max(0.0);
    OverlayRect {
        x,
        y,
        width,
        height,
    }
}

/// Emits a non-blocking target highlight and `PreClickRipple` before `pointer` click/drag actions.
pub(super) async fn emit_pointer_feedback(
    driver: &dyn DesktopDriver,
    shell: Option<&Arc<ShellBridge>>,
    window_id: u64,
    action: &PointerAction,
    resolved: Option<&ResolvedUiTarget>,
) {
    let Some(shell) = shell else {
        return;
    };
    if !matches!(
        action,
        PointerAction::Click { .. } | PointerAction::Drag { .. }
    ) {
        return;
    }
    let Ok(window) = driver.resolve_window(window_id).await else {
        return;
    };
    match action {
        PointerAction::Click { x, y, .. } => {
            if let Some(hit) = resolved
                && let Some(bounds) = hit.bounds
            {
                send_visual_feedback(
                    Some(shell),
                    DesktopOverlayCommand::Mark {
                        rect: normalized_rect_to_screen(bounds, window.bounds),
                        label: hit.label.clone(),
                    },
                );
            }
            if let Ok((sx, sy)) = denormalize_point(*x, *y, window.bounds) {
                send_visual_feedback(
                    Some(shell),
                    DesktopOverlayCommand::PreClickRipple { x: sx, y: sy },
                );
            }
        }
        PointerAction::Drag {
            from_x,
            from_y,
            to_x,
            to_y,
            ..
        } => {
            if let (Ok((fx, fy)), Ok((tx, ty))) = (
                denormalize_point(*from_x, *from_y, window.bounds),
                denormalize_point(*to_x, *to_y, window.bounds),
            ) {
                send_visual_feedback(
                    Some(shell),
                    DesktopOverlayCommand::Arrow {
                        from: OverlayPoint { x: fx, y: fy },
                        to: OverlayPoint { x: tx, y: ty },
                        label: None,
                    },
                );
                send_visual_feedback(
                    Some(shell),
                    DesktopOverlayCommand::PreClickRipple { x: fx, y: fy },
                );
            }
        }
        _ => {}
    }
}

/// Emits a non-blocking target highlight and `PreClickRipple` before `ax-action` `press`/`confirm`.
pub(super) async fn emit_ax_feedback(
    driver: &dyn DesktopDriver,
    shell: Option<&Arc<ShellBridge>>,
    window_id: u64,
    action: &AxAction,
    resolved: Option<&ResolvedUiTarget>,
) {
    let Some(shell) = shell else {
        return;
    };
    if !matches!(action, AxAction::Press) {
        return;
    }
    let Ok(window) = driver.resolve_window(window_id).await else {
        return;
    };
    if let Some(hit) = resolved {
        if let Some(bounds) = hit.bounds {
            send_visual_feedback(
                Some(shell),
                DesktopOverlayCommand::Mark {
                    rect: normalized_rect_to_screen(bounds, window.bounds),
                    label: hit.label.clone(),
                },
            );
        }
        if let Ok((sx, sy)) = denormalize_point(hit.center_x, hit.center_y, window.bounds) {
            send_visual_feedback(
                Some(shell),
                DesktopOverlayCommand::PreClickRipple { x: sx, y: sy },
            );
        }
        return;
    }
    if window.bounds.width > 0.0 && window.bounds.height > 0.0 {
        send_visual_feedback(
            Some(shell),
            DesktopOverlayCommand::PreClickRipple {
                x: window.bounds.x + window.bounds.width * 0.5,
                y: window.bounds.y + window.bounds.height * 0.5,
            },
        );
    }
}
