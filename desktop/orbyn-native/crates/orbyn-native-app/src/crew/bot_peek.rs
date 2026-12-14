//! Live Bot Session Peek state, tool trace lifecycle, pause/resume, and steering.

use crate::crew::{CrewBotStatus, CrewRole};

pub use crate::crew::bot_peek_render::render_bot_peek;

/// Lifecycle state of an active tool invocation in the Live Bot Session Peek.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolTraceStatus {
    Running,
    Passed,
    Failed,
}

impl ToolTraceStatus {
    /// Human-readable status label for tool trace rows.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Passed => "Passed",
            Self::Failed => "Failed",
        }
    }
}

/// Single tool invocation displayed in `Active Calls`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolTraceEntry {
    pub tool_name: String,
    pub summary: String,
    pub duration_label: String,
    pub status: ToolTraceStatus,
}

/// Live state for the Bot Session Peek panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotPeekState {
    pub open: bool,
    pub role: CrewRole,
    pub provider_label: String,
    pub status: CrewBotStatus,
    pub elapsed_label: String,
    pub streaming_thought: String,
    pub active_calls: Vec<ToolTraceEntry>,
    pub paused: bool,
    pub steer_draft: String,
    pub steer_history: Vec<String>,
    pre_pause_status: CrewBotStatus,
}

impl Default for BotPeekState {
    fn default() -> Self {
        Self {
            open: true,
            role: CrewRole::Builder,
            provider_label: "Codex · GPT-5.2".to_owned(),
            status: CrewBotStatus::Coding,
            elapsed_label: "2:08".to_owned(),
            streaming_thought: "Binding pointer drag delta on PaneSplitter to splitter_offset_px with 8.3ms frame clamping and ArrowUp/ArrowDown 16px steps.".to_owned(),
            active_calls: vec![
                ToolTraceEntry {
                    tool_name: "apply_patch".to_owned(),
                    summary: "splitter.rs (+64 -11)".to_owned(),
                    duration_label: "0.4s".to_owned(),
                    status: ToolTraceStatus::Passed,
                },
                ToolTraceEntry {
                    tool_name: "cargo test".to_owned(),
                    summary: "splitter (14 passed)".to_owned(),
                    duration_label: "1.2s".to_owned(),
                    status: ToolTraceStatus::Running,
                },
            ],
            paused: false,
            steer_draft: String::new(),
            steer_history: Vec::new(),
            pre_pause_status: CrewBotStatus::Coding,
        }
    }
}

impl BotPeekState {
    /// Creates a closed peek state focused on `role`.
    pub fn new(role: CrewRole) -> Self {
        Self {
            open: false,
            role,
            provider_label: String::new(),
            status: CrewBotStatus::Ready,
            elapsed_label: "0:00".to_owned(),
            streaming_thought: String::new(),
            active_calls: Vec::new(),
            paused: false,
            steer_draft: String::new(),
            steer_history: Vec::new(),
            pre_pause_status: CrewBotStatus::Ready,
        }
    }

    /// Opens the peek inspector for `role` with its current provider, status, timer, and thought.
    pub fn open_for(
        &mut self,
        role: CrewRole,
        provider_label: impl Into<String>,
        status: CrewBotStatus,
        elapsed_label: impl Into<String>,
        streaming_thought: impl Into<String>,
    ) {
        let switched_role = self.role != role;
        self.open = true;
        self.role = role;
        self.provider_label = provider_label.into();
        self.status = status;
        self.paused = status == CrewBotStatus::Paused;
        if switched_role {
            self.pre_pause_status = if status == CrewBotStatus::Paused {
                CrewBotStatus::Ready
            } else {
                status
            };
            self.active_calls.clear();
            self.steer_draft.clear();
            self.steer_history.clear();
        } else if status != CrewBotStatus::Paused {
            self.pre_pause_status = status;
        }
        self.elapsed_label = elapsed_label.into();
        self.streaming_thought = streaming_thought.into();
    }

    /// Closes the peek inspector without discarding history.
    pub fn close(&mut self) {
        self.open = false;
    }

    /// Pauses the peeked bot and records its previous active status for later resume.
    pub fn pause(&mut self) {
        if !self.paused {
            if self.status != CrewBotStatus::Paused {
                self.pre_pause_status = self.status;
            }
            self.paused = true;
            self.status = CrewBotStatus::Paused;
        }
    }

    /// Resumes the peeked bot, restoring its pre-pause operational status.
    pub fn resume(&mut self) {
        if self.paused {
            self.paused = false;
            self.status = if self.pre_pause_status == CrewBotStatus::Paused {
                CrewBotStatus::Coding
            } else {
                self.pre_pause_status
            };
        }
    }

    /// Toggles pause state and returns `true` if now paused.
    pub fn toggle_pause(&mut self) -> bool {
        if self.paused {
            self.resume();
        } else {
            self.pause();
        }
        self.paused
    }

    /// Updates the pending steer instruction draft.
    pub fn set_steer_draft(&mut self, draft: impl Into<String>) {
        self.steer_draft = draft.into();
    }

    /// Submits the current steer draft: trims whitespace, ignores blank input, appends to
    /// `steer_history`, resumes a paused bot, and clears `steer_draft`.
    pub fn submit_steer(&mut self) -> Option<String> {
        let trimmed = self.steer_draft.trim().to_owned();
        self.steer_draft.clear();
        if trimmed.is_empty() {
            return None;
        }
        if self.paused {
            self.resume();
        }
        self.steer_history.push(trimmed.clone());
        Some(trimmed)
    }

    /// Appends a new running tool call to `active_calls`.
    pub fn push_tool_call(&mut self, tool_name: impl Into<String>, summary: impl Into<String>) {
        self.active_calls.push(ToolTraceEntry {
            tool_name: tool_name.into(),
            summary: summary.into(),
            duration_label: "running".to_owned(),
            status: ToolTraceStatus::Running,
        });
    }

    /// Marks the most recent running tool call matching `tool_name` as finished with `status`
    /// and `duration_label`. Returns `true` if a matching running entry was updated.
    pub fn complete_tool_call(
        &mut self,
        tool_name: &str,
        status: ToolTraceStatus,
        duration_label: impl Into<String>,
    ) -> bool {
        if let Some(entry) = self
            .active_calls
            .iter_mut()
            .rev()
            .find(|call| call.tool_name == tool_name && call.status == ToolTraceStatus::Running)
        {
            entry.status = status;
            entry.duration_label = duration_label.into();
            true
        } else {
            false
        }
    }
}
