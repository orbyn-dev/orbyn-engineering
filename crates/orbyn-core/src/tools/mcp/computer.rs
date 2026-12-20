//! 3-state MCP tool exposure gate and mapping for Computer Use tools.

use orbyn_contracts::{ComputerAction, ComputerMode, ComputerUseConfig};
use serde_json::{Map, Value, json};

use super::{INVALID_PARAMS, METHOD_NOT_FOUND};

const GUIDE_ONLY_TOOLS: &[&str] = &[
    "computer_list_apps",
    "computer_observe_window",
    "computer_annotate",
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

/// Returns the `computer_*` MCP tool definitions visible for `cfg`.
pub fn computer_tool_specs(cfg: &ComputerUseConfig) -> Vec<Value> {
    if !cfg.enabled || cfg.mode == ComputerMode::Off {
        return Vec::new();
    }
    let mut tools = vec![
        json!({
            "name": "computer_list_apps",
            "description": "List running desktop applications with icons and active state.",
            "inputSchema": object_schema(json!({}), json!([])),
        }),
        json!({
            "name": "computer_observe_window",
            "description": "Inspect a desktop window's normalized accessibility tree, OCR text, landmarks, and optional screenshot.",
            "inputSchema": object_schema(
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
        }),
        json!({
            "name": "computer_annotate",
            "description": "Render non-intrusive click-through overlay marks, arrows, or landmarks (Guide-only safe).",
            "inputSchema": object_schema(
                json!({ "command": { "type": "object" } }),
                json!(["command"]),
            ),
        }),
        json!({
            "name": "computer_clear_overlay",
            "description": "Clear any active click-through Computer Use overlay markings.",
            "inputSchema": object_schema(json!({}), json!([])),
        }),
        json!({
            "name": "computer_stop",
            "description": "Stop active Computer Use overlay guidance and clear overlay markings.",
            "inputSchema": object_schema(json!({}), json!([])),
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
                "description": "Invoke a native accessibility action on an element from a recent window snapshot. Requires per-app consent.",
                "inputSchema": object_schema(
                    json!({
                        "app_id": { "type": "string" },
                        "window_id": { "type": "integer" },
                        "snapshot_id": { "type": "string" },
                        "element_id": { "type": "string" },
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
                    json!(["app_id", "window_id", "snapshot_id", "element_id", "action"]),
                ),
            }),
            json!({
                "name": "computer_pointer",
                "description": "Perform a normalized (0..=1000) pointer action in a window. Requires per-app consent.",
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
        "computer_observe_window" => Some(ComputerAction {
            action: "desktop.observe-window".into(),
            target: non_empty_id(args, "window_id")
                .or_else(|| non_empty("app_id"))
                .unwrap_or_default(),
            args: args.clone(),
        }),
        "computer_annotate" => Some(ComputerAction {
            action: "overlay.annotate".into(),
            target: String::new(),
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
