//! Pure-GPUI rendering for the 4-role Living Crew Hub cards and Collaboration Strip.

use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px, svg,
};
use orbyn_native_theme::ThemeTokens;
use orbyn_native_ui::{
    BotFace, ButtonSize, ButtonVariant, OrbynButton, StatusPill, StatusTone, to_gpui_hsla,
};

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
        .gap(px(tokens.spacing.lg))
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
    let card_border = if is_peeked || is_editing {
        c.borders.line2
    } else {
        c.borders.line
    };

    let avatar = BotFace::new(role.bot_role())
        .expression(card.status.bot_expression())
        .size_px(34.0);

    let status_pill = StatusPill::new(card.status.status_tone()).label(card.status.label());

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
                .child(avatar)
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

    let provider_kind = ProviderKind::from_label(&card.provider_label);
    let provider_meta = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .text_size(px(tokens.typography.caption))
        .text_color(to_gpui_hsla(c.text.t2))
        .child(
            svg()
                .path(provider_kind.svg_path())
                .size(px(13.0))
                .flex_shrink_0()
                .text_color(to_gpui_hsla(c.text.t2)),
        )
        .child(format!("{} · {}", card.provider_label, card.model_label));

    let chevron_path = if card.details_expanded {
        "icons/chevron-down.svg"
    } else {
        "icons/chevron-right.svg"
    };
    let mut details = div().w_full().flex().flex_col().gap(px(6.0)).child(
        div()
            .id(SharedString::from(format!("hub-details-btn-{idx}")))
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .py(px(2.0))
            .cursor_pointer()
            .text_size(px(tokens.typography.caption))
            .text_color(to_gpui_hsla(c.text.t3))
            .hover(|s| s.text_color(to_gpui_hsla(c.text.t1)))
            .on_click(cx.listener(move |view, _event, _window, cx| {
                cx.stop_propagation();
                view.hub.toggle_details(role);
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .child(
                        svg()
                            .path(chevron_path)
                            .size(px(12.0))
                            .flex_shrink_0()
                            .text_color(to_gpui_hsla(c.text.t3)),
                    )
                    .child("Bot details"),
            )
            .child(
                div()
                    .text_size(px(tokens.typography.micro))
                    .text_color(to_gpui_hsla(c.text.t4))
                    .child(if card.details_expanded {
                        "Hide"
                    } else {
                        "Show"
                    }),
            ),
    );

    if card.details_expanded {
        let wt = if card.worktree_enabled {
            "Isolated worktree"
        } else {
            "Shared workspace"
        };
        details = details.child(
            div()
                .w_full()
                .pt(px(4.0))
                .pl(px(17.0))
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(detail_kv_row("Worktree", wt, tokens))
                .child(detail_kv_row(
                    "Threads",
                    &format!("{} active", card.active_threads),
                    tokens,
                ))
                .child(detail_kv_row("Tools", &card.tools_summary, tokens)),
        );
    }

    let actions = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(px(6.0))
        .child(
            OrbynButton::new(
                SharedString::from(format!("hub-new-thread-{idx}")),
                "New thread",
            )
            .variant(ButtonVariant::Secondary)
            .size(ButtonSize::Sm)
            .on_click(cx.listener(move |view, _e, _w, cx| {
                cx.stop_propagation();
                view.dispatch_action(CrewHubAction::NewThread(role));
                cx.notify();
            })),
        )
        .child(
            OrbynButton::new(SharedString::from(format!("hub-edit-{idx}")), "Edit")
                .variant(ButtonVariant::Secondary)
                .size(ButtonSize::Sm)
                .on_click(cx.listener(move |view, _e, _w, cx| {
                    cx.stop_propagation();
                    view.dispatch_action(CrewHubAction::EditBot(role));
                    cx.notify();
                })),
        )
        .child(
            OrbynButton::new(SharedString::from(format!("hub-peek-{idx}")), "Peek")
                .variant(ButtonVariant::Primary)
                .size(ButtonSize::Sm)
                .on_click(cx.listener(move |view, _e, _w, cx| {
                    cx.stop_propagation();
                    view.dispatch_action(CrewHubAction::PeekBot(role));
                    cx.notify();
                })),
        );

    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .justify_between()
        .p(px(tokens.spacing.lg))
        .rounded(px(tokens.radii.xl))
        .bg(to_gpui_hsla(c.surfaces.main))
        .border_1()
        .border_color(to_gpui_hsla(card_border))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(header)
                .child(provider_meta)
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
                .pt(px(12.0))
                .mt(px(12.0))
                .border_t_1()
                .border_color(to_gpui_hsla(c.borders.line))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(tokens.typography.micro))
                        .text_color(to_gpui_hsla(c.text.t3))
                        .child(card.activity_summary.clone()),
                )
                .child(actions),
        )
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
        .gap(px(tokens.spacing.xs));

    for node in &state.handoff_nodes {
        let role = node.role;
        let is_selected = peek_open && state.selected_peek_role == Some(role);
        let node_bg = if is_selected {
            c.surfaces.sel
        } else {
            orbyn_native_theme::RgbaColor::from_hex_alpha(0x00_00_00, 0.0)
        };

        rail = rail.child(
            div()
                .id(SharedString::from(format!("collab-node-{}", role.id())))
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(10.0))
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(tokens.radii.md))
                .bg(to_gpui_hsla(node_bg))
                .hover(|s| s.bg(to_gpui_hsla(c.surfaces.hover)))
                .cursor_pointer()
                .on_click(cx.listener(move |view, _event, _window, cx| {
                    cx.stop_propagation();
                    view.dispatch_action(CrewHubAction::PeekBot(role));
                    cx.notify();
                }))
                .child(
                    div()
                        .size(px(8.0))
                        .flex_shrink_0()
                        .rounded_full()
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
                                .font_weight(if is_selected {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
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
                    .gap(px(2.0))
                    .px(px(6.0))
                    .child(
                        svg()
                            .path("icons/chevron-right.svg")
                            .size(px(12.0))
                            .text_color(to_gpui_hsla(c.text.t4)),
                    )
                    .child(
                        div()
                            .text_size(px(tokens.typography.micro))
                            .text_color(to_gpui_hsla(c.text.t4))
                            .child(edge_label),
                    ),
            );
        }
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .p(px(tokens.spacing.lg))
        .rounded(px(tokens.radii.xl))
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
                        .gap(px(10.0))
                        .child(
                            div()
                                .text_size(px(tokens.typography.body))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(to_gpui_hsla(c.text.t1))
                                .child("Living Team Collaboration Strip"),
                        )
                        .child(StatusPill::new(StatusTone::Done).label(format!(
                            "SessionPlan Rev {plan_revision} · {}%",
                            progress.percent
                        ))),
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
