//! Overlay landmark derivation and command validation.

use orbyn_computer::AxElement;
use orbyn_contracts::{DesktopOverlayCommand, OverlayLandmark, OverlayPoint, OverlayRect};
use serde_json::Value;

use crate::error::{CoreError, Result};

/// Maximum number of landmarks accepted or derived in one overlay command.
pub const MAX_OVERLAY_LANDMARKS: usize = 200;

/// Maximum byte length accepted for any overlay label.
pub const MAX_OVERLAY_LABEL_BYTES: usize = 256;

fn is_interactive_element(el: &AxElement) -> bool {
    if !el.enabled {
        return false;
    }
    if !el.actions.is_empty() {
        return true;
    }
    let role = el.role.to_ascii_lowercase();
    matches!(
        role.as_str(),
        "axbutton"
            | "button"
            | "axtextfield"
            | "axsecuretextfield"
            | "axtextarea"
            | "edit"
            | "axcheckbox"
            | "checkbox"
            | "axradiobutton"
            | "radiobutton"
            | "axpopupbutton"
            | "axcombobox"
            | "combobox"
            | "axmenuitem"
            | "menuitem"
            | "axlink"
            | "hyperlink"
            | "axtab"
            | "tabitem"
            | "axslider"
            | "slider"
    )
}

fn truncate_label(text: String) -> String {
    if text.len() <= MAX_OVERLAY_LABEL_BYTES {
        return text;
    }
    let mut end = MAX_OVERLAY_LABEL_BYTES;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

pub(super) fn derive_landmarks(elements: &[AxElement]) -> Vec<OverlayLandmark> {
    let mut landmarks = Vec::new();
    let mut next_id: u32 = 1;
    for el in elements {
        if landmarks.len() >= MAX_OVERLAY_LANDMARKS {
            break;
        }
        if !is_interactive_element(el) {
            continue;
        }
        let Some(bounds) = el.bounds else {
            continue;
        };
        if bounds.width <= 0.0 || bounds.height <= 0.0 {
            continue;
        }
        let label = el
            .title
            .clone()
            .or_else(|| el.label.clone())
            .or_else(|| Some(el.element_id.clone()))
            .map(truncate_label);
        landmarks.push(OverlayLandmark {
            id: next_id,
            rect: OverlayRect {
                x: bounds.x,
                y: bounds.y,
                width: bounds.width,
                height: bounds.height,
            },
            label,
        });
        next_id = next_id.saturating_add(1);
    }
    landmarks
}

fn validate_finite(value: f64, name: &str) -> Result<()> {
    if !value.is_finite() {
        return Err(CoreError::Invalid(format!(
            "Overlay coordinate {name} must be finite."
        )));
    }
    Ok(())
}

fn validate_point(pt: &OverlayPoint, prefix: &str) -> Result<()> {
    validate_finite(pt.x, &format!("{prefix}.x"))?;
    validate_finite(pt.y, &format!("{prefix}.y"))
}

fn validate_rect(rect: &OverlayRect, prefix: &str) -> Result<()> {
    validate_finite(rect.x, &format!("{prefix}.x"))?;
    validate_finite(rect.y, &format!("{prefix}.y"))?;
    validate_finite(rect.width, &format!("{prefix}.width"))?;
    validate_finite(rect.height, &format!("{prefix}.height"))?;
    if rect.width < 0.0 || rect.height < 0.0 {
        return Err(CoreError::Invalid(format!(
            "Overlay rect {prefix} dimensions must be non-negative."
        )));
    }
    Ok(())
}

fn validate_label(label: Option<&str>, field: &str) -> Result<()> {
    if let Some(text) = label
        && text.len() > MAX_OVERLAY_LABEL_BYTES
    {
        return Err(CoreError::Invalid(format!(
            "Overlay {field} exceeds maximum length of {MAX_OVERLAY_LABEL_BYTES} bytes."
        )));
    }
    Ok(())
}

pub fn validate_overlay_command(args: &Value) -> Result<DesktopOverlayCommand> {
    let raw = args.get("command").unwrap_or(args);
    let cmd: DesktopOverlayCommand = serde_json::from_value(raw.clone())
        .map_err(|err| CoreError::Invalid(format!("Invalid desktop overlay command: {err}")))?;
    match &cmd {
        DesktopOverlayCommand::Mark { rect, label } => {
            validate_rect(rect, "rect")?;
            validate_label(label.as_deref(), "label")?;
        }
        DesktopOverlayCommand::Arrow { from, to, label } => {
            validate_point(from, "from")?;
            validate_point(to, "to")?;
            validate_label(label.as_deref(), "label")?;
        }
        DesktopOverlayCommand::Landmarks { items } => {
            if items.len() > MAX_OVERLAY_LANDMARKS {
                return Err(CoreError::Invalid(format!(
                    "Overlay landmarks exceed maximum of {MAX_OVERLAY_LANDMARKS} items."
                )));
            }
            for (idx, item) in items.iter().enumerate() {
                validate_rect(&item.rect, &format!("items[{idx}].rect"))?;
                validate_label(item.label.as_deref(), &format!("items[{idx}].label"))?;
            }
        }
        DesktopOverlayCommand::PreClickRipple { x, y } => {
            validate_finite(*x, "x")?;
            validate_finite(*y, "y")?;
        }
        DesktopOverlayCommand::Clear => {}
    }
    Ok(cmd)
}
