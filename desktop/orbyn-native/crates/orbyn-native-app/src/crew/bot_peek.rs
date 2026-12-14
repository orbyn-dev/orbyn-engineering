//! Live Bot Session Peek state, tool trace lifecycle, pause/resume, steering,
//! and pure-GPUI inspector card.

use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    div, px,
};
use orbyn_native_theme::ThemeTokens;
use orbyn_native_ui::to_gpui_hsla;

use crate::crew::{CrewBotStatus, CrewHubAction, CrewRole, LivingCrewWorkspace};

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

/// Renders the Live Bot Session Peek card with `Pause`/`Resume`, `Steer`, `Streaming thought`,
/// `Active Calls` tool trace list, and steer instruction bar.
pub fn render_bot_peek(
    state: &BotPeekState,
    tokens: &ThemeTokens,
    cx: &mut Context<LivingCrewWorkspace>,
) -> impl IntoElement {
    let c = tokens.colors;
    let role = state.role;
    let role_color = role.color(&c);
    let (status_fg, status_bg, status_border) = state.status.badge_colors(&c);
    let pause_label = if state.paused { "Resume" } else { "Pause" };
    let is_paused = state.paused;

    let header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(tokens.spacing.sm))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .min_w_0()
                .child(
                    div()
                        .size(px(26.0))
                        .flex_shrink_0()
                        .rounded(px(tokens.radii.pill))
                        .bg(to_gpui_hsla(c.surfaces.raise))
                        .border_2()
                        .border_color(to_gpui_hsla(role_color))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .size(px(9.0))
                                .rounded(px(tokens.radii.pill))
                                .bg(to_gpui_hsla(role_color)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(tokens.typography.body))
                                .text_color(to_gpui_hsla(c.text.t1))
                                .child(format!("Live Bot Session Peek · {}", role.short_label())),
                        )
                        .child(
                            div()
                                .text_size(px(tokens.typography.micro))
                                .text_color(to_gpui_hsla(c.text.t3))
                                .child(format!(
                                    "{} · {}",
                                    state.provider_label, state.elapsed_label
                                )),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(px(tokens.radii.pill))
                        .bg(to_gpui_hsla(status_bg))
                        .border_1()
                        .border_color(to_gpui_hsla(status_border))
                        .text_size(px(tokens.typography.micro))
                        .text_color(to_gpui_hsla(status_fg))
                        .child(state.status.label()),
                )
                .child(
                    div()
                        .id("bot-peek-pause-btn")
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(tokens.radii.sm))
                        .bg(to_gpui_hsla(c.surfaces.raise))
                        .border_1()
                        .border_color(to_gpui_hsla(c.borders.line2))
                        .text_size(px(tokens.typography.caption))
                        .text_color(to_gpui_hsla(c.text.t1))
                        .cursor_pointer()
                        .on_click(cx.listener(move |view, _event, _window, cx| {
                            if is_paused {
                                view.dispatch_action(CrewHubAction::ResumeBot(role));
                            } else {
                                view.dispatch_action(CrewHubAction::PauseBot(role));
                            }
                            cx.notify();
                        }))
                        .child(pause_label),
                )
                .child(
                    div()
                        .id("bot-peek-steer-btn")
                        .px(px(9.0))
                        .py(px(4.0))
                        .rounded(px(tokens.radii.sm))
                        .bg(to_gpui_hsla(c.button.btn))
                        .text_size(px(tokens.typography.caption))
                        .text_color(to_gpui_hsla(c.button.btnt))
                        .cursor_pointer()
                        .on_click(cx.listener(move |view, _event, _window, cx| {
                            let draft = view.bot_peek.steer_draft.clone();
                            view.dispatch_action(CrewHubAction::SteerBot {
                                role,
                                instruction: draft,
                            });
                            cx.notify();
                        }))
                        .child("Steer"),
                ),
        );

    let thought_card = div()
        .w_full()
        .p(px(10.0))
        .rounded(px(tokens.radii.md))
        .bg(to_gpui_hsla(c.surfaces.bg))
        .border_1()
        .border_color(to_gpui_hsla(c.borders.line))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_size(px(tokens.typography.micro))
                .text_color(to_gpui_hsla(c.text.t3))
                .child("Streaming thought"),
        )
        .child(
            div()
                .text_size(px(tokens.typography.meta))
                .text_color(to_gpui_hsla(c.text.t2))
                .child(if state.streaming_thought.is_empty() {
                    "Waiting for next reasoning chunk…".to_owned()
                } else {
                    state.streaming_thought.clone()
                }),
        );

    let mut calls_body = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .p(px(tokens.spacing.sm));

    if state.active_calls.is_empty() {
        calls_body = calls_body.child(
            div()
                .text_size(px(tokens.typography.caption))
                .text_color(to_gpui_hsla(c.text.t3))
                .child("No active tool calls."),
        );
    } else {
        for call in &state.active_calls {
            let (dot_color, meta_color) = match call.status {
                ToolTraceStatus::Running => (c.semantic.accent, c.semantic.accent),
                ToolTraceStatus::Passed => (c.semantic.green, c.text.t3),
                ToolTraceStatus::Failed => (c.semantic.red, c.semantic.red),
            };
            calls_body = calls_body.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(tokens.spacing.sm))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .min_w_0()
                            .child(
                                div()
                                    .size(px(7.0))
                                    .flex_shrink_0()
                                    .rounded(px(tokens.radii.pill))
                                    .bg(to_gpui_hsla(dot_color)),
                            )
                            .child(
                                div()
                                    .text_size(px(tokens.typography.caption))
                                    .text_color(to_gpui_hsla(c.text.t1))
                                    .child(format!("{} {}", call.tool_name, call.summary)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(tokens.typography.micro))
                            .text_color(to_gpui_hsla(meta_color))
                            .child(format!("{} · {}", call.status.label(), call.duration_label)),
                    ),
            );
        }
    }

    let calls_card = div()
        .w_full()
        .flex()
        .flex_col()
        .rounded(px(tokens.radii.md))
        .bg(to_gpui_hsla(c.surfaces.bg))
        .border_1()
        .border_color(to_gpui_hsla(c.borders.line))
        .child(
            div()
                .w_full()
                .px(px(10.0))
                .py(px(6.0))
                .border_b_1()
                .border_color(to_gpui_hsla(c.borders.line))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(tokens.typography.caption))
                        .text_color(to_gpui_hsla(c.text.t2))
                        .child("Active Calls"),
                )
                .child(
                    div()
                        .px(px(6.0))
                        .py(px(1.0))
                        .rounded(px(tokens.radii.pill))
                        .bg(to_gpui_hsla(c.surfaces.raise))
                        .text_size(px(tokens.typography.micro))
                        .text_color(to_gpui_hsla(c.text.t3))
                        .child(state.active_calls.len().to_string()),
                ),
        )
        .child(calls_body);

    let steer_placeholder = if state.steer_draft.is_empty() {
        format!(
            "Steer {} directly without leaving Chief thread…",
            role.short_label()
        )
    } else {
        state.steer_draft.clone()
    };

    let steer_bar = div()
        .w_full()
        .px(px(10.0))
        .py(px(8.0))
        .rounded(px(tokens.radii.md))
        .bg(to_gpui_hsla(c.surfaces.bg))
        .border_1()
        .border_color(to_gpui_hsla(c.borders.line2))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(tokens.spacing.sm))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .text_size(px(tokens.typography.meta))
                .text_color(to_gpui_hsla(if state.steer_draft.is_empty() {
                    c.text.t3
                } else {
                    c.text.t1
                }))
                .child(steer_placeholder),
        )
        .child(
            div()
                .text_size(px(tokens.typography.micro))
                .text_color(to_gpui_hsla(c.text.t4))
                .child(format!("{} sent", state.steer_history.len())),
        );

    div()
        .w_full()
        .h_full()
        .flex()
        .flex_col()
        .justify_between()
        .gap(px(tokens.spacing.md))
        .p(px(tokens.spacing.md))
        .rounded(px(tokens.radii.lg))
        .bg(to_gpui_hsla(c.surfaces.main))
        .border_1()
        .border_color(to_gpui_hsla(c.borders.line))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(tokens.spacing.md))
                .child(header)
                .child(thought_card)
                .child(calls_card),
        )
        .child(steer_bar)
}
