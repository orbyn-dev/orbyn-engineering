//! Sub-sections and reusable pill/chip controls for the Crew Team Setup panel.

use gpui::{
    ClickEvent, Context, FocusHandle, FontWeight, InteractiveElement, IntoElement, KeyDownEvent,
    MouseDownEvent, ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, div,
    px, svg,
};
use orbyn_native_theme::ThemeTokens;
use orbyn_native_ui::{ButtonSize, ButtonVariant, OrbynButton, to_gpui_hsla};

use crate::crew::LivingCrewWorkspace;
use crate::crew::team_setup::{ProviderKind, TeamSetupState};
use crate::crew::text_input::{TextInputKeyOutcome, handle_draft_key, render_draft_input};

pub(crate) fn render_checks_section(
    state: &TeamSetupState,
    check_draft: &str,
    check_focus: Option<&FocusHandle>,
    check_focused: bool,
    tokens: &ThemeTokens,
    cx: &mut Context<LivingCrewWorkspace>,
) -> impl IntoElement + use<> {
    let c = tokens.colors;
    let mut checks_tags = div().flex().flex_wrap().items_center().gap(px(6.0));
    for (idx, check) in state.checks_before_closing.iter().enumerate() {
        let check_owned = check.clone();
        checks_tags = checks_tags.child(
            div()
                .id(SharedString::from(format!("setup-check-{idx}")))
                .flex()
                .items_center()
                .gap(px(6.0))
                .px(px(10.0))
                .py(px(4.0))
                .rounded_full()
                .bg(to_gpui_hsla(c.surfaces.raise))
                .hover(|s| s.bg(to_gpui_hsla(c.surfaces.hover)))
                .text_size(px(tokens.typography.micro))
                .text_color(to_gpui_hsla(c.text.t2))
                .cursor_pointer()
                .on_click(cx.listener(move |view, _e, _w, cx| {
                    cx.stop_propagation();
                    view.team_setup.remove_check(&check_owned);
                    cx.notify();
                }))
                .child(check.clone())
                .child(
                    svg()
                        .path("icons/x.svg")
                        .size(px(10.0))
                        .text_color(to_gpui_hsla(c.text.t4)),
                ),
        );
    }

    let add_check_row = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(render_draft_input(
            SharedString::from("setup-add-check-input"),
            check_draft,
            "Add closing check command…".to_owned(),
            None,
            check_focus,
            check_focused,
            tokens,
            cx.listener(|view, _e: &MouseDownEvent, window, cx| {
                let handle = view.ensure_check_focus(cx);
                window.focus(&handle, cx);
                cx.stop_propagation();
                cx.notify();
            }),
            cx.listener(|view, ev: &KeyDownEvent, _window, cx| {
                let outcome = handle_draft_key(&mut view.check_draft, ev, cx);
                if outcome == TextInputKeyOutcome::Submit {
                    submit_check_draft(view);
                    cx.notify();
                }
            }),
        ))
        .child(action_btn(
            SharedString::from("setup-add-check-btn"),
            "+ Add check",
            cx.listener(|view, _e, _w, cx| {
                cx.stop_propagation();
                submit_check_draft(view);
                cx.notify();
            }),
        ));

    div()
        .flex_1()
        .min_w(px(280.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(tokens.typography.micro))
                .font_weight(FontWeight::MEDIUM)
                .text_color(to_gpui_hsla(c.text.t3))
                .child("Checks before closing"),
        )
        .child(checks_tags)
        .child(add_check_row)
}

fn submit_check_draft(view: &mut LivingCrewWorkspace) {
    let draft = view.check_draft.clone();
    if view.team_setup.add_check(&draft) || draft.trim().is_empty() {
        view.check_draft.clear();
    }
}

pub(crate) fn render_parallel_stepper(
    value: u8,
    tokens: &ThemeTokens,
    cx: &mut Context<LivingCrewWorkspace>,
) -> impl IntoElement + use<> {
    let c = tokens.colors;
    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(tokens.typography.caption))
                .text_color(to_gpui_hsla(c.text.t3))
                .child("Max parallel bots"),
        )
        .child(accent_pill(
            SharedString::from("setup-parallel-dec"),
            "-".to_owned(),
            None,
            false,
            tokens,
            cx.listener(|view, _e, _w, cx| {
                cx.stop_propagation();
                view.team_setup.decrement_parallel();
                cx.notify();
            }),
        ))
        .child(
            div()
                .px(px(6.0))
                .text_size(px(tokens.typography.meta))
                .font_weight(FontWeight::MEDIUM)
                .text_color(to_gpui_hsla(c.text.t1))
                .child(value.to_string()),
        )
        .child(accent_pill(
            SharedString::from("setup-parallel-inc"),
            "+".to_owned(),
            None,
            false,
            tokens,
            cx.listener(|view, _e, _w, cx| {
                cx.stop_propagation();
                view.team_setup.increment_parallel();
                cx.notify();
            }),
        ))
}

pub(crate) fn action_btn(
    id: SharedString,
    label: &'static str,
    handler: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    OrbynButton::new(id, label)
        .variant(ButtonVariant::Secondary)
        .size(ButtonSize::Sm)
        .on_click(handler)
}

pub(crate) fn accent_pill(
    id: SharedString,
    label: String,
    provider: Option<ProviderKind>,
    active: bool,
    tokens: &ThemeTokens,
    handler: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let c = tokens.colors;
    let (bg, fg) = if active {
        (c.semantic.accent_bg, c.semantic.accent)
    } else {
        (c.surfaces.raise, c.text.t2)
    };
    let mut el = div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.0))
        .px(px(10.0))
        .py(px(5.0))
        .rounded_full()
        .bg(to_gpui_hsla(bg))
        .hover(|s| {
            s.bg(to_gpui_hsla(if active {
                c.semantic.accent_bg
            } else {
                c.surfaces.hover
            }))
        })
        .text_size(px(tokens.typography.caption))
        .font_weight(if active {
            FontWeight::MEDIUM
        } else {
            FontWeight::NORMAL
        })
        .text_color(to_gpui_hsla(fg))
        .cursor_pointer()
        .on_click(handler);
    if let Some(kind) = provider {
        el = el.child(
            svg()
                .path(kind.svg_path())
                .size(px(13.0))
                .flex_shrink_0()
                .text_color(to_gpui_hsla(fg)),
        );
    }
    el.child(label)
}

pub(crate) fn provider_toggle_chip(
    id: SharedString,
    provider: ProviderKind,
    enabled: bool,
    tokens: &ThemeTokens,
    handler: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let c = tokens.colors;
    let (fg, bg) = if enabled {
        (c.semantic.green, c.semantic.green_bg)
    } else {
        (c.text.t3, c.surfaces.raise)
    };

    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.0))
        .px(px(10.0))
        .py(px(5.0))
        .rounded_full()
        .bg(to_gpui_hsla(bg))
        .text_size(px(tokens.typography.caption))
        .font_weight(if enabled {
            FontWeight::MEDIUM
        } else {
            FontWeight::NORMAL
        })
        .text_color(to_gpui_hsla(fg))
        .cursor_pointer()
        .on_click(handler)
        .child(
            svg()
                .path(provider.svg_path())
                .size(px(13.0))
                .flex_shrink_0()
                .text_color(to_gpui_hsla(fg)),
        )
        .child(provider.label())
}
