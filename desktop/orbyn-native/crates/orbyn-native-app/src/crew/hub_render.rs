//! Pure-GPUI rendering for the 4-role Living Crew Hub cards and Collaboration Strip.

use gpui::{
    ClickEvent, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use orbyn_native_theme::{RgbaColor, ThemeTokens};
use orbyn_native_ui::{BotFace, ProviderLogo, to_gpui_hsla};

use crate::crew::hub::{CrewCardModel, CrewHubState};
use crate::crew::session_plan::PlanProgress;
use crate::crew::team_setup::ProviderKind;
use crate::crew::{CrewHubAction, CrewRole, LivingCrewWorkspace};

/// Renders the 4 equal-height Crew Hub cards above the Living Team Collaboration Strip.
pub fn render_crew_hub(
    state: &CrewHubState,
    plan_revision: u32,
    progress: PlanProgress,
    tokens: &ThemeTokens,
    cx: &mut Context<LivingCrewWorkspace>,
) -> impl IntoElement {
    render_crew_hub_with_state(state, None, true, plan_revision, progress, tokens, cx)
}

pub(crate) fn render_crew_hub_with_state(
    state: &CrewHubState,
    editing_role: Option<CrewRole>,
    peek_open: bool,
    plan_revision: u32,
    progress: PlanProgress,
    tokens: &ThemeTokens,
    cx: &mut Context<LivingCrewWorkspace>,
) -> impl IntoElement {
    let mut cards_row = div()
        .w_full()
        .flex()
        .items_stretch()
        .gap(px(tokens.spacing.md));

    for card in &state.cards {
        cards_row = cards_row.child(render_crew_card(
            card,
            state.selected_peek_role,
            editing_role,
            peek_open,
            tokens,
            cx,
        ));
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(tokens.spacing.md))
        .child(cards_row)
        .child(render_collaboration_strip(
            state,
            peek_open,
            plan_revision,
            progress,
            tokens,
            cx,
        ))
}

#[derive(Clone, Copy)]
enum CardBtnStyle {
    Default,
    ActiveAccent,
    ActivePrimary,
}

fn render_crew_card(
    card: &CrewCardModel,
    selected_peek: Option<CrewRole>,
    editing_role: Option<CrewRole>,
    peek_open: bool,
    tokens: &ThemeTokens,
    cx: &mut Context<LivingCrewWorkspace>,
) -> impl IntoElement {
    let c = tokens.colors;
    let role = card.role;
    let idx = role.index();
    let is_peeked = peek_open && selected_peek == Some(role);
    let is_editing = editing_role == Some(role);
    let (status_fg, status_bg, status_border) = card.status.badge_colors(&c);
    let card_border = if is_peeked || is_editing {
        c.semantic.accent_border
    } else {
        c.borders.line
    };

    let avatar = BotFace::new(role.bot_role())
        .expression(card.status.bot_expression())
        .size_px(34.0);

    let status_pill = div()
        .flex()
        .items_center()
        .gap(px(5.0))
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(tokens.radii.pill))
        .bg(to_gpui_hsla(status_bg))
        .border_1()
        .border_color(to_gpui_hsla(status_border))
        .text_size(px(tokens.typography.micro))
        .text_color(to_gpui_hsla(status_fg))
        .child(
            div()
                .size(px(6.0))
                .flex_shrink_0()
                .rounded(px(tokens.radii.pill))
                .bg(to_gpui_hsla(status_fg)),
        )
        .child(card.status.label());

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
                .gap(px(tokens.spacing.sm))
                .min_w_0()
                .child(avatar)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(tokens.typography.body))
                                .text_color(to_gpui_hsla(c.text.t1))
                                .child(role.label()),
                        )
                        .child(
                            div()
                                .text_size(px(tokens.typography.micro))
                                .text_color(to_gpui_hsla(c.text.t3))
                                .child(role.subtitle()),
                        ),
                ),
        )
        .child(status_pill);

    let provider_kind = ProviderKind::from_label(&card.provider_label).ui_provider();
    let provider_pill = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(tokens.radii.sm))
        .bg(to_gpui_hsla(c.surfaces.raise))
        .border_1()
        .border_color(to_gpui_hsla(c.borders.line))
        .text_size(px(tokens.typography.caption))
        .text_color(to_gpui_hsla(c.text.t2))
        .child(ProviderLogo::new(provider_kind).size(13.0))
        .child(format!("{} · {}", card.provider_label, card.model_label));

    let chevron = if card.details_expanded { "▾" } else { "▸" };
    let details_border = if card.details_expanded {
        c.borders.line2
    } else {
        c.borders.line
    };
    let mut details = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .rounded(px(tokens.radii.md))
        .bg(to_gpui_hsla(c.surfaces.bg))
        .border_1()
        .border_color(to_gpui_hsla(details_border))
        .p(px(tokens.spacing.sm))
        .child(
            div()
                .id(SharedString::from(format!("hub-details-btn-{idx}")))
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .cursor_pointer()
                .text_size(px(tokens.typography.caption))
                .text_color(to_gpui_hsla(c.text.t2))
                .on_click(cx.listener(move |view, _event, _window, cx| {
                    cx.stop_propagation();
                    view.hub.toggle_details(role);
                    cx.notify();
                }))
                .child(format!("{chevron} Bot details"))
                .child(
                    div()
                        .text_size(px(tokens.typography.micro))
                        .text_color(to_gpui_hsla(if card.details_expanded {
                            c.semantic.accent
                        } else {
                            c.text.t4
                        }))
                        .child(if card.details_expanded {
                            "Hide"
                        } else {
                            "Expand"
                        }),
                ),
        );

    if card.details_expanded {
        let wt = if card.worktree_enabled {
            "Isolated worktree"
        } else {
            "Shared workspace"
        };
        details = details
            .child(detail_kv_row("Worktree", wt, tokens))
            .child(detail_kv_row(
                "Threads",
                &format!("{} active", card.active_threads),
                tokens,
            ))
            .child(detail_kv_row("Tools", &card.tools_summary, tokens));
    }

    let actions = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(px(6.0))
        .child(card_btn(
            SharedString::from(format!("hub-new-thread-{idx}")),
            "New thread",
            CardBtnStyle::Default,
            tokens,
            cx.listener(move |view, _e, _w, cx| {
                cx.stop_propagation();
                view.dispatch_action(CrewHubAction::NewThread(role));
                cx.notify();
            }),
        ))
        .child(card_btn(
            SharedString::from(format!("hub-edit-{idx}")),
            "Edit",
            if is_editing {
                CardBtnStyle::ActiveAccent
            } else {
                CardBtnStyle::Default
            },
            tokens,
            cx.listener(move |view, _e, _w, cx| {
                cx.stop_propagation();
                view.dispatch_action(CrewHubAction::EditBot(role));
                cx.notify();
            }),
        ))
        .child(card_btn(
            SharedString::from(format!("hub-peek-{idx}")),
            "Peek",
            if is_peeked {
                CardBtnStyle::ActivePrimary
            } else {
                CardBtnStyle::Default
            },
            tokens,
            cx.listener(move |view, _e, _w, cx| {
                cx.stop_propagation();
                view.dispatch_action(CrewHubAction::PeekBot(role));
                cx.notify();
            }),
        ));

    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .justify_between()
        .p(px(tokens.spacing.md))
        .rounded(px(tokens.radii.lg))
        .bg(to_gpui_hsla(c.surfaces.main))
        .border_1()
        .border_color(to_gpui_hsla(card_border))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(tokens.spacing.sm))
                .child(header)
                .child(div().flex().child(provider_pill))
                .child(
                    div()
                        .text_size(px(tokens.typography.meta))
                        .text_color(to_gpui_hsla(c.text.t2))
                        .child(card.description.clone()),
                )
                .child(details),
        )
        .child(
            div()
                .w_full()
                .pt(px(tokens.spacing.sm))
                .mt(px(tokens.spacing.sm))
                .border_t_1()
                .border_color(to_gpui_hsla(c.borders.line))
                .flex()
                .flex_col()
                .gap(px(tokens.spacing.xs))
                .child(
                    div()
                        .text_size(px(tokens.typography.micro))
                        .text_color(to_gpui_hsla(c.text.t3))
                        .child(card.activity_summary.clone()),
                )
                .child(actions),
        )
}

fn card_btn(
    id: SharedString,
    label: &'static str,
    style: CardBtnStyle,
    tokens: &ThemeTokens,
    handler: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let c = tokens.colors;
    let (bg, fg, border): (RgbaColor, RgbaColor, RgbaColor) = match style {
        CardBtnStyle::Default => (c.surfaces.raise, c.text.t1, c.borders.line2),
        CardBtnStyle::ActiveAccent => (
            c.semantic.accent_bg,
            c.semantic.accent,
            c.semantic.accent_border,
        ),
        CardBtnStyle::ActivePrimary => (c.button.btn, c.button.btnt, c.semantic.accent_border),
    };
    div()
        .id(id)
        .px(px(8.0))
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

fn detail_kv_row(label: &str, value: &str, tokens: &ThemeTokens) -> impl IntoElement {
    let c = tokens.colors;
    div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(tokens.spacing.sm))
        .text_size(px(tokens.typography.micro))
        .child(
            div()
                .text_color(to_gpui_hsla(c.text.t3))
                .child(label.to_owned()),
        )
        .child(
            div()
                .text_color(to_gpui_hsla(c.text.t1))
                .child(value.to_owned()),
        )
}

fn render_collaboration_strip(
    state: &CrewHubState,
    peek_open: bool,
    plan_revision: u32,
    progress: PlanProgress,
    tokens: &ThemeTokens,
    cx: &mut Context<LivingCrewWorkspace>,
) -> impl IntoElement {
    let c = tokens.colors;
    let mut rail = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(tokens.spacing.sm));

    for node in &state.handoff_nodes {
        let role = node.role;
        let is_selected = peek_open && state.selected_peek_role == Some(role);
        let (node_bg, node_border) = if is_selected {
            (c.semantic.accent_bg, c.semantic.accent_border)
        } else {
            (c.surfaces.bg, c.borders.line)
        };

        rail = rail.child(
            div()
                .id(SharedString::from(format!("collab-node-{}", role.id())))
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(tokens.spacing.sm))
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(tokens.radii.md))
                .bg(to_gpui_hsla(node_bg))
                .border_1()
                .border_color(to_gpui_hsla(node_border))
                .cursor_pointer()
                .on_click(cx.listener(move |view, _event, _window, cx| {
                    cx.stop_propagation();
                    view.dispatch_action(CrewHubAction::PeekBot(role));
                    cx.notify();
                }))
                .child(
                    div()
                        .size(px(10.0))
                        .flex_shrink_0()
                        .rounded(px(tokens.radii.pill))
                        .bg(to_gpui_hsla(role.color(&c))),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(tokens.typography.meta))
                                .text_color(to_gpui_hsla(c.text.t1))
                                .child(role.short_label()),
                        )
                        .child(
                            div()
                                .text_size(px(tokens.typography.micro))
                                .text_color(to_gpui_hsla(c.text.t3))
                                .child(format!("{} · {}", node.timer_label, node.activity_label)),
                        ),
                ),
        );

        if let Some(edge_label) = node.handoff_edge_label {
            rail = rail.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .px(px(4.0))
                    .text_size(px(tokens.typography.micro))
                    .text_color(to_gpui_hsla(c.text.t3))
                    .child("→")
                    .child(edge_label),
            );
        }
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(tokens.spacing.sm))
        .p(px(tokens.spacing.md))
        .rounded(px(tokens.radii.lg))
        .bg(to_gpui_hsla(c.surfaces.main))
        .border_1()
        .border_color(to_gpui_hsla(c.borders.line))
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
                        .gap(px(tokens.spacing.sm))
                        .child(
                            div()
                                .text_size(px(tokens.typography.body))
                                .text_color(to_gpui_hsla(c.text.t1))
                                .child("Living Team Collaboration Strip"),
                        )
                        .child(
                            div()
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded(px(tokens.radii.pill))
                                .bg(to_gpui_hsla(c.semantic.green_bg))
                                .border_1()
                                .border_color(to_gpui_hsla(c.semantic.green_border))
                                .text_size(px(tokens.typography.micro))
                                .text_color(to_gpui_hsla(c.semantic.green))
                                .child(format!(
                                    "SessionPlan Rev {plan_revision} · {}%",
                                    progress.percent
                                )),
                        ),
                )
                .child(
                    div()
                        .text_size(px(tokens.typography.micro))
                        .text_color(to_gpui_hsla(c.text.t3))
                        .child("Click any bot to peek live session"),
                ),
        )
        .child(rail)
}
