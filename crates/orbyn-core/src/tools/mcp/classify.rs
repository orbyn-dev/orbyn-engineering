//! Tool classification for approval asks and the computer gateway's action shape.

use orbyn_contracts::{ActionKind, ComputerAction};
use serde_json::{Value, json};

use crate::governance::approvals::ActionAsk;

fn string_list(input: &Value, key: &str) -> Option<String> {
    let items = input.get(key).and_then(Value::as_array)?;
    if items.is_empty() {
        return None;
    }
    let strings = items
        .iter()
        .map(Value::as_str)
        .collect::<Option<Vec<&str>>>()?;
    Some(strings.join("\n"))
}

fn command_target(tool: &str, input: &Value) -> String {
    let field = |key: &str| input.get(key).and_then(Value::as_str).map(str::to_owned);
    field("command")
        .or_else(|| {
            input
                .pointer("/metadata/command")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .or_else(|| field("resource"))
        .or_else(|| string_list(input, "resources"))
        .or_else(|| string_list(input, "patterns"))
        .unwrap_or_else(|| tool.to_owned())
}

/// Maps a Claude or OpenCode tool call to the action policy reasons about.
pub fn classify_tool(tool: &str, input: &Value) -> ActionAsk {
    let field = |key: &str| input.get(key).and_then(Value::as_str).map(str::to_owned);
    let (kind, target) = match tool {
        "Bash" | "bash" | "shell" | "Shell" => (ActionKind::Command, command_target(tool, input)),
        "Write" | "Edit" | "MultiEdit" | "NotebookEdit" | "write" | "edit" => (
            ActionKind::FileChange,
            field("file_path")
                .or_else(|| field("notebook_path"))
                .or_else(|| field("path"))
                .or_else(|| field("resource"))
                .unwrap_or_else(|| tool.to_owned()),
        ),
        "WebFetch" | "webfetch" => (
            ActionKind::Network,
            field("url")
                .or_else(|| field("resource"))
                .unwrap_or_else(|| tool.to_owned()),
        ),
        "WebSearch" | "websearch" => (
            ActionKind::Network,
            field("query")
                .or_else(|| field("resource"))
                .unwrap_or_else(|| tool.to_owned()),
        ),
        _ => (ActionKind::Tool, tool.to_owned()),
    };
    let summary = match kind {
        ActionKind::Command => format!("Run {target}"),
        ActionKind::FileChange => format!("Change {target}"),
        ActionKind::Network => format!("Reach {target}"),
        _ => format!("Use {target}"),
    };
    ActionAsk {
        kind,
        target,
        summary,
        detail: json!({ "tool": tool, "input": input }),
        paths: Vec::new(),
    }
}

pub(super) fn computer_action(tool: &str, args: &Value) -> Option<ComputerAction> {
    let field = |key: &str| {
        args.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let (action, target) = match tool {
        "computer_browser_navigate" => ("browser.navigate".to_owned(), field("url")),
        "computer_browser_text" => ("browser.text".to_owned(), String::new()),
        "computer_browser_screenshot" => ("browser.screenshot".to_owned(), String::new()),
        "computer_browser_click" => ("browser.click".to_owned(), field("selector")),
        "computer_desktop" => (format!("desktop.{}", field("command")), field("target")),
        _ => return None,
    };
    Some(ComputerAction {
        action,
        target,
        args: args.get("args").cloned().unwrap_or(Value::Null),
    })
}
