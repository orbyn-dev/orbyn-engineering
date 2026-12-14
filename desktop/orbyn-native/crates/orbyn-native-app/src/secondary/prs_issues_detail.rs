//! Center detail canvas and right Checks & Labels rail renderers for `PrsIssuesView`.

use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use orbyn_native_ui::{
    ButtonSize, ButtonVariant, OrbynButton, OrbynThemeContext, SegmentOption, SegmentedControl,
    StatusPill, to_gpui_hsla,
};

use super::prs_issues::PrsIssuesView;
use super::prs_issues_model::{ItemKind, PrDetailTab, PrIssueItem};
use super::{meta_badge, svg_icon, text_line};

/// Renders the center detail canvas with header, Summary/Changes segmented toggle, and actions.
pub(crate) fn render_detail(
    view: &PrsIssuesView,
    item: Option<&PrIssueItem>,
    theme: &OrbynThemeContext,
    cx: &mut Context<PrsIssuesView>,
) -> impl IntoElement + use<> {
    let c = theme.tokens.colors;
    let Some(item) = item else {
        return div()
            .id("prs-detail-empty")
            .flex_1()
            .min_w_0()
            .h_full()
            .px(px(28.0))
            .py(px(24.0))
            .child(text_line(
                "No pull requests or issues match the current filter.",
                13.0,
                c.text.t3,
            ));
    };

    let open_id = item.id.clone();
    let merge_id = item.id.clone();
    let changes_label = match item.diff_stats() {
        Some((add, del)) => format!("Changes +{add} -{del}"),
        None => "Changes".to_owned(),
    };

    let entity_tab = cx.entity().clone();
    let detail_tabs = SegmentedControl::new(
        "prs-detail-tabs",
        vec![
            SegmentOption::new("summary", "Summary"),
            SegmentOption::new("changes", changes_label),
        ],
        view.detail_tab().id(),
    )
    .pill(true)
    .on_select(move |id, _window, cx| {
        let tab = if id.as_ref() == "changes" {
            PrDetailTab::Changes
        } else {
            PrDetailTab::Summary
        };
        entity_tab.update(cx, |view, cx| {
            view.set_detail_tab(tab);
            cx.notify();
        });
    });

    let entity_review = cx.entity().clone();
    let entity_merge = cx.entity().clone();
    let action_label = if item.kind == ItemKind::PullRequest {
        "Approve"
    } else {
        "Close"
    };

    let mut actions = div().flex().items_center().gap(px(8.0)).child(
        OrbynButton::new("prs-issues-open-thread-btn", "Review")
            .variant(ButtonVariant::Secondary)
            .size(ButtonSize::Sm)
            .on_click(move |_event, _window, cx| {
                entity_review.update(cx, |view, _| {
                    view.trigger_open_thread(&open_id);
                });
            }),
    );
    if item.status.is_open() {
        actions = actions.child(
            OrbynButton::new("prs-issues-approve-btn", action_label)
                .variant(ButtonVariant::Primary)
                .size(ButtonSize::Sm)
                .on_click(move |_event, _window, cx| {
                    entity_merge.update(cx, |view, cx| {
                        if view.approve_or_merge_item(&merge_id) {
                            cx.notify();
                        }
                    });
                }),
        );
    }

    let body: gpui::AnyElement = match view.detail_tab() {
        PrDetailTab::Summary => {
            let mut meta = div().flex().items_center().gap(px(10.0)).child(text_line(
                item.repo.clone(),
                12.0,
                c.text.t3,
            ));
            if let Some(branch) = &item.branch {
                meta = meta.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .child(svg_icon("git-branch", 12.0, c.text.t3))
                        .child(text_line(branch.clone(), 12.0, c.text.t2)),
                );
            }
            div()
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(meta)
                .child(
                    div()
                        .text_size(px(13.5))
                        .text_color(to_gpui_hsla(c.text.t1))
                        .child(item.summary.clone()),
                )
                .child(text_line(
                    format!("Opened by {} · Updated {}", item.author, item.updated_ago),
                    12.0,
                    c.text.t3,
                ))
                .into_any_element()
        }
        PrDetailTab::Changes => {
            let files = item.changed_files();
            if files.is_empty() {
                text_line("No file diffs attached to this issue.", 13.0, c.text.t3)
                    .into_any_element()
            } else {
                let mut list = div().flex().flex_col();
                for (path, add, del) in files {
                    list = list.child(
                        div()
                            .py(px(9.0))
                            .border_b_1()
                            .border_color(to_gpui_hsla(c.borders.line))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(svg_icon("file-code", 14.0, c.text.t3))
                                    .child(text_line(path, 12.5, c.text.t1)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(text_line(format!("+{add}"), 12.0, c.semantic.green))
                                    .child(text_line(format!("-{del}"), 12.0, c.semantic.red)),
                            ),
                    );
                }
                list.into_any_element()
            }
        }
    };

    div()
        .id("prs-detail-scroll")
        .flex_1()
        .h_full()
        .min_w_0()
        .overflow_y_scroll()
        .px(px(28.0))
        .py(px(24.0))
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(svg_icon(item.kind.icon_name(), 16.0, c.text.t2))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(17.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_gpui_hsla(c.text.t1))
                        .child(format!("#{} {}", item.number, item.title)),
                )
                .child(
                    div().flex_shrink_0().child(
                        StatusPill::new(item.status.status_tone()).label(item.status.label()),
                    ),
                ),
        )
        .child(
            div()
                .pb(px(14.0))
                .border_b_1()
                .border_color(to_gpui_hsla(c.borders.line))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(detail_tabs)
                .child(actions),
        )
        .child(body)
}

/// Renders the right CI Checks & Labels rail with whisper left hairline.
pub(crate) fn render_checks_rail(
    item: Option<&PrIssueItem>,
    theme: &OrbynThemeContext,
) -> impl IntoElement + use<> {
    let c = theme.tokens.colors;
    let mut rail = div()
        .w(px(236.0))
        .h_full()
        .flex_shrink_0()
        .bg(to_gpui_hsla(c.surfaces.bg))
        .border_l_1()
        .border_color(to_gpui_hsla(c.borders.line))
        .px(px(16.0))
        .py(px(20.0))
        .flex()
        .flex_col()
        .gap(px(20.0));

    let Some(item) = item else {
        return rail;
    };

    let mut checks_col = div().flex().flex_col().gap(px(6.0)).child(
        div()
            .pb(px(6.0))
            .border_b_1()
            .border_color(to_gpui_hsla(c.borders.line))
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(to_gpui_hsla(c.text.t3))
            .child("Checks"),
    );

    let checks = item.ci_checks();
    if checks.is_empty() {
        checks_col = checks_col.child(text_line("No CI checks for this issue.", 12.0, c.text.t3));
    } else {
        for (name, st) in checks {
            let (fg, _, _) = st.colors(theme);
            checks_col = checks_col.child(
                div()
                    .w_full()
                    .min_w_0()
                    .py(px(5.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .child(svg_icon(st.icon_name(), 13.0, fg))
                            .child(
                                text_line(name, 12.0, c.text.t1)
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis(),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(StatusPill::new(st.status_tone()).label(st.label())),
                    ),
            );
        }
    }

    let mut labels_wrap = div().flex().flex_wrap().gap(px(6.0));
    for label in item.labels() {
        labels_wrap = labels_wrap.child(meta_badge(label, theme));
    }

    rail = rail.child(checks_col).child(
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .pb(px(6.0))
                    .border_b_1()
                    .border_color(to_gpui_hsla(c.borders.line))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(to_gpui_hsla(c.text.t3))
                    .child("Labels"),
            )
            .child(labels_wrap),
    );
    rail
}
