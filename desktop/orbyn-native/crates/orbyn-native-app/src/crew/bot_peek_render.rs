//! Pure-GPUI rendering for the Live Bot Session Peek card.

use gpui::{
    Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px, svg,
};
use orbyn_native_theme::ThemeTokens;
use orbyn_native_ui::{BotFace, StatusPill, TextInput, TextInputState, to_gpui_hsla};

use crate::crew::bot_peek::{BotPeekState, ToolTraceStatus};
use crate::crew::{CrewHubAction, LivingCrewWorkspace};

/// Renders the Live Bot Session Peek card with `Pause`/`Resume`, `Close`,
/// `Streaming thought`, `Active Calls` tool trace list, and native steer `TextInput`.
pub fn render_bot_peek(
    state: &BotPeekState,
    tokens: &ThemeTokens,
    cx: &mut Context<LivingCrewWorkspace>,
) -> impl IntoElement {
    render_bot_peek_panel(state, None, tokens, cx)
}

pub(crate) fn render_bot_peek_panel(
    state: &BotPeekState,
    steer_input: Option<Entity<TextInputState>>,
    tokens: &ThemeTokens,
    cx: &mut Context<LivingCrewWorkspace>,
) -> impl IntoElement {
    let c = tokens.colors;
    let role = state.role;
    let pause_label = if state.paused { "Resume" } else { "Pause" };
    let pause_icon = if state.paused {
        "icons/play.svg"
    } else {
        "icons/pause.svg"
    };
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
                .gap(px(10.0))
                .min_w_0()
                .child(
                    BotFace::new(role.bot_role())
                        .expression(state.status.bot_expression())
                        .size_px(28.0),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(tokens.typography.body))
                                .font_weight(FontWeight::SEMIBOLD)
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
                .child(StatusPill::new(state.status.status_tone()).label(state.status.label()))
                .child(
                    div()
                        .id("bot-peek-pause-btn")
                        .h(px(26.0))
                        .px(px(10.0))
                        .rounded_full()
                        .bg(to_gpui_hsla(c.surfaces.main))
                        .border_1()
                        .border_color(to_gpui_hsla(c.borders.line2))
                        .hover(|s| s.bg(to_gpui_hsla(c.surfaces.hover)))
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .text_size(px(tokens.typography.caption))
                        .font_weight(FontWeight::MEDIUM)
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
                        .child(
                            svg()
                                .path(pause_icon)
                                .size(px(11.0))
                                .text_color(to_gpui_hsla(c.text.t2)),
                        )
                        .child(pause_label),
                )
                .child(
                    div()
                        .id("bot-peek-close-btn")
                        .size(px(26.0))
                        .rounded_full()
                        .hover(|s| s.bg(to_gpui_hsla(c.surfaces.hover)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_click(cx.listener(|view, _event, _window, cx| {
                            cx.stop_propagation();
                            view.dispatch_action(CrewHubAction::ClosePeek);
                            cx.notify();
                        }))
                        .child(
                            svg()
                                .path("icons/x.svg")
                                .size(px(13.0))
                                .text_color(to_gpui_hsla(c.text.t3)),
                        ),
                ),
        );

    let thought_section = div()
        .w_full()
        .pt(px(14.0))
        .border_t_1()
        .border_color(to_gpui_hsla(c.borders.line))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(tokens.typography.micro))
                .font_weight(FontWeight::MEDIUM)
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

    let calls_section = render_calls_section(state, tokens);

    let steer_input_for_btn = steer_input.clone();
    let steer_field = if let Some(input) = steer_input {
        div()
            .flex_1()
            .min_w_0()
            .child(TextInput::new("bot-peek-steer-input", &input))
    } else {
        div()
            .flex_1()
            .min_w_0()
            .px(px(10.0))
            .py(px(6.0))
            .rounded(px(tokens.radii.md))
            .bg(to_gpui_hsla(c.surfaces.raise))
            .text_size(px(tokens.typography.caption))
            .text_color(to_gpui_hsla(c.text.t3))
            .child(format!(
                "Steer {} directly without leaving Chief thread...",
                role.short_label()
            ))
    };

    let steer_row = div()
        .w_full()
        .pt(px(14.0))
        .border_t_1()
        .border_color(to_gpui_hsla(c.borders.line))
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(steer_field)
        .child(
            div()
                .id("bot-peek-steer-btn")
                .h(px(30.0))
                .px(px(12.0))
                .rounded_full()
                .bg(to_gpui_hsla(c.button.btn))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.0))
                .text_size(px(tokens.typography.caption))
                .font_weight(FontWeight::MEDIUM)
                .text_color(to_gpui_hsla(c.button.btnt))
                .cursor_pointer()
                .on_click(cx.listener(move |view, _event, window, cx| {
                    cx.stop_propagation();
                    let draft = steer_input_for_btn
                        .as_ref()
                        .map(|entity| entity.read(cx).text().to_owned())
                        .unwrap_or_else(|| view.bot_peek.steer_draft.clone());
                    if draft.trim().is_empty() {
                        if let Some(entity) = &steer_input_for_btn {
                            let handle = entity.read(cx).focus_handle().clone();
                            window.focus(&handle, cx);
                        }
                    } else {
                        view.dispatch_action(CrewHubAction::SteerBot {
                            role,
                            instruction: draft,
                        });
                        if let Some(entity) = &steer_input_for_btn {
                            entity.update(cx, |input_state, cx| input_state.clear(cx));
                        }
                    }
                    cx.notify();
                }))
                .child(
                    svg()
                        .path("icons/send.svg")
                        .size(px(12.0))
                        .text_color(to_gpui_hsla(c.button.btnt)),
                )
                .child("Send"),
        );

    div()
        .w_full()
        .h_full()
        .flex()
        .flex_col()
        .justify_between()
        .gap(px(tokens.spacing.md))
        .p(px(tokens.spacing.lg))
        .rounded(px(tokens.radii.xl))
        .bg(to_gpui_hsla(c.surfaces.main))
        .border_1()
        .border_color(to_gpui_hsla(c.borders.line))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(header)
                .child(thought_section)
                .child(calls_section),
        )
        .child(steer_row)
}

fn render_calls_section(state: &BotPeekState, tokens: &ThemeTokens) -> impl IntoElement {
    let c = tokens.colors;
    let mut calls_list = div().w_full().flex().flex_col().gap(px(8.0));

    if state.active_calls.is_empty() {
        calls_list = calls_list.child(
            div()
                .text_size(px(tokens.typography.caption))
                .text_color(to_gpui_hsla(c.text.t3))
                .child("No active tool calls."),
        );
    } else {
        for call in &state.active_calls {
            let (icon_path, icon_color, meta_color) = match call.status {
                ToolTraceStatus::Running => {
                    ("icons/activity.svg", c.semantic.accent, c.semantic.accent)
                }
                ToolTraceStatus::Passed => ("icons/check.svg", c.semantic.green, c.text.t3),
                ToolTraceStatus::Failed => ("icons/x.svg", c.semantic.red, c.semantic.red),
            };
            calls_list = calls_list.child(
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
                            .gap(px(8.0))
                            .min_w_0()
                            .child(
                                svg()
                                    .path(icon_path)
                                    .size(px(12.0))
                                    .flex_shrink_0()
                                    .text_color(to_gpui_hsla(icon_color)),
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
        .pt(px(14.0))
        .border_t_1()
        .border_color(to_gpui_hsla(c.borders.line))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            svg()
                                .path("icons/activity.svg")
                                .size(px(12.0))
                                .text_color(to_gpui_hsla(c.text.t3)),
                        )
                        .child(
                            div()
                                .text_size(px(tokens.typography.micro))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(to_gpui_hsla(c.text.t3))
                                .child("Active Calls"),
                        ),
                )
                .child(
                    div()
                        .px(px(7.0))
                        .py(px(1.0))
                        .rounded_full()
                        .bg(to_gpui_hsla(c.surfaces.raise))
                        .text_size(px(tokens.typography.micro))
                        .text_color(to_gpui_hsla(c.text.t3))
                        .child(state.active_calls.len().to_string()),
                ),
        )
        .child(calls_list)
}
