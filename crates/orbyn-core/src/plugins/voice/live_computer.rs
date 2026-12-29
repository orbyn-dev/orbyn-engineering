//! Real policy-gated `ComputerGateway` execution for opt-in Live Talker desktop tools
//! (`computer_act` and `computer_draw`).
//!
//! Every call validates Computer Use is enabled and not `Off`, requires a bound session thread,
//! builds the thread's caller scope (`Caller::Run(&RunScope)` when an active run exists, else
//! `Caller::Direct`), and dispatches through `Core::computer` (`try_execute_instant` / `act`)
//! so all 4 governance layers (mode, protected targets, per-app consent, risk tier, redaction,
//! and audit) are enforced with zero stubs.

use std::sync::Arc;

use orbyn_contracts::{ComputerAction, ComputerMode, PermissionMode, Thread};
use serde_json::{Value, json};

use crate::app::Core;
use crate::governance::approvals::RunScope;
use crate::governance::computer::Caller;

enum LiveComputerCaller {
    Run(Box<RunScope>),
    Direct { thread_id: String },
}

impl LiveComputerCaller {
    fn as_caller(&self) -> Caller<'_> {
        match self {
            Self::Run(scope) => Caller::Run(scope),
            Self::Direct { thread_id } => Caller::Direct {
                thread_id,
                actor: "voice:live_talker",
            },
        }
    }
}

fn resolve_caller(
    core: &Core,
    bound_thread_id: Option<&str>,
) -> std::result::Result<LiveComputerCaller, Value> {
    let cfg = core.computer_use_config().unwrap_or_default();
    if !cfg.enabled || cfg.mode == ComputerMode::Off {
        return Err(json!({
            "ok": false,
            "error": "Computer Use is disabled. Enable Computer Use separately to use desktop tools."
        }));
    }
    let Some(thread_id) = bound_thread_id.map(str::trim).filter(|v| !v.is_empty()) else {
        return Err(json!({
            "ok": false,
            "error": "Computer Use actions require an active bound session thread."
        }));
    };
    let thread: Thread = core.store.thread(thread_id).map_err(|err| {
        json!({
            "ok": false,
            "error": format!("Session thread could not be resolved: {err}")
        })
    })?;

    if let Some(active_run) = core
        .store
        .active_runs()
        .unwrap_or_default()
        .into_iter()
        .find(|run| run.thread_id == thread.id)
    {
        return Ok(LiveComputerCaller::Run(Box::new(RunScope {
            run_id: active_run.id,
            thread_id: thread.id,
            project_id: thread.project_id,
            engine: thread.engine.clone(),
            family: thread.engine,
            write_scope: None,
            mode: thread
                .lifecycle
                .as_ref()
                .map(|lifecycle| lifecycle.permission_mode)
                .unwrap_or(PermissionMode::Supervised),
        })));
    }

    Ok(LiveComputerCaller::Direct {
        thread_id: thread.id,
    })
}

/// Executes `computer_act` via `ComputerGateway::try_execute_instant` (for instant command lines)
/// or `ComputerGateway::act` (for structured desktop actions). Never fakes success.
pub(super) async fn execute_computer_act(
    core: &Arc<Core>,
    bound_thread_id: Option<&str>,
    arguments: &Value,
) -> Value {
    let caller_owner = match resolve_caller(core, bound_thread_id) {
        Ok(caller) => caller,
        Err(err_json) => return err_json,
    };
    let caller = caller_owner.as_caller();

    if let Some(lines) = extract_instant_lines(arguments) {
        if lines.is_empty() {
            return json!({
                "ok": false,
                "error": "computer_act received an empty command list."
            });
        }
        let mut executed = Vec::with_capacity(lines.len());
        for line in lines {
            match core.computer.try_execute_instant(caller, &line).await {
                Ok(Some(exec)) => {
                    executed.push(json!({
                        "line": line,
                        "results": exec.results,
                    }));
                }
                Ok(None) => {
                    return json!({
                        "ok": false,
                        "error": format!("Unsupported or unparseable computer command: '{line}'"),
                        "completed_steps": executed,
                    });
                }
                Err(err) => {
                    return json!({
                        "ok": false,
                        "error": err.to_string(),
                        "completed_steps": executed,
                    });
                }
            }
        }
        return json!({
            "ok": true,
            "steps": executed,
            "spoken_summary": "Done.",
        });
    }

    let action = match build_structured_computer_action(arguments) {
        Ok(action) => action,
        Err(message) => return json!({ "ok": false, "error": message }),
    };
    match core.computer.act(caller, action).await {
        Ok(result) => json!({
            "ok": true,
            "result": result,
            "spoken_summary": "Done.",
        }),
        Err(err) => json!({
            "ok": false,
            "error": err.to_string(),
        }),
    }
}

/// Executes `computer_draw` through `ComputerGateway::act` with `action: "overlay.draw"`.
pub(super) async fn execute_computer_draw(
    core: &Arc<Core>,
    bound_thread_id: Option<&str>,
    arguments: &Value,
) -> Value {
    let caller_owner = match resolve_caller(core, bound_thread_id) {
        Ok(caller) => caller,
        Err(err_json) => return err_json,
    };
    let target = non_empty_id(arguments, "window_id")
        .or_else(|| non_empty_str(arguments, "app_id"))
        .unwrap_or_default();
    let action = ComputerAction {
        action: "overlay.draw".into(),
        target,
        args: arguments.clone(),
    };
    match core.computer.act(caller_owner.as_caller(), action).await {
        Ok(result) => json!({
            "ok": true,
            "result": result,
            "spoken_summary": "Highlighted on screen.",
        }),
        Err(err) => json!({
            "ok": false,
            "error": err.to_string(),
        }),
    }
}

fn extract_instant_lines(arguments: &Value) -> Option<Vec<String>> {
    if let Some(items) = arguments.get("commands").and_then(Value::as_array) {
        let lines = items
            .iter()
            .filter_map(Value::as_str)
            .flat_map(str::lines)
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect();
        return Some(lines);
    }
    for key in ["command", "line", "phrase"] {
        if let Some(raw) = arguments.get(key).and_then(Value::as_str) {
            let lines = raw
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect();
            return Some(lines);
        }
    }
    None
}

fn build_structured_computer_action(
    arguments: &Value,
) -> std::result::Result<ComputerAction, String> {
    let raw_action = non_empty_str(arguments, "action")
        .ok_or_else(|| "computer_act requires 'command', 'commands', or 'action'.".to_owned())?;
    let target = non_empty_id(arguments, "window_id")
        .or_else(|| non_empty_str(arguments, "app_id"))
        .unwrap_or_default();
    let mut payload = arguments.as_object().cloned().unwrap_or_default();

    let canonical = match raw_action.as_str() {
        "click" | "double_click" | "right_click" | "hover" | "drag" | "scroll" | "move" => {
            payload
                .entry("kind".to_owned())
                .or_insert_with(|| Value::String(raw_action.clone()));
            "desktop.pointer"
        }
        "type" | "type_text" => {
            payload.insert("kind".to_owned(), Value::String("type_text".into()));
            "desktop.key"
        }
        "press_key" | "hotkey" | "key" => {
            payload
                .entry("kind".to_owned())
                .or_insert_with(|| Value::String("press_key".into()));
            "desktop.key"
        }
        "launch" => "desktop.launch",
        "paste" => "desktop.paste",
        "ax_action" => "desktop.ax-action",
        other
            if other.starts_with("desktop.")
                || other.starts_with("overlay.")
                || other.starts_with("browser.") =>
        {
            other
        }
        other => {
            return Err(format!("Unsupported computer_act action '{other}'."));
        }
    };

    Ok(ComputerAction {
        action: canonical.to_owned(),
        target,
        args: Value::Object(payload),
    })
}

fn non_empty_str(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn non_empty_id(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(|value| match value {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    })
}
