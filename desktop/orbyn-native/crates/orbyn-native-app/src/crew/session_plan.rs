//! Auto Session Plan view model and pure-GPUI checklist synced to `orbyn_contracts`.

use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    div, px, relative,
};
use orbyn_contracts::{SessionPlan, SessionPlanState, SessionPlanStep, ShellEvent};
use orbyn_native_theme::ThemeTokens;
use orbyn_native_ui::to_gpui_hsla;

use crate::crew::{CrewHubAction, CrewRole, LivingCrewWorkspace};

/// Computed completion counts and integer percentage for an attached [`SessionPlan`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanProgress {
    pub completed: usize,
    pub total: usize,
    pub percent: u8,
}

/// Maps a [`SessionPlanStep`]'s `owner_bot` field to a canonical [`CrewRole`].
pub fn step_owner_role(step: &SessionPlanStep) -> Option<CrewRole> {
    step.owner_bot.as_deref().and_then(CrewRole::from_bot_id)
}

/// Returns `true` when `step` is marked completed via either `completed` or `status == "completed"`.
fn is_step_completed(step: &SessionPlanStep) -> bool {
    step.completed || step.status.as_deref() == Some("completed")
}

/// Live UI state for the Auto Session Plan card backed by [`SessionPlanState`].
#[derive(Debug, Clone, PartialEq)]
pub struct SessionPlanViewState {
    pub state: SessionPlanState,
    pub auto_synced: bool,
    pub sync_pending: bool,
    pub updates_since_checkpoint: u32,
    pub checkpoint_label: String,
    pub last_thread_seq: Option<i64>,
}

impl Default for SessionPlanViewState {
    fn default() -> Self {
        Self::new(SessionPlanState {
            revision: 0,
            plan: None,
        })
    }
}

impl SessionPlanViewState {
    /// Creates a view state wrapping an initial [`SessionPlanState`].
    pub fn new(initial: SessionPlanState) -> Self {
        Self {
            state: initial,
            auto_synced: true,
            sync_pending: false,
            updates_since_checkpoint: 0,
            checkpoint_label: "start".to_owned(),
            last_thread_seq: None,
        }
    }

    /// Canonical Rev 3 sample matching the `#ng-living-crew-hub` design reference.
    pub fn sample() -> Self {
        let plan = SessionPlan {
            id: "plan-gpui-phase3".to_owned(),
            title: "Phase 3 Living Crew Hub & Auto Session Plan".to_owned(),
            markdown: String::new(),
            constraints: String::new(),
            steps: vec![
                SessionPlanStep {
                    id: "step-1".to_owned(),
                    title: "Scaffold 5-crate GPUI workspace".to_owned(),
                    completed: true,
                    owner_bot: Some("chief".to_owned()),
                    status: Some("completed".to_owned()),
                    ..SessionPlanStep::default()
                },
                SessionPlanStep {
                    id: "step-2".to_owned(),
                    title: "Implement Light/Dark/Dim native tokens".to_owned(),
                    completed: true,
                    owner_bot: Some("builder".to_owned()),
                    status: Some("completed".to_owned()),
                    ..SessionPlanStep::default()
                },
                SessionPlanStep {
                    id: "step-3".to_owned(),
                    title: "Wire draggable 5px PaneSplitter".to_owned(),
                    completed: false,
                    owner_bot: Some("builder".to_owned()),
                    status: Some("completed".to_owned()),
                    ..SessionPlanStep::default()
                },
                SessionPlanStep {
                    id: "step-4".to_owned(),
                    title: "Verify 120fps scroll & reduce-motion".to_owned(),
                    completed: false,
                    owner_bot: Some("reviewer".to_owned()),
                    status: Some("in_progress".to_owned()),
                    ..SessionPlanStep::default()
                },
                SessionPlanStep {
                    id: "step-5".to_owned(),
                    title: "Sync mobile companion approval card".to_owned(),
                    completed: false,
                    owner_bot: Some("chief".to_owned()),
                    status: Some("pending".to_owned()),
                    ..SessionPlanStep::default()
                },
            ],
        };

        Self {
            state: SessionPlanState {
                revision: 3,
                plan: Some(plan),
            },
            auto_synced: true,
            sync_pending: false,
            updates_since_checkpoint: 3,
            checkpoint_label: "14:22".to_owned(),
            last_thread_seq: None,
        }
    }

    /// Applies an incoming [`SessionPlanState`], ignoring stale lower revisions and identical
    /// snapshots. Returns `true` when state changed.
    pub fn apply_plan_state(&mut self, next: SessionPlanState) -> bool {
        if next.revision < self.state.revision {
            return false;
        }
        if next.revision == self.state.revision && next.plan == self.state.plan {
            return false;
        }

        self.state = next;
        self.auto_synced = true;
        self.sync_pending = false;
        self.updates_since_checkpoint = self.updates_since_checkpoint.saturating_add(1);
        true
    }

    /// Inspects a [`ShellEvent`] for plan/thread invalidations belonging to `thread_id`.
    /// Sets `sync_pending = true` without double-counting `updates_since_checkpoint`
    /// (which increments when [`Self::apply_plan_state`] receives the new snapshot).
    pub fn apply_shell_event(&mut self, event: &ShellEvent, thread_id: &str) -> bool {
        match event {
            ShellEvent::DataChanged { what } => {
                let matches_plan = what == "workspace"
                    || what == "session_plan"
                    || what == "plan"
                    || (!thread_id.is_empty()
                        && (what
                            .strip_prefix("session_plan:")
                            .is_some_and(|t| t == thread_id)
                            || what.strip_prefix("plan:").is_some_and(|t| t == thread_id)));
                if matches_plan {
                    self.sync_pending = true;
                    true
                } else {
                    false
                }
            }
            ShellEvent::ThreadEvent {
                thread_id: ev_thread_id,
                seq,
            } => {
                if ev_thread_id == thread_id && self.last_thread_seq.is_none_or(|prev| *seq > prev)
                {
                    self.last_thread_seq = Some(*seq);
                    self.sync_pending = true;
                    true
                } else {
                    false
                }
            }
            ShellEvent::Navigate { .. }
            | ShellEvent::Command { .. }
            | ShellEvent::Changed
            | ShellEvent::Failed { .. }
            | ShellEvent::ShowPreview { .. }
            | ShellEvent::IdeModeChanged { .. }
            | ShellEvent::IdeOpenFile { .. }
            | ShellEvent::IdeSelectionHandoff { .. } => false,
        }
    }

    /// Computes completed/total step counts and integer percentage (`0..=100`).
    pub fn progress(&self) -> PlanProgress {
        let Some(plan) = &self.state.plan else {
            return PlanProgress {
                completed: 0,
                total: 0,
                percent: 0,
            };
        };
        let total = plan.steps.len();
        if total == 0 {
            return PlanProgress {
                completed: 0,
                total: 0,
                percent: 0,
            };
        }
        let completed = plan.steps.iter().filter(|s| is_step_completed(s)).count();
        let percent = ((completed.saturating_mul(100)) / total).min(100) as u8;
        PlanProgress {
            completed,
            total,
            percent,
        }
    }

    /// Resets the `Since you left` update counter to zero and records `label`.
    pub fn set_checkpoint(&mut self, label: impl Into<String>) {
        self.updates_since_checkpoint = 0;
        self.checkpoint_label = label.into();
    }
}

/// Renders the Auto Session Plan card with revision badge, progress bar, step checklist,
/// owner role badges, and `Since you left` checkpoint bar.
pub fn render_session_plan(
    state: &SessionPlanViewState,
    tokens: &ThemeTokens,
    cx: &mut Context<LivingCrewWorkspace>,
) -> impl IntoElement {
    let c = tokens.colors;
    let progress = state.progress();
    let fraction = f32::from(progress.percent) / 100.0;

    let (sync_label, sync_fg, sync_bg, sync_border) = if state.sync_pending {
        (
            format!("Rev {} · Syncing…", state.state.revision),
            c.semantic.amber,
            c.semantic.amber_bg,
            c.semantic.amber_border,
        )
    } else {
        (
            format!(
                "Rev {} · {}",
                state.state.revision,
                if state.auto_synced {
                    "Auto-synced"
                } else {
                    "Manual"
                }
            ),
            c.semantic.green,
            c.semantic.green_bg,
            c.semantic.green_border,
        )
    };

    let header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(tokens.spacing.sm))
        .child(
            div()
                .text_size(px(tokens.typography.body))
                .text_color(to_gpui_hsla(c.text.t1))
                .child("Auto Session Plan"),
        )
        .child(
            div()
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(tokens.radii.pill))
                .bg(to_gpui_hsla(sync_bg))
                .border_1()
                .border_color(to_gpui_hsla(sync_border))
                .text_size(px(tokens.typography.micro))
                .text_color(to_gpui_hsla(sync_fg))
                .child(sync_label),
        );

    let progress_section = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .text_size(px(tokens.typography.meta))
                .child(
                    div()
                        .text_color(to_gpui_hsla(c.text.t2))
                        .child("Checklist progress"),
                )
                .child(div().text_color(to_gpui_hsla(c.text.t1)).child(format!(
                    "{} of {} steps · {}%",
                    progress.completed, progress.total, progress.percent
                ))),
        )
        .child(
            div()
                .w_full()
                .h(px(6.0))
                .rounded(px(tokens.radii.pill))
                .bg(to_gpui_hsla(c.surfaces.raise))
                .child(
                    div()
                        .h_full()
                        .w(relative(fraction))
                        .rounded(px(tokens.radii.pill))
                        .bg(to_gpui_hsla(c.semantic.green)),
                ),
        );

    let mut checklist = div()
        .w_full()
        .flex()
        .flex_col()
        .rounded(px(tokens.radii.md))
        .bg(to_gpui_hsla(c.surfaces.bg))
        .border_1()
        .border_color(to_gpui_hsla(c.borders.line));

    if let Some(plan) = &state.state.plan {
        if plan.steps.is_empty() {
            checklist = checklist.child(
                div()
                    .p(px(tokens.spacing.md))
                    .text_size(px(tokens.typography.meta))
                    .text_color(to_gpui_hsla(c.text.t3))
                    .child("No steps in the active session plan yet."),
            );
        } else {
            let last_idx = plan.steps.len().saturating_sub(1);
            for (idx, step) in plan.steps.iter().enumerate() {
                checklist =
                    checklist.child(render_plan_step_row(idx, step, idx != last_idx, tokens));
            }
        }
    } else {
        checklist = checklist.child(
            div()
                .p(px(tokens.spacing.md))
                .text_size(px(tokens.typography.meta))
                .text_color(to_gpui_hsla(c.text.t3))
                .child("No session plan attached to this thread."),
        );
    }

    let checkpoint_bar = div()
        .w_full()
        .px(px(10.0))
        .py(px(8.0))
        .rounded(px(tokens.radii.md))
        .bg(to_gpui_hsla(c.surfaces.raise))
        .border_1()
        .border_color(to_gpui_hsla(c.borders.line))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(tokens.spacing.sm))
        .child(
            div()
                .flex()
                .items_center()
                .min_w_0()
                .gap(px(8.0))
                .text_size(px(tokens.typography.caption))
                .child(
                    div()
                        .text_color(to_gpui_hsla(c.text.t1))
                        .child("Since you left"),
                )
                .child(div().text_color(to_gpui_hsla(c.text.t3)).child(format!(
                    "{} updates since {}",
                    state.updates_since_checkpoint, state.checkpoint_label
                ))),
        )
        .child(
            div()
                .id("session-plan-set-checkpoint")
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(tokens.radii.sm))
                .bg(to_gpui_hsla(c.surfaces.main))
                .border_1()
                .border_color(to_gpui_hsla(c.borders.line2))
                .text_size(px(tokens.typography.caption))
                .text_color(to_gpui_hsla(c.text.t1))
                .cursor_pointer()
                .on_click(cx.listener(|view, _event, _window, cx| {
                    view.dispatch_action(CrewHubAction::SetCheckpoint);
                    cx.notify();
                }))
                .child("Set checkpoint"),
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
                .child(progress_section)
                .child(checklist),
        )
        .child(checkpoint_bar)
}

fn render_plan_step_row(
    idx: usize,
    step: &SessionPlanStep,
    with_bottom_border: bool,
    tokens: &ThemeTokens,
) -> impl IntoElement {
    let c = tokens.colors;
    let completed = is_step_completed(step);
    let status_str =
        step.status
            .as_deref()
            .unwrap_or(if completed { "completed" } else { "pending" });

    let (icon, icon_fg, icon_bg, status_label) = if completed {
        ("✓", c.semantic.green, c.semantic.green_bg, "Done")
    } else {
        match status_str {
            "in_progress" => ("●", c.semantic.accent, c.semantic.accent_bg, "Active"),
            "failed" => ("✕", c.semantic.red, c.semantic.red_bg, "Failed"),
            "cancelled" => ("–", c.text.t4, c.surfaces.raise, "Cancelled"),
            _ => ("○", c.text.t4, c.surfaces.main, "Pending"),
        }
    };

    let mut row = div()
        .w_full()
        .px(px(10.0))
        .py(px(7.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(tokens.spacing.sm));

    if with_bottom_border {
        row = row.border_b_1().border_color(to_gpui_hsla(c.borders.line));
    }

    let left = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .min_w_0()
        .flex_1()
        .child(
            div()
                .size(px(18.0))
                .flex_shrink_0()
                .rounded(px(tokens.radii.pill))
                .bg(to_gpui_hsla(icon_bg))
                .border_1()
                .border_color(to_gpui_hsla(c.borders.line2))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(tokens.typography.micro))
                .text_color(to_gpui_hsla(icon_fg))
                .child(icon),
        )
        .child(
            div()
                .text_size(px(tokens.typography.meta))
                .text_color(to_gpui_hsla(c.text.t1))
                .child(format!("{}. {}", idx + 1, step.title)),
        );

    let mut right = div().flex().items_center().gap(px(6.0)).child(
        div()
            .text_size(px(tokens.typography.micro))
            .text_color(to_gpui_hsla(icon_fg))
            .child(status_label),
    );

    if let Some(owner_role) = step_owner_role(step) {
        let role_color = owner_role.color(&c);
        right = right.child(
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(tokens.radii.sm))
                .bg(to_gpui_hsla(c.surfaces.raise))
                .border_1()
                .border_color(to_gpui_hsla(c.borders.line))
                .text_size(px(tokens.typography.micro))
                .text_color(to_gpui_hsla(c.text.t2))
                .child(
                    div()
                        .size(px(6.0))
                        .flex_shrink_0()
                        .rounded(px(tokens.radii.pill))
                        .bg(to_gpui_hsla(role_color)),
                )
                .child(owner_role.short_label()),
        );
    }

    row.child(left).child(right)
}
