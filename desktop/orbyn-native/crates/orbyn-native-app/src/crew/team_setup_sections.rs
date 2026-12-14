//! Sub-sections and reusable pill/chip controls for the Crew Team Setup panel.

use gpui::{
    ClickEvent, Context, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent,
    MouseDownEvent, ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, div,
    px,
};
use orbyn_native_theme::ThemeTokens;
use orbyn_native_ui::{ProviderLogo, to_gpui_hsla};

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
                    cx.stop_propagation();
                    view.team_setup.remove_check(&check_owned);
                    cx.notify();
                }))
                .child(check.clone())
                .child(div().text_color(to_gpui_hsla(c.text.t4)).child("×")),
        );
    }

    let add_check_row = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(6.0))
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
            tokens,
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
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(tokens.typography.micro))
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
    tokens: &ThemeTokens,
    handler: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let c = tokens.colors;
    div()
        .id(id)
        .px(px(9.0))
        .py(px(4.0))
        .rounded(px(tokens.radii.sm))
        .bg(to_gpui_hsla(c.surfaces.raise))
        .border_1()
        .border_color(to_gpui_hsla(c.borders.line2))
        .text_size(px(tokens.typography.caption))
        .text_color(to_gpui_hsla(c.text.t1))
        .cursor_pointer()
        .on_click(handler)
        .child(label)
}

pub(crate) fn accent_pill(
    id: SharedString,
    label: String,
    logo: Option<orbyn_native_ui::ProviderKind>,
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
    let mut el = div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(5.0))
        .px(px(9.0))
        .py(px(4.0))
        .rounded(px(tokens.radii.sm))
        .bg(to_gpui_hsla(bg))
        .border_1()
        .border_color(to_gpui_hsla(border))
        .text_size(px(tokens.typography.caption))
        .text_color(to_gpui_hsla(fg))
        .cursor_pointer()
        .on_click(handler);
    if let Some(kind) = logo {
        el = el.child(ProviderLogo::new(kind).size(12.0));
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
    let (fg, bg, border) = if enabled {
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
        .gap(px(5.0))
        .px(px(8.0))
        .py(px(4.0))
        .rounded(px(tokens.radii.pill))
        .bg(to_gpui_hsla(bg))
        .border_1()
        .border_color(to_gpui_hsla(border))
        .text_size(px(tokens.typography.caption))
        .text_color(to_gpui_hsla(fg))
        .cursor_pointer()
        .on_click(handler)
        .child(ProviderLogo::new(provider.ui_provider()).size(12.0))
        .child(provider.label())
}

pub(crate) fn toggle_chip(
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
