//! Steer auto-backgrounding for Claude CLI foreground tools.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use serde_json::{Value, json};

const BACKGROUNDABLE_TOOLS: &[&str] = &["Bash", "PowerShell", "Task"];
const STEER_BACKGROUND_GRACE: Duration = Duration::from_secs(3);
const STEER_BACKGROUND_RETRY: Duration = Duration::from_secs(1);
const STEER_BACKGROUND_WINDOW: Duration = Duration::from_secs(15);
const BACKGROUND_REQUEST_PREFIX: &str = "orbyn-background-";

/// A foreground tool the CLI is running when steering arrives. After the SDK's three-second
/// grace it asks the CLI to move that tool to the background; a refusal retries until the tool
/// ends or the window closes. Only Bash, PowerShell and Task are backgroundable.
#[derive(Default)]
pub(super) struct SteerBackground {
    pending_steers: usize,
    pending_uuids: HashSet<String>,
    next_id: u64,
    tools: HashMap<String, ForegroundTool>,
    awaiting: HashMap<String, String>,
}

struct ForegroundTool {
    started_at: tokio::time::Instant,
    backgrounded: bool,
    due: Option<tokio::time::Instant>,
    retry_deadline: Option<tokio::time::Instant>,
}

impl SteerBackground {
    fn clear_due_when_idle(&mut self) {
        if self.pending_steers == 0 {
            for tool in self.tools.values_mut() {
                tool.due = None;
                tool.retry_deadline = None;
            }
        }
    }

    pub(super) fn on_frame(&mut self, frame: &Value) {
        let kind = frame.get("type").and_then(Value::as_str);
        if kind == Some("result") {
            self.pending_steers = 0;
            self.pending_uuids.clear();
            self.clear_due_when_idle();
            return;
        }
        if kind == Some("user") && frame.get("isReplay").and_then(Value::as_bool) == Some(true) {
            let matched = match frame.get("uuid").and_then(Value::as_str) {
                Some(uuid) => self.pending_uuids.remove(uuid) || self.pending_uuids.is_empty(),
                None => true,
            };
            if matched {
                self.pending_steers = self.pending_steers.saturating_sub(1);
                self.clear_due_when_idle();
            }
            return;
        }
        let Some(blocks) = frame.pointer("/message/content").and_then(Value::as_array) else {
            return;
        };
        match kind {
            Some("assistant") => {
                let now = tokio::time::Instant::now();
                for block in blocks {
                    if block.get("type").and_then(Value::as_str) != Some("tool_use") {
                        continue;
                    }
                    let Some(id) = block.get("id").and_then(Value::as_str) else {
                        continue;
                    };
                    let Some(name) = block.get("name").and_then(Value::as_str) else {
                        continue;
                    };
                    if !BACKGROUNDABLE_TOOLS.contains(&name) {
                        continue;
                    }
                    if block
                        .pointer("/input/run_in_background")
                        .and_then(Value::as_bool)
                        == Some(true)
                    {
                        continue;
                    }
                    let due = (self.pending_steers > 0).then(|| now + STEER_BACKGROUND_GRACE);
                    self.tools.entry(id.to_owned()).or_insert(ForegroundTool {
                        started_at: now,
                        backgrounded: false,
                        due,
                        retry_deadline: None,
                    });
                }
            }
            Some("user") => {
                for block in blocks {
                    if block.get("type").and_then(Value::as_str) == Some("tool_result")
                        && let Some(id) = block.get("tool_use_id").and_then(Value::as_str)
                    {
                        self.tools.remove(id);
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn on_steer(&mut self, uuid: Option<String>) {
        self.pending_steers += 1;
        if let Some(uuid) = uuid {
            self.pending_uuids.insert(uuid);
        }
        let now = tokio::time::Instant::now();
        for tool in self.tools.values_mut() {
            if tool.backgrounded {
                continue;
            }
            if tool.due.is_none() {
                tool.due = Some(now.max(tool.started_at + STEER_BACKGROUND_GRACE));
            }
        }
    }

    pub(super) fn next_due(&self) -> Option<tokio::time::Instant> {
        self.tools.values().filter_map(|tool| tool.due).min()
    }

    pub(super) fn due_requests(&mut self, now: tokio::time::Instant) -> Vec<String> {
        let mut ids: Vec<String> = self
            .tools
            .iter()
            .filter(|(_, tool)| tool.due.is_some_and(|due| due <= now))
            .map(|(id, _)| id.clone())
            .collect();
        ids.sort();
        let mut frames = Vec::new();
        for tool_id in ids {
            if let Some(tool) = self.tools.get_mut(&tool_id) {
                tool.due = None;
            }
            self.next_id += 1;
            let request_id = format!("{BACKGROUND_REQUEST_PREFIX}{}", self.next_id);
            self.awaiting.insert(request_id.clone(), tool_id.clone());
            frames.push(
                json!({
                    "type": "control_request",
                    "request_id": request_id,
                    "request": { "subtype": "background_tasks", "tool_use_id": tool_id },
                })
                .to_string(),
            );
        }
        frames
    }

    pub(super) fn on_response(&mut self, frame: &Value) {
        let Some(response) = frame.get("response") else {
            return;
        };
        let Some(request_id) = response.get("request_id").and_then(Value::as_str) else {
            return;
        };
        let Some(tool_id) = self.awaiting.remove(request_id) else {
            return;
        };
        if response.get("subtype").and_then(Value::as_str) != Some("success") {
            return;
        }
        let moved = response
            .pointer("/response/backgrounded")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let pending = self.pending_steers > 0;
        let Some(tool) = self.tools.get_mut(&tool_id) else {
            return;
        };
        if moved {
            tool.backgrounded = true;
            return;
        }
        let now = tokio::time::Instant::now();
        let deadline = *tool
            .retry_deadline
            .get_or_insert(now + STEER_BACKGROUND_WINDOW);
        if pending && now < deadline {
            tool.due = Some(now + STEER_BACKGROUND_RETRY);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bash_tool(id: &str) -> Value {
        json!({
            "type": "assistant",
            "message": {
                "content": [{ "type": "tool_use", "id": id, "name": "Bash", "input": { "command": "echo hi" } }]
            }
        })
    }

    #[tokio::test(start_paused = true)]
    async fn pending_steers_decrements_on_replay_and_clears_on_result() {
        let mut bg = SteerBackground::default();
        bg.on_steer(Some("steer-1".into()));

        // An unrelated initial prompt replay must not clear the pending steer.
        bg.on_frame(&json!({
            "type": "user",
            "uuid": "initial-prompt",
            "isReplay": true,
            "message": { "role": "user", "content": "hi" }
        }));
        assert_eq!(bg.pending_steers, 1);

        // Echoing the steer itself decrements pending_steers back to 0.
        bg.on_frame(&json!({
            "type": "user",
            "uuid": "steer-1",
            "isReplay": true,
            "message": { "role": "user", "content": "also check" }
        }));
        assert_eq!(bg.pending_steers, 0);

        // Subsequent foreground Bash tools are NOT scheduled for backgrounding.
        bg.on_frame(&bash_tool("tu-after-steer"));
        assert!(
            bg.next_due().is_none(),
            "foreground tool started after steer was consumed must not be auto-backgrounded"
        );

        // A result frame also clears any remaining pending steers and pending deadlines.
        bg.on_steer(Some("steer-2".into()));
        assert!(bg.next_due().is_some());
        bg.on_frame(&json!({ "type": "result", "subtype": "success", "is_error": false }));
        assert_eq!(bg.pending_steers, 0);
        assert!(bg.next_due().is_none());
        bg.on_frame(&bash_tool("tu-next-turn"));
        assert!(bg.next_due().is_none());
    }
}
