//! 3-state MCP tool exposure gate and mapping for Computer Use tools.

use orbyn_contracts::{ComputerAction, ComputerMode, ComputerResult, ComputerUseConfig};
use serde_json::{Map, Value, json};

use super::results::{text_and_image_result, text_result};
use super::{INVALID_PARAMS, METHOD_NOT_FOUND};

const GUIDE_ONLY_TOOLS: &[&str] = &[
    "computer_list_apps",
    "computer_list_windows",
    "computer_list_displays",
    "computer_observe_window",
    "computer_find",
    "computer_screenshot",
    "computer_wait",
    "computer_annotate",
    "computer_draw",
    "computer_clear_overlay",
    "computer_stop",
    "computer_browser_text",
    "computer_browser_screenshot",
];

fn object_schema(properties: Value, required: Value) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
    })
}

fn read_only_tool(name: &str, description: &str, input_schema: Value) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": input_schema,
        "annotations": { "readOnlyHint": true },
    })
}

/// Returns the `computer_*` MCP tool definitions visible for `cfg`.
pub fn computer_tool_specs(cfg: &ComputerUseConfig) -> Vec<Value> {
    if !cfg.enabled || cfg.mode == ComputerMode::Off {
        return Vec::new();
    }
    let mut tools = vec![
        read_only_tool(
            "computer_list_apps",
            "List running desktop applications with icons and active state.",
            object_schema(json!({}), json!([])),
        ),
        read_only_tool(
            "computer_list_windows",
            "List open windows for a running desktop application.",
            object_schema(json!({ "app_id": { "type": "string" } }), json!(["app_id"])),
        ),
        read_only_tool(
            "computer_list_displays",
            "List active desktop displays with bounds, main-display status, and scale factor.",
            object_schema(json!({}), json!([])),
        ),
        read_only_tool(
            "computer_observe_window",
            "Inspect a desktop window's normalized accessibility tree, OCR text, landmarks, and optional screenshot.",
            object_schema(
                json!({
                    "app_id": { "type": "string" },
                    "window_id": { "type": "integer" },
                    "include_screenshot": { "type": "boolean" },
                    "include_ocr": { "type": "boolean" },
                    "max_elements": { "type": "integer" },
                    "max_depth": { "type": "integer" },
                }),
                json!([]),
            ),
        ),
        read_only_tool(
            "computer_find",
            "Find a UI target by semantic description (e.g. \"Search button\", \"second result\", \"Settings tab\") via AX tree first and vision fallback if needed.",
            object_schema(
                json!({
                    "app_id": { "type": "string" },
                    "window_id": { "type": "integer" },
                    "target": { "type": "string" },
                }),
                json!(["target"]),
            ),
        ),
        read_only_tool(
            "computer_screenshot",
            "Capture a PNG screenshot of a desktop display (default: main display) or a specific window.",
            object_schema(
                json!({
                    "display_id": { "type": "integer" },
                    "window_id": { "type": "integer" },
                    "app_id": { "type": "string" },
                }),
                json!([]),
            ),
        ),
        read_only_tool(
            "computer_wait",
            "Pause execution for 0..=30000 milliseconds before the next observation.",
            object_schema(
                json!({ "ms": { "type": "integer", "minimum": 0, "maximum": 30000 } }),
                json!(["ms"]),
            ),
        ),
        read_only_tool(
            "computer_annotate",
            "Render non-intrusive click-through overlay marks, arrows, or landmarks (Guide-only safe).",
            object_schema(
                json!({ "command": { "type": "object" } }),
                json!(["command"]),
            ),
        ),
        read_only_tool(
            "computer_draw",
            "Draw visual guidance on the click-through overlay without clicking (circle, arrow, step, label, answer card, or clear), with optional semantic target grounding (Guide-only safe).",
            object_schema(
                json!({
                    "kind": { "type": "string", "enum": ["circle", "arrow", "step", "label", "answer", "clear"] },
                    "target": { "type": "string" }, "from_target": { "type": "string" }, "to_target": { "type": "string" },
                    "app_id": { "type": "string" }, "window_id": { "type": "integer" },
                    "x": { "type": "number" }, "y": { "type": "number" }, "width": { "type": "number" }, "height": { "type": "number" }, "radius": { "type": "number" },
                    "from_x": { "type": "number" }, "from_y": { "type": "number" }, "to_x": { "type": "number" }, "to_y": { "type": "number" },
                    "step_number": { "type": "integer" }, "steps": { "type": "array", "items": { "type": "object" } },
                    "label": { "type": "string" }, "title": { "type": "string" }, "body": { "type": "string" }, "text": { "type": "string" },
                }),
                json!(["kind"]),
            ),
        ),
        read_only_tool(
            "computer_clear_overlay",
            "Clear any active click-through Computer Use overlay markings.",
            object_schema(json!({}), json!([])),
        ),
        // `computer_stop` only clears the click-through overlay and halts capture streams without
        // mutating any external app; advertising `readOnlyHint: true` ensures Pi never prompts a
        // confirmation modal when stopping Computer Use.
        json!({
            "name": "computer_stop",
            "description": "Stop active Computer Use overlay guidance and clear overlay markings.",
            "inputSchema": object_schema(json!({}), json!([])),
            "annotations": { "readOnlyHint": true, "idempotentHint": true, "destructiveHint": false },
        }),
        json!({
            "name": "computer_browser_text",
            "description": "Read the current page's text. Requires approval by policy.",
            "inputSchema": object_schema(json!({}), json!([])),
        }),
        json!({
            "name": "computer_browser_screenshot",
            "description": "Capture the current page. Requires approval by policy.",
            "inputSchema": object_schema(json!({}), json!([])),
        }),
    ];
    if cfg.mode == ComputerMode::Controlled {
        tools.extend([
            json!({
                "name": "computer_ax_action",
                "description": "Invoke a native accessibility action on an element from a recent window snapshot or by semantic target description. Requires per-app consent.",
                "inputSchema": object_schema(
                    json!({
                        "app_id": { "type": "string" },
                        "window_id": { "type": "integer" },
                        "snapshot_id": { "type": "string" },
                        "element_id": { "type": "string" },
                        "target": { "type": "string" },
                        "action": {
                            "type": "string",
                            "enum": [
                                "press",
                                "set_value",
                                "focus",
                                "show_menu",
                                "confirm",
                                "increment",
                                "decrement"
                            ]
                        },
                        "text": { "type": "string" },
                    }),
                    json!(["app_id", "window_id", "action"]),
                ),
            }),
            json!({
                "name": "computer_pointer",
                "description": "Perform a normalized (0..=1000) pointer action in a window, using explicit x/y coordinates or a semantic target description. Requires per-app consent.",
                "inputSchema": object_schema(
                    json!({
                        "app_id": { "type": "string" },
                        "window_id": { "type": "integer" },
                        "kind": {
                            "type": "string",
                            "enum": [
                                "click",
                                "double_click",
                                "right_click",
                                "hover",
                                "drag",
                                "scroll"
                            ]
                        },
                        "target": { "type": "string" },
                        "x": { "type": "number" },
                        "y": { "type": "number" },
                        "from_x": { "type": "number" },
                        "from_y": { "type": "number" },
                        "to_x": { "type": "number" },
                        "to_y": { "type": "number" },
                        "delta_x": { "type": "number" },
                        "delta_y": { "type": "number" },
                    }),
                    json!(["app_id", "window_id", "kind"]),
                ),
            }),
            json!({
                "name": "computer_launch",
                "description": "Launch or activate a desktop application by bundle ID or name. Requires per-app consent.",
                "inputSchema": object_schema(
                    json!({
                        "app_id": { "type": "string" },
                    }),
                    json!(["app_id"]),
                ),
            }),
            json!({
                "name": "computer_key",
                "description": "Press a key or keyboard shortcut in a desktop window. Requires per-app consent.",
                "inputSchema": object_schema(
                    json!({
                        "app_id": { "type": "string" },
                        "window_id": { "type": "integer" },
                        "key": { "type": "string" },
                        "modifiers": { "type": "array", "items": { "type": "string" } },
                    }),
                    json!(["app_id", "window_id", "key"]),
                ),
            }),
            json!({
                "name": "computer_type",
                "description": "Type Unicode text into a desktop window. Requires per-app consent.",
                "inputSchema": object_schema(
                    json!({
                        "app_id": { "type": "string" },
                        "window_id": { "type": "integer" },
                        "text": { "type": "string" },
                    }),
                    json!(["app_id", "window_id", "text"]),
                ),
            }),
            json!({
                "name": "computer_paste",
                "description": "Paste text into a desktop window via clipboard with safe clipboard restoration. Requires per-app consent.",
                "inputSchema": object_schema(
                    json!({
                        "app_id": { "type": "string" },
                        "window_id": { "type": "integer" },
                        "text": { "type": "string" },
                        "paste_read_timeout_ms": { "type": "integer" },
                        "restore_clipboard": {
                            "type": "boolean",
                            "description": "Restore the previous clipboard after paste. Defaults to true.",
                        },
                    }),
                    json!(["app_id", "window_id", "text"]),
                ),
            }),
            json!({
                "name": "computer_browser_navigate",
                "description": "Open a URL in the governed browser. Requires approval by policy.",
                "inputSchema": object_schema(json!({ "url": { "type": "string" } }), json!(["url"])),
            }),
            json!({
                "name": "computer_browser_click",
                "description": "Click a CSS selector on the current page. Requires approval by policy.",
                "inputSchema": object_schema(json!({ "selector": { "type": "string" } }), json!(["selector"])),
            }),
            json!({
                "name": "computer_desktop",
                "description": "Run one governed desktop command (native paste/key/list-windows/activate-window/status or sidecar fallback). Paste restores the previous clipboard by default; a rich or mixed clipboard (for example copied from a browser or word processor) is refused instead of overwritten unless restore_clipboard is false.",
                "inputSchema": object_schema(
                    json!({
                        "command": { "type": "string" },
                        "target": { "type": "string" },
                        "app_id": { "type": "string" },
                        "window_id": { "type": "integer" },
                        "text": { "type": "string" },
                        "key": { "type": "string" },
                        "modifiers": { "type": "array", "items": { "type": "string" } },
                        "paste_read_timeout_ms": { "type": "integer" },
                        "restore_clipboard": {
                            "type": "boolean",
                            "description": "Paste only: restore the previous clipboard after Ctrl+V. Defaults to true. When the clipboard holds rich or mixed formats (HTML, RTF, files, private types) that cannot be restored safely, the paste is cancelled; pass false to overwrite the clipboard instead.",
                        },
                        "args": { "type": "array", "items": { "type": "string" } },
                    }),
                    json!(["command"]),
                ),
            }),
        ]);
    }
    tools
}

fn non_empty_id(args: &Value, key: &str) -> Option<String> {
    match args.get(key) {
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

fn desktop_args_payload(args: &Value) -> Value {
    let Some(map) = args.as_object() else {
        return Value::Null;
    };
    let mut out = Map::new();
    for (k, v) in map {
        if k == "command" || k == "target" {
            continue;
        }
        if k == "args" {
            out.insert("argv".to_owned(), v.clone());
        } else {
            out.insert(k.clone(), v.clone());
        }
    }
    if out.is_empty() {
        Value::Null
    } else {
        Value::Object(out)
    }
}

pub(super) fn computer_action(tool: &str, args: &Value) -> Option<ComputerAction> {
    let field = |key: &str| {
        args.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let non_empty = |key: &str| {
        args.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    match tool {
        "computer_list_apps" => Some(ComputerAction {
            action: "desktop.list-apps".into(),
            target: String::new(),
            args: Value::Null,
        }),
        "computer_list_windows" => Some(ComputerAction {
            action: "desktop.list-windows".into(),
            target: non_empty("app_id").unwrap_or_default(),
            args: args.clone(),
        }),
        "computer_list_displays" => Some(ComputerAction {
            action: "desktop.list-displays".into(),
            target: String::new(),
            args: Value::Null,
        }),
        "computer_observe_window" => Some(ComputerAction {
            action: "desktop.observe-window".into(),
            target: non_empty_id(args, "window_id")
                .or_else(|| non_empty("app_id"))
                .unwrap_or_default(),
            args: args.clone(),
        }),
        "computer_find" => Some(ComputerAction {
            action: "desktop.find".into(),
            target: non_empty_id(args, "window_id")
                .or_else(|| non_empty("app_id"))
                .unwrap_or_default(),
            args: args.clone(),
        }),
        "computer_screenshot" => Some(ComputerAction {
            action: "desktop.screenshot".into(),
            target: non_empty_id(args, "window_id")
                .or_else(|| non_empty("app_id"))
                .unwrap_or_default(),
            args: args.clone(),
        }),
        "computer_wait" => Some(ComputerAction {
            action: "desktop.wait".into(),
            target: String::new(),
            args: args.clone(),
        }),
        "computer_annotate" => Some(ComputerAction {
            action: "overlay.annotate".into(),
            target: String::new(),
            args: args.clone(),
        }),
        "computer_draw" => Some(ComputerAction {
            action: "overlay.draw".into(),
            target: non_empty_id(args, "window_id")
                .or_else(|| non_empty("app_id"))
                .unwrap_or_default(),
            args: args.clone(),
        }),
        "computer_clear_overlay" => Some(ComputerAction {
            action: "overlay.clear".into(),
            target: String::new(),
            args: Value::Null,
        }),
        "computer_stop" => Some(ComputerAction {
            action: "overlay.clear".into(),
            target: String::new(),
            args: json!({ "stopped": true }),
        }),
        "computer_ax_action" => Some(ComputerAction {
            action: "desktop.ax-action".into(),
            target: non_empty_id(args, "window_id")
                .or_else(|| non_empty("app_id"))
                .unwrap_or_default(),
            args: args.clone(),
        }),
        "computer_pointer" => Some(ComputerAction {
            action: "desktop.pointer".into(),
            target: non_empty_id(args, "window_id")
                .or_else(|| non_empty("app_id"))
                .unwrap_or_default(),
            args: args.clone(),
        }),
        "computer_launch" => Some(ComputerAction {
            action: "desktop.launch".into(),
            target: non_empty("app_id").unwrap_or_default(),
            args: args.clone(),
        }),
        "computer_key" => {
            let mut payload = args.as_object().cloned().unwrap_or_default();
            payload
                .entry("kind".to_owned())
                .or_insert_with(|| Value::String("press_key".into()));
            Some(ComputerAction {
                action: "desktop.key".into(),
                target: non_empty_id(args, "window_id")
                    .or_else(|| non_empty("app_id"))
                    .unwrap_or_default(),
                args: Value::Object(payload),
            })
        }
        "computer_type" => {
            let mut payload = args.as_object().cloned().unwrap_or_default();
            payload.insert("kind".to_owned(), Value::String("type_text".into()));
            Some(ComputerAction {
                action: "desktop.key".into(),
                target: non_empty_id(args, "window_id")
                    .or_else(|| non_empty("app_id"))
                    .unwrap_or_default(),
                args: Value::Object(payload),
            })
        }
        "computer_paste" => Some(ComputerAction {
            action: "desktop.paste".into(),
            target: non_empty_id(args, "window_id")
                .or_else(|| non_empty("app_id"))
                .unwrap_or_default(),
            args: args.clone(),
        }),
        "computer_browser_text" => Some(ComputerAction {
            action: "browser.text".into(),
            target: String::new(),
            args: args.get("args").cloned().unwrap_or(Value::Null),
        }),
        "computer_browser_screenshot" => Some(ComputerAction {
            action: "browser.screenshot".into(),
            target: String::new(),
            args: args.get("args").cloned().unwrap_or(Value::Null),
        }),
        "computer_browser_navigate" => Some(ComputerAction {
            action: "browser.navigate".into(),
            target: field("url"),
            args: args.get("args").cloned().unwrap_or(Value::Null),
        }),
        "computer_browser_click" => Some(ComputerAction {
            action: "browser.click".into(),
            target: field("selector"),
            args: args.get("args").cloned().unwrap_or(Value::Null),
        }),
        "computer_desktop" => Some(ComputerAction {
            action: format!("desktop.{}", field("command")),
            target: field("target"),
            args: desktop_args_payload(args),
        }),
        _ => None,
    }
}

/// Validates 3-state exposure for `tools/call` and maps a `computer_*` tool call to a `ComputerAction`.
pub fn computer_action_for_config(
    cfg: &ComputerUseConfig,
    tool: &str,
    args: &Value,
) -> Result<Option<ComputerAction>, (i64, String)> {
    if (!cfg.enabled || cfg.mode == ComputerMode::Off) && tool.starts_with("computer_") {
        return Err((
            METHOD_NOT_FOUND,
            "Computer Use (Beta) is turned off.".into(),
        ));
    }
    let Some(action) = computer_action(tool, args) else {
        return Ok(None);
    };
    if cfg.mode == ComputerMode::GuideOnly && !GUIDE_ONLY_TOOLS.contains(&tool) {
        return Err((
            INVALID_PARAMS,
            format!("{tool} is disabled in Guide-only mode."),
        ));
    }
    Ok(Some(action))
}

fn format_to_mime(format: Option<&str>) -> &'static str {
    match format
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("jpeg" | "jpg" | "image/jpeg") => "image/jpeg",
        Some("webp" | "image/webp") => "image/webp",
        _ => "image/png",
    }
}

/// Formats a `computer_*` tool result for MCP:
/// - `computer_list_apps`: strips `icon_data_url` from the LLM payload to avoid token bloat.
/// - `computer_observe_window`: lifts `screenshot.png_base64` into a real MCP `image` content block.
/// - `computer_browser_screenshot`: lifts `data` into a real MCP `image` content block.
pub(super) fn format_tool_result(tool: &str, mut result: ComputerResult) -> Value {
    match tool {
        "computer_list_apps" => {
            if let Some(apps) = result.data.get_mut("apps").and_then(Value::as_array_mut) {
                for app in apps {
                    if let Some(obj) = app.as_object_mut() {
                        obj.remove("icon_data_url");
                    }
                }
            }
            text_result(&json!(result).to_string(), false)
        }
        "computer_observe_window" | "computer_screenshot" => {
            let shot_obj = if result.data.get("screenshot").is_some_and(Value::is_object) {
                result
                    .data
                    .get_mut("screenshot")
                    .and_then(Value::as_object_mut)
            } else {
                result.data.as_object_mut()
            };
            let image_block = shot_obj.and_then(|shot| {
                let data = shot.remove("png_base64").and_then(|v| match v {
                    Value::String(s) if !s.trim().is_empty() => Some(s),
                    _ => None,
                })?;
                let mime = shot
                    .get("mime_type")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or_else(|| "image/png".to_owned());
                Some((data, mime))
            });
            let text = json!(result).to_string();
            match image_block {
                Some((data, mime)) => text_and_image_result(&text, &data, &mime),
                None => text_result(&text, false),
            }
        }
        "computer_browser_screenshot" => {
            let image_block = result.data.as_object_mut().and_then(|obj| {
                let data = obj.remove("data").and_then(|v| match v {
                    Value::String(s) if !s.trim().is_empty() => Some(s),
                    _ => None,
                })?;
                let mime = format_to_mime(obj.get("format").and_then(Value::as_str));
                Some((data, mime))
            });
            let text = json!(result).to_string();
            match image_block {
                Some((data, mime)) => text_and_image_result(&text, &data, mime),
                None => text_result(&text, false),
            }
        }
        _ => text_result(&json!(result).to_string(), false),
    }
}
