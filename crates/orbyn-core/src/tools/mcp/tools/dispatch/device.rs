use orbyn_contracts::{DeviceActionInput, DeviceActionOutput};
use serde_json::{Value, json};

use super::super::{device_button, device_orientation, hinge_angle, hinge_preset, text};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::store::AuditRecord;
use crate::tools::mcp::McpBinding;

/// The most base64 image one tool reply can carry under its 256 KiB limit, with room for the
/// device row and the rest of the answer. A cut reply would not parse.
const MAX_TOOL_IMAGE_BASE64_BYTES: usize = 192 * 1024;

/// The screenshot tool's answer: the device route's own output. A screenshot over the reply
/// limit was still taken and read back, so the answer keeps the device and says the image's
/// size instead of carrying bytes that a cut reply would lose.
fn screenshot_value(output: DeviceActionOutput) -> Result<Value> {
    let mut answer = serde_json::to_value(&output)?;
    let Some(image) = output.image else {
        return Ok(answer);
    };
    if image.len() <= MAX_TOOL_IMAGE_BASE64_BYTES {
        return Ok(answer);
    }
    let map = answer
        .as_object_mut()
        .expect("a device action output is an object");
    let _ = map.remove("image");
    map.insert("image_base64_bytes".into(), json!(image.len()));
    map.insert(
        "note".into(),
        json!(format!(
            "The screenshot is {} bytes as base64. It is over the tool's 192 KiB image cap, so the image is left out.",
            image.len()
        )),
    );
    Ok(answer)
}

/// The device id an audit row may hold. The target is the caller's own text, so only a short
/// id with no path separator or control character is kept; anything else is recorded as "-" so a
/// path can never reach the audit row. The call itself still gets the id as given.
fn audit_device_target(id: &str) -> &str {
    if (1..=128).contains(&id.chars().count())
        && !id
            .chars()
            .any(|character| matches!(character, '/' | '\\') || character.is_control())
    {
        id
    } else {
        "-"
    }
}

impl Core {
    /// The device tools' own dispatch, kept out of [`Self::run_orbyn_tool`]'s match: the
    /// screenshot's device chain is the deepest future on the tool surface, and a debug build's
    /// frame for the general dispatcher (about 450 KiB here) must not sit under it (#1515).
    pub(super) async fn run_device_tool(
        &self,
        binding: &McpBinding,
        name: &str,
        args: &Value,
    ) -> Result<Value> {
        Ok(match name {
            "orbyn_device_list" => {
                // Rule 6: the row goes before the effect it describes, so it carries fixed
                // values only; the list's counts are the answer's, not the audit row's.
                self.audit_device_tool(binding, "device.tool.list", "", json!({}))?;
                // Boxed: the device call's future is deep, so it lives on the heap.
                let list = Box::pin(self.devices.list()).await;
                serde_json::to_value(&list)?
            }
            "orbyn_device_screenshot" => {
                let id = text(args, "device_id")?;
                // Rule 6: the row goes before the device call. The target is the caller's
                // text, so the sanitiser keeps a path or control character out of it.
                self.audit_device_tool(
                    binding,
                    "device.tool.screenshot",
                    audit_device_target(id),
                    json!({}),
                )?;
                let output =
                    Box::pin(self.devices.act(id, DeviceActionInput::Screenshot {})).await?;
                screenshot_value(output)?
            }
            "orbyn_device_fold" => {
                self.run_device_action(
                    binding,
                    args,
                    "device.tool.fold",
                    DeviceActionInput::Fold {},
                )
                .await?
            }
            "orbyn_device_unfold" => {
                self.run_device_action(
                    binding,
                    args,
                    "device.tool.unfold",
                    DeviceActionInput::Unfold {},
                )
                .await?
            }
            "orbyn_device_rotate" => {
                let value = device_orientation(text(args, "value")?)?;
                self.run_device_action(
                    binding,
                    args,
                    "device.tool.rotate",
                    DeviceActionInput::Rotate { value },
                )
                .await?
            }
            "orbyn_device_button" => {
                let value = device_button(text(args, "value")?)?;
                self.run_device_action(
                    binding,
                    args,
                    "device.tool.button",
                    DeviceActionInput::Button { value },
                )
                .await?
            }
            "orbyn_device_hinge" => {
                let angle = hinge_angle(args)?;
                self.run_device_action(
                    binding,
                    args,
                    "device.tool.hinge",
                    DeviceActionInput::Hinge { angle },
                )
                .await?
            }
            "orbyn_device_hinge_preset" => {
                let preset = hinge_preset(text(args, "preset")?)?;
                self.run_device_action(
                    binding,
                    args,
                    "device.tool.hinge_preset",
                    DeviceActionInput::HingePreset { preset },
                )
                .await?
            }
            "orbyn_device_power_off" => {
                self.run_device_action(
                    binding,
                    args,
                    "device.tool.power_off",
                    DeviceActionInput::PowerOff {},
                )
                .await?
            }
            "orbyn_device_open" => {
                let id = text(args, "device_id")?;
                self.audit_device_tool(
                    binding,
                    "device.tool.open",
                    audit_device_target(id),
                    json!({}),
                )?;
                let device = Box::pin(self.devices.open(id)).await?;
                json!({ "ok": true, "device": device })
            }
            other => return Err(CoreError::NotFound(format!("tool {other}"))),
        })
    }

    /// One typed device action a tool asks for: the audit row is written before the call it
    /// describes (rule 6), and the answer is the action route's own output.
    async fn run_device_action(
        &self,
        binding: &McpBinding,
        args: &Value,
        action: &str,
        input: DeviceActionInput,
    ) -> Result<Value> {
        let id = text(args, "device_id")?;
        self.audit_device_tool(binding, action, audit_device_target(id), json!({}))?;
        // Boxed like the list and screenshot calls, so one device action does not hold the
        // whole deep future on a debug thread's stack.
        let output = Box::pin(self.devices.act(id, input)).await?;
        Ok(serde_json::to_value(&output)?)
    }

    /// One audit row for a device tool call, written before the call it describes (rule 6): its
    /// own action, the caller's actor and thread, an already-checked device id, and a fixed
    /// detail. Never the answer, an image or a path.
    fn audit_device_tool(
        &self,
        binding: &McpBinding,
        action: &str,
        target: &str,
        detail: Value,
    ) -> Result<()> {
        self.store.append_audit(&AuditRecord {
            actor: format!("engine:{}", binding.scope.engine),
            action: action.to_owned(),
            target: target.to_owned(),
            decision: None,
            source: "engine".into(),
            thread_id: Some(binding.scope.thread_id.clone()),
            run_id: Some(binding.scope.run_id.clone()),
            detail,
        })?;
        Ok(())
    }
}
