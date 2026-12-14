//! Pure-GPUI rendering for the expandable cross-provider Team Setup panel.

use gpui::{
    ClickEvent, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use orbyn_native_theme::ThemeTokens;
use orbyn_native_ui::to_gpui_hsla;

use crate::crew::team_setup::{EffortLevel, TeamSetupState};
use crate::crew::{CrewHubAction, CrewRole, LivingCrewWorkspace};

/// Renders the expandable cross-provider Team Setup panel.
pub fn render_team_setup(
    state: &TeamSetupState,
    focused_role: Option<CrewRole>,
    tokens: &ThemeTokens,
    cx: &mut Context<LivingCrewWorkspace>,
) -> impl IntoElement {
    let c = tokens.colors;
    let role = focused_role.unwrap_or(CrewRole::Builder);
    let bot = state.bot(role);

    let mut role_tabs = div().flex().items_center().gap(px(6.0));
    for candidate in CrewRole::ALL {
        role_tabs = role_tabs.child(accent_pill(
            SharedString::from(format!("setup-role-{}", candidate.id())),
            candidate.short_label().to_owned(),
            candidate == role,
            tokens,
            cx.listener(move |view, _e, _w, cx| {
                view.editing_role = Some(candidate);
                cx.notify();
            }),
        ));
    }

    let mut model_pills = div().w_full().flex().flex_wrap().gap(px(6.0));
    for option in state.catalog.enabled_models() {
        let is_selected = option.provider == bot.provider && option.model_id == bot.model_id;
        let provider = option.provider;
        let model_id = option.model_id.clone();
        let label = format!("{} · {}", provider.label(), option.display_name);
        let id = SharedString::from(format!(
            "setup-model-{}-{}-{}",
            role.id(),
            provider.label(),
            model_id
        ));
        model_pills = model_pills.child(accent_pill(
            id,
            label,
            is_selected,
            tokens,
            cx.listener(move |view, _e, _w, cx| {
                if view
                    .team_setup
                    .select_bot_model(role, provider, &model_id)
                    .is_ok()
                {
                    view.hub.sync_from_team_setup(&view.team_setup);
                    view.sync_peek_provider_label();
                    cx.notify();
                }
            }),
        ));
    }

    let mut effort_pills = div().flex().items_center().gap(px(6.0));
    for level in EffortLevel::ALL {
        effort_pills = effort_pills.child(accent_pill(
            SharedString::from(format!("setup-effort-{}-{}", role.id(), level.label())),
            level.label().to_owned(),
            bot.effort == level,
            tokens,
            cx.listener(move |view, _e, _w, cx| {
                view.team_setup.set_bot_effort(role, level);
                cx.notify();
            }),
        ));
    }

    let enabled_switch = toggle_chip(
        SharedString::from(format!("setup-enabled-{}", role.id())),
        "Enabled",
        bot.enabled,
        tokens,
        cx.listener(move |view, _e, _w, cx| {
            view.team_setup.toggle_bot_enabled(role);
            cx.notify();
        }),
    );

    let worktree_toggle = toggle_chip(
        SharedString::from(format!("setup-worktree-{}", role.id())),
        "Isolated worktree",
        bot.isolated_worktree,
        tokens,
        cx.listener(move |view, _e, _w, cx| {
            view.team_setup.toggle_bot_worktree(role);
            view.hub.sync_from_team_setup(&view.team_setup);
            cx.notify();
        }),
    );

    let mut checks_tags = div().flex().flex_wrap().items_center().gap(px(6.0));
    for (idx, check) in state.checks_before_closing.iter().enumerate() {
        let check_owned = check.clone();
        checks_tags = checks_tags.child(
            div()
                .id(SharedString::from(format!("setup-check-{idx}")))
                .flex()
                .items_center()
                .gap(px(6.0))
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(tokens.radii.pill))
                .bg(to_gpui_hsla(c.surfaces.bg))
                .border_1()
                .border_color(to_gpui_hsla(c.borders.line2))
                .text_size(px(tokens.typography.micro))
                .text_color(to_gpui_hsla(c.text.t2))
                .cursor_pointer()
                .on_click(cx.listener(move |view, _e, _w, cx| {
                    view.team_setup.remove_check(&check_owned);
                    cx.notify();
                }))
                .child(check.clone())
                .child(div().text_color(to_gpui_hsla(c.text.t4)).child("×")),
        );
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(tokens.spacing.md))
        .p(px(tokens.spacing.md))
        .rounded(px(tokens.radii.lg))
        .bg(to_gpui_hsla(c.surfaces.main))
        .border_1()
        .border_color(to_gpui_hsla(c.borders.line2))
        .child(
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
                        .gap(px(tokens.spacing.md))
                        .child(
                            div()
                                .text_size(px(tokens.typography.body))
                                .text_color(to_gpui_hsla(c.text.t1))
                                .child(format!("Team Setup · {}", role.label())),
                        )
                        .child(role_tabs),
                )
                .child(
                    div()
                        .id("setup-apply-btn")
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(tokens.radii.sm))
                        .bg(to_gpui_hsla(c.button.btn))
                        .text_size(px(tokens.typography.caption))
                        .text_color(to_gpui_hsla(c.button.btnt))
                        .cursor_pointer()
                        .on_click(cx.listener(|view, _e, _w, cx| {
                            let snapshot = view.team_setup.clone();
                            view.dispatch_action(CrewHubAction::ApplyTeamSetup(snapshot));
                            cx.notify();
                        }))
                        .child("Done"),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(tokens.spacing.md))
                .child(enabled_switch)
                .child(worktree_toggle)
                .child(effort_pills),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(tokens.typography.micro))
                        .text_color(to_gpui_hsla(c.text.t3))
                        .child("Model (all enabled providers)"),
                )
                .child(model_pills),
        )
        .child(
            div()
                .w_full()
                .pt(px(tokens.spacing.sm))
                .border_t_1()
                .border_color(to_gpui_hsla(c.borders.line))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(tokens.spacing.md))
                .child(render_parallel_stepper(state.max_parallel_bots, tokens, cx))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(tokens.spacing.sm))
                        .child(
                            div()
                                .text_size(px(tokens.typography.micro))
                                .text_color(to_gpui_hsla(c.text.t3))
                                .child("Checks before closing"),
                        )
                        .child(checks_tags),
                ),
        )
}

fn render_parallel_stepper(
    value: u8,
    tokens: &ThemeTokens,
    cx: &mut Context<LivingCrewWorkspace>,
) -> impl IntoElement {
    let c = tokens.colors;
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(tokens.typography.caption))
                .text_color(to_gpui_hsla(c.text.t3))
                .child("Max parallel bots"),
        )
        .child(accent_pill(
            SharedString::from("setup-parallel-dec"),
            "-".to_owned(),
            false,
            tokens,
            cx.listener(|view, _e, _w, cx| {
                view.team_setup.decrement_parallel();
                cx.notify();
            }),
        ))
        .child(
            div()
                .px(px(6.0))
                .text_size(px(tokens.typography.meta))
                .text_color(to_gpui_hsla(c.text.t1))
                .child(value.to_string()),
        )
        .child(accent_pill(
            SharedString::from("setup-parallel-inc"),
            "+".to_owned(),
            false,
            tokens,
            cx.listener(|view, _e, _w, cx| {
                view.team_setup.increment_parallel();
                cx.notify();
            }),
        ))
}

fn accent_pill(
    id: SharedString,
    label: String,
    active: bool,
    tokens: &ThemeTokens,
    handler: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let c = tokens.colors;
    let (bg, fg, border) = if active {
        (
            c.semantic.accent_bg,
            c.semantic.accent,
            c.semantic.accent_border,
        )
    } else {
        (c.surfaces.bg, c.text.t2, c.borders.line2)
    };
    div()
        .id(id)
        .px(px(9.0))
        .py(px(4.0))
        .rounded(px(tokens.radii.sm))
        .bg(to_gpui_hsla(bg))
        .border_1()
        .border_color(to_gpui_hsla(border))
        .text_size(px(tokens.typography.caption))
        .text_color(to_gpui_hsla(fg))
        .cursor_pointer()
        .on_click(handler)
        .child(label)
}

fn toggle_chip(
    id: SharedString,
    label: &str,
    active: bool,
    tokens: &ThemeTokens,
    handler: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let c = tokens.colors;
    let (fg, bg, border) = if active {
        (
            c.semantic.green,
            c.semantic.green_bg,
            c.semantic.green_border,
        )
    } else {
        (c.text.t3, c.surfaces.bg, c.borders.line)
    };

    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.0))
        .px(px(9.0))
        .py(px(4.0))
        .rounded(px(tokens.radii.pill))
        .bg(to_gpui_hsla(bg))
        .border_1()
        .border_color(to_gpui_hsla(border))
        .text_size(px(tokens.typography.caption))
        .text_color(to_gpui_hsla(fg))
        .cursor_pointer()
        .on_click(handler)
        .child(
            div()
                .size(px(7.0))
                .rounded(px(tokens.radii.pill))
                .bg(to_gpui_hsla(fg)),
        )
        .child(format!("{label}: {}", if active { "On" } else { "Off" }))
}
