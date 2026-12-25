//! Overlay landmark derivation, command validation, Guide-Only draw, and pre-click visual feedback.

pub(super) mod draw;
pub(super) mod feedback;

use std::sync::Arc;
use std::time::Duration;

use orbyn_computer::AxElement;
use orbyn_contracts::{DesktopOverlayCommand, OverlayLandmark, OverlayPoint, OverlayRect};
use serde_json::{Value, json};

use crate::error::{CoreError, Result};
use crate::host::shell::ShellBridge;

/// Maximum number of landmarks accepted or derived in one overlay command.
pub const MAX_OVERLAY_LANDMARKS: usize = 200;

/// Maximum byte length accepted for any overlay label.
pub const MAX_OVERLAY_LABEL_BYTES: usize = 256;

/// Maximum byte length accepted for an overlay answer card body.
pub const MAX_OVERLAY_ANSWER_BODY_BYTES: usize = 1024;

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

pub fn validate_command(cmd: &DesktopOverlayCommand) -> Result<()> {
    match cmd {
        DesktopOverlayCommand::Mark { rect, label } => {
            validate_rect(rect, "rect")?;
            validate_label(label.as_deref(), "label")?;
        }
        DesktopOverlayCommand::Circle {
            x,
            y,
            radius,
            label,
        } => {
            validate_finite(*x, "x")?;
            validate_finite(*y, "y")?;
            validate_finite(*radius, "radius")?;
            if *radius <= 0.0 {
                return Err(CoreError::Invalid(
                    "Overlay circle radius must be positive.".into(),
                ));
            }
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
        DesktopOverlayCommand::AnswerCard { x, y, title, body } => {
            validate_finite(*x, "x")?;
            validate_finite(*y, "y")?;
            validate_label(title.as_deref(), "title")?;
            if body.trim().is_empty() {
                return Err(CoreError::Invalid(
                    "Overlay answer card body must not be empty.".into(),
                ));
            }
            if body.len() > MAX_OVERLAY_ANSWER_BODY_BYTES {
                return Err(CoreError::Invalid(format!(
                    "Overlay answer card body exceeds maximum length of {MAX_OVERLAY_ANSWER_BODY_BYTES} bytes."
                )));
            }
        }
        DesktopOverlayCommand::PreClickRipple { x, y } => {
            validate_finite(*x, "x")?;
            validate_finite(*y, "y")?;
        }
        DesktopOverlayCommand::Clear => {}
    }
    Ok(())
}

pub fn validate_overlay_command(args: &Value) -> Result<DesktopOverlayCommand> {
    let raw = args.get("command").unwrap_or(args);
    let cmd: DesktopOverlayCommand = serde_json::from_value(raw.clone())
        .map_err(|err| CoreError::Invalid(format!("Invalid desktop overlay command: {err}")))?;
    validate_command(&cmd)?;
    Ok(cmd)
}

/// How long one overlay command waits for the desktop shell to acknowledge it.
const OVERLAY_ACK_TIMEOUT: Duration = Duration::from_secs(5);

fn overlay_unavailable() -> CoreError {
    CoreError::Computer("Desktop overlay dispatch is unavailable without the desktop app.".into())
}

struct OverlayRequest<'a> {
    shell: &'a Arc<ShellBridge>,
    id: String,
}

impl Drop for OverlayRequest<'_> {
    fn drop(&mut self) {
        self.shell.forget_page(&self.id);
    }
}

/// Non-blocking fire-and-forget dispatch of visual feedback (such as `PreClickRipple` or a
/// brief target highlight) to the desktop shell without blocking input dispatch.
pub fn send_visual_feedback(shell: Option<&Arc<ShellBridge>>, command: DesktopOverlayCommand) {
    let Some(shell) = shell else {
        return;
    };
    if validate_command(&command).is_err() {
        return;
    }
    let _ = shell.send(json!({
        "type": "computer_overlay_dispatch",
        "request_id": crate::util::new_id(),
        "command": command,
    }));
}

/// Sends one validated `DesktopOverlayCommand` to the desktop shell and awaits its acknowledgement.
pub async fn dispatch_command_to_shell(
    shell: Option<&Arc<ShellBridge>>,
    overlay_command: DesktopOverlayCommand,
    stopped: bool,
) -> Result<Value> {
    validate_command(&overlay_command)?;
    let mut result = json!({ "overlay": true, "command": &overlay_command });
    if stopped {
        result["stopped"] = json!(true);
    }
    let shell = shell.ok_or_else(overlay_unavailable)?;
    let request_id = crate::util::new_id();
    let _request = OverlayRequest {
        shell,
        id: request_id.clone(),
    };
    let answer = shell
        .ask_page(
            json!({
                "type": "computer_overlay_dispatch",
                "request_id": request_id,
                "command": overlay_command,
            }),
            &request_id,
        )
        .map_err(|_| overlay_unavailable())?;
    let answer = match tokio::time::timeout(OVERLAY_ACK_TIMEOUT, answer).await {
        Ok(Ok(answer)) => answer,
        _ => {
            return Err(CoreError::Computer(
                "The desktop shell did not acknowledge the overlay command.".into(),
            ));
        }
    };
    if answer.get("ok").and_then(Value::as_bool) != Some(true) {
        let reason = answer
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("the shell refused it");
        return Err(CoreError::Computer(format!(
            "The desktop shell could not draw the overlay: {reason}."
        )));
    }
    Ok(result)
}

/// Sends one overlay command to the desktop shell and returns success only after its answer.
pub async fn dispatch_to_shell(
    shell: Option<&Arc<ShellBridge>>,
    command: &str,
    payload: &Value,
) -> Result<Value> {
    let stopped = command == "overlay.stop"
        || (command == "overlay.clear"
            && payload.get("stopped").and_then(Value::as_bool) == Some(true));
    let overlay_command = match command {
        "overlay.annotate" => validate_overlay_command(payload)?,
        "overlay.clear" | "overlay.stop" => DesktopOverlayCommand::Clear,
        other => {
            return Err(CoreError::Invalid(format!(
                "{other} is not a desktop overlay command."
            )));
        }
    };
    dispatch_command_to_shell(shell, overlay_command, stopped).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::shell::ShellBridge;

    #[tokio::test]
    async fn overlay_dispatch_requires_a_successful_shell_acknowledgement() {
        let shell = Arc::new(ShellBridge::default());
        let (lines, mut sent) = tokio::sync::mpsc::unbounded_channel();
        shell.attach(lines);
        let responder = shell.clone();
        tokio::spawn(async move {
            let line = sent.recv().await.unwrap();
            let id = line["request_id"].as_str().unwrap();
            responder.on_line(
                &json!({"type":"computer_overlay_answer","request_id":id,"ok":false,"error":"invalid_rect"})
                    .to_string(),
            );
        });
        let payload = json!({ "command": { "kind": "clear" } });
        assert!(matches!(
            dispatch_to_shell(Some(&shell), "overlay.annotate", &payload).await,
            Err(CoreError::Computer(message)) if message.contains("invalid_rect")
        ));
    }
}
