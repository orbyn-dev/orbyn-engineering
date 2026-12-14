//! Pure-GPUI rendering for the expandable cross-provider Team Setup panel.

use gpui::{
    Context, FocusHandle, FontWeight, IntoElement, KeyDownEvent, MouseDownEvent, ParentElement,
    SharedString, Styled, div, px,
};
use orbyn_native_theme::ThemeTokens;
use orbyn_native_ui::{ButtonSize, ButtonVariant, OrbynButton, ToggleSwitch, to_gpui_hsla};

use crate::crew::team_setup::{EffortLevel, ProviderKind, TeamSetupState};
use crate::crew::team_setup_sections::{
    accent_pill, action_btn, provider_toggle_chip, render_checks_section, render_parallel_stepper,
};
use crate::crew::text_input::{TextInputKeyOutcome, handle_draft_key, render_draft_input};
use crate::crew::{CrewHubAction, CrewRole, LivingCrewWorkspace};

/// Renders the expandable cross-provider Team Setup panel.
pub fn render_team_setup(
    state: &TeamSetupState,
    focused_role: Option<CrewRole>,
    tokens: &ThemeTokens,
    cx: &mut Context<LivingCrewWorkspace>,
) -> impl IntoElement + use<> {
    render_team_setup_panel(
        state,
        focused_role,
        "",
        "",
        None,
        false,
        None,
        false,
        tokens,
        cx,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_team_setup_panel(
    state: &TeamSetupState,
    focused_role: Option<CrewRole>,
    custom_model_draft: &str,
    check_draft: &str,
    custom_model_focus: Option<&FocusHandle>,
    custom_model_focused: bool,
    check_focus: Option<&FocusHandle>,
    check_focused: bool,
    tokens: &ThemeTokens,
    cx: &mut Context<LivingCrewWorkspace>,
) -> impl IntoElement + use<> {
    let c = tokens.colors;
    let role = focused_role.unwrap_or(CrewRole::Builder);
    let bot = state.bot(role);

    let mut role_tabs = div().flex().items_center().gap(px(6.0));
    for candidate in CrewRole::ALL {
        role_tabs = role_tabs.child(accent_pill(
            SharedString::from(format!("setup-role-{}", candidate.id())),
            candidate.short_label().to_owned(),
            None,
            candidate == role,
            tokens,
            cx.listener(move |view, _e, _w, cx| {
                cx.stop_propagation();
                view.editing_role = Some(candidate);
                cx.notify();
            }),
        ));
    }

    let mut provider_chips = div().w_full().flex().flex_wrap().gap(px(6.0));
    for provider in ProviderKind::ALL {
        if !state.catalog.has_provider_models(provider) {
            continue;
        }
        let enabled = state.catalog.is_provider_enabled(provider);
        provider_chips = provider_chips.child(provider_toggle_chip(
            SharedString::from(format!("setup-provider-{}", provider.ui_provider().id())),
            provider,
            enabled,
            tokens,
            cx.listener(move |view, _e, _w, cx| {
                cx.stop_propagation();
                view.team_setup.catalog.toggle_provider_enabled(provider);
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
            Some(provider),
            is_selected,
            tokens,
            cx.listener(move |view, _e, _w, cx| {
                cx.stop_propagation();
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

    let custom_model_row = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(render_draft_input(
            SharedString::from("setup-custom-model-input"),
            custom_model_draft,
            "Add custom model ID (or id | Display Name)…".to_owned(),
            None,
            custom_model_focus,
            custom_model_focused,
            tokens,
            cx.listener(|view, _e: &MouseDownEvent, window, cx| {
                let handle = view.ensure_custom_model_focus(cx);
                window.focus(&handle, cx);
                cx.stop_propagation();
                cx.notify();
            }),
            cx.listener(|view, ev: &KeyDownEvent, _window, cx| {
                let outcome = handle_draft_key(&mut view.custom_model_draft, ev, cx);
                if outcome == TextInputKeyOutcome::Submit {
                    submit_custom_model_draft(view);
                    cx.notify();
                }
            }),
        ))
        .child(action_btn(
            SharedString::from("setup-add-model-btn"),
            "+ Add model",
            cx.listener(|view, _e, _w, cx| {
                cx.stop_propagation();
                submit_custom_model_draft(view);
                cx.notify();
            }),
        ));

    let mut effort_pills = div().flex().items_center().gap(px(6.0));
    for level in EffortLevel::ALL {
        effort_pills = effort_pills.child(accent_pill(
            SharedString::from(format!("setup-effort-{}-{}", role.id(), level.label())),
            level.label().to_owned(),
            None,
            bot.effort == level,
            tokens,
            cx.listener(move |view, _e, _w, cx| {
                cx.stop_propagation();
                view.team_setup.set_bot_effort(role, level);
                cx.notify();
            }),
        ));
    }

    let view_for_enabled = cx.entity().clone();
    let enabled_switch = ToggleSwitch::new(
        SharedString::from(format!("setup-enabled-{}", role.id())),
        bot.enabled,
    )
    .label("Enabled")
    .on_change(move |_next, _event, _window, cx| {
        view_for_enabled.update(cx, |view, cx| {
            view.team_setup.toggle_bot_enabled(role);
            cx.notify();
        });
    });

    let view_for_worktree = cx.entity().clone();
    let worktree_toggle = ToggleSwitch::new(
        SharedString::from(format!("setup-worktree-{}", role.id())),
        bot.isolated_worktree,
    )
    .label("Isolated worktree")
    .on_change(move |_next, _event, _window, cx| {
        view_for_worktree.update(cx, |view, cx| {
            view.team_setup.toggle_bot_worktree(role);
            view.hub.sync_from_team_setup(&view.team_setup);
            cx.notify();
        });
    });

    let checks_section =
        render_checks_section(state, check_draft, check_focus, check_focused, tokens, cx);

    let header_actions = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(action_btn(
            SharedString::from("setup-cancel-btn"),
            "Cancel",
            cx.listener(|view, _e, _w, cx| {
                cx.stop_propagation();
                view.dispatch_action(CrewHubAction::CancelTeamSetup);
                cx.notify();
            }),
        ))
        .child(
            OrbynButton::new("setup-apply-btn", "Done")
                .variant(ButtonVariant::Primary)
                .size(ButtonSize::Sm)
                .on_click(cx.listener(|view, _e, _w, cx| {
                    cx.stop_propagation();
                    let snapshot = view.team_setup.clone();
                    view.dispatch_action(CrewHubAction::ApplyTeamSetup(snapshot));
                    cx.notify();
                })),
        );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .p(px(tokens.spacing.lg))
        .rounded(px(tokens.radii.xl))
        .bg(to_gpui_hsla(c.surfaces.main))
        .border_1()
        .border_color(to_gpui_hsla(c.borders.line))
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(tokens.spacing.sm))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(tokens.spacing.md))
                        .child(
                            div()
                                .text_size(px(tokens.typography.body))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(to_gpui_hsla(c.text.t1))
                                .child(format!("Team Setup · {}", role.label())),
                        )
                        .child(role_tabs),
                )
                .child(header_actions),
        )
        .child(
            div()
                .w_full()
                .pt(px(14.0))
                .border_t_1()
                .border_color(to_gpui_hsla(c.borders.line))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(tokens.spacing.md))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(20.0))
                        .child(enabled_switch)
                        .child(worktree_toggle),
                )
                .child(effort_pills),
        )
        .child(
            div()
                .w_full()
                .pt(px(14.0))
                .border_t_1()
                .border_color(to_gpui_hsla(c.borders.line))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(tokens.typography.micro))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(to_gpui_hsla(c.text.t3))
                        .child("Enabled providers"),
                )
                .child(provider_chips),
        )
        .child(
            div()
                .w_full()
                .pt(px(14.0))
                .border_t_1()
                .border_color(to_gpui_hsla(c.borders.line))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(tokens.typography.micro))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(to_gpui_hsla(c.text.t3))
                        .child("Model (all enabled providers)"),
                )
                .child(model_pills)
                .child(custom_model_row),
        )
        .child(
            div()
                .w_full()
                .pt(px(14.0))
                .border_t_1()
                .border_color(to_gpui_hsla(c.borders.line))
                .flex()
                .flex_wrap()
                .items_start()
                .justify_between()
                .gap(px(tokens.spacing.md))
                .child(render_parallel_stepper(state.max_parallel_bots, tokens, cx))
                .child(checks_section),
        )
}

fn submit_custom_model_draft(view: &mut LivingCrewWorkspace) {
    let trimmed = view.custom_model_draft.trim().to_owned();
    if trimmed.is_empty() {
        return;
    }
    let (model_id, display_name) = match trimmed.split_once('|') {
        Some((id, name)) => (id.trim(), name.trim()),
        None => (trimmed.as_str(), trimmed.as_str()),
    };
    view.team_setup
        .catalog
        .add_custom_model(model_id, display_name);
    view.custom_model_draft.clear();
}
