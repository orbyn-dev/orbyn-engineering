//! 3-state MCP tool exposure gate and mapping for Computer Use tools.

use orbyn_contracts::{ComputerAction, ComputerMode, ComputerUseConfig};
use serde_json::{Value, json};

use super::{INVALID_PARAMS, METHOD_NOT_FOUND};

const GUIDE_ONLY_TOOLS: &[&str] = &[
    "computer_list_apps",
    "computer_observe_window",
    "computer_annotate",
    "computer_clear_overlay",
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
            "description": "List running desktop applications. Requires Computer Use approval.",
            "inputSchema": object_schema(json!({}), json!([])),
        }),
        json!({
            "name": "computer_observe_window",
            "description": "Inspect a desktop application's window accessibility tree and bounds.",
            "inputSchema": object_schema(
                json!({
                    "app_id": { "type": "string" },
                    "window_id": { "type": "string" },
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
                "description": "Run one agent-desktop command. Requires approval by policy.",
                "inputSchema": object_schema(
                    json!({
                        "command": { "type": "string" },
                        "target": { "type": "string" },
                        "app_id": { "type": "string" },
                        "args": { "type": "array", "items": { "type": "string" } },
                    }),
                    json!(["command"]),
                ),
            }),
        ]);
    }
    tools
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
            target: non_empty("window_id")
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
        "computer_desktop" => {
            let raw_args = args.get("args").cloned().unwrap_or(Value::Null);
            let action_args = if let Some(app_id) =
                non_empty("app_id").or_else(|| non_empty("bundle_or_aumid"))
            {
                json!({ "app_id": app_id, "argv": raw_args })
            } else {
                raw_args
            };
            Some(ComputerAction {
                action: format!("desktop.{}", field("command")),
                target: field("target"),
                args: action_args,
            })
        }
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
