//! Pure-GPUI rendering for the Live Bot Session Peek card.

use gpui::{
    Context, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent, MouseDownEvent,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, div, px,
};
use orbyn_native_theme::ThemeTokens;
use orbyn_native_ui::{BotFace, to_gpui_hsla};

use crate::crew::bot_peek::{BotPeekState, ToolTraceStatus};
use crate::crew::text_input::{TextInputKeyOutcome, handle_draft_key, render_draft_input};
use crate::crew::{CrewHubAction, LivingCrewWorkspace};

/// Renders the Live Bot Session Peek card with `Pause`/`Resume`, `Steer`, `Close`,
/// `Streaming thought`, `Active Calls` tool trace list, and steer instruction bar.
pub fn render_bot_peek(
    state: &BotPeekState,
    tokens: &ThemeTokens,
    cx: &mut Context<LivingCrewWorkspace>,
) -> impl IntoElement {
    render_bot_peek_panel(state, None, false, tokens, cx)
}

pub(crate) fn render_bot_peek_panel(
    state: &BotPeekState,
    steer_focus: Option<&FocusHandle>,
    steer_focused: bool,
    tokens: &ThemeTokens,
    cx: &mut Context<LivingCrewWorkspace>,
) -> impl IntoElement {
    let c = tokens.colors;
    let role = state.role;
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
                    BotFace::new(role.bot_role())
                        .expression(state.status.bot_expression())
                        .size_px(26.0),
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
                            cx.stop_propagation();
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
                        .on_click(cx.listener(move |view, _event, window, cx| {
                            cx.stop_propagation();
                            let draft = view.bot_peek.steer_draft.clone();
                            if draft.trim().is_empty() {
                                let handle = view.ensure_steer_focus(cx);
                                window.focus(&handle, cx);
                            } else {
                                view.dispatch_action(CrewHubAction::SteerBot {
                                    role,
                                    instruction: draft,
                                });
                            }
                            cx.notify();
                        }))
                        .child("Steer"),
                )
                .child(
                    div()
                        .id("bot-peek-close-btn")
                        .px(px(7.0))
                        .py(px(4.0))
                        .rounded(px(tokens.radii.sm))
                        .bg(to_gpui_hsla(c.surfaces.raise))
                        .border_1()
                        .border_color(to_gpui_hsla(c.borders.line2))
                        .text_size(px(tokens.typography.caption))
                        .text_color(to_gpui_hsla(c.text.t2))
                        .cursor_pointer()
                        .on_click(cx.listener(|view, _event, _window, cx| {
                            cx.stop_propagation();
                            view.dispatch_action(CrewHubAction::ClosePeek);
                            cx.notify();
                        }))
                        .child("×"),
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

    let calls_card = render_calls_card(state, tokens);

    let steer_bar = render_draft_input(
        SharedString::from("bot-peek-steer-input"),
        &state.steer_draft,
        format!(
            "Steer {} directly without leaving Chief thread…",
            role.short_label()
        ),
        Some(format!("{} sent", state.steer_history.len())),
        steer_focus,
        steer_focused,
        tokens,
        cx.listener(|view, _e: &MouseDownEvent, window, cx| {
            let handle = view.ensure_steer_focus(cx);
            window.focus(&handle, cx);
            cx.stop_propagation();
            cx.notify();
        }),
        cx.listener(move |view, ev: &KeyDownEvent, _window, cx| {
            let outcome = handle_draft_key(&mut view.bot_peek.steer_draft, ev, cx);
            if outcome == TextInputKeyOutcome::Submit {
                let draft = view.bot_peek.steer_draft.clone();
                view.dispatch_action(CrewHubAction::SteerBot {
                    role,
                    instruction: draft,
                });
                cx.notify();
            }
        }),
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
        .child(div().w_full().flex().child(steer_bar))
}

fn render_calls_card(state: &BotPeekState, tokens: &ThemeTokens) -> impl IntoElement {
    let c = tokens.colors;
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

    div()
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
        .child(calls_body)
}
