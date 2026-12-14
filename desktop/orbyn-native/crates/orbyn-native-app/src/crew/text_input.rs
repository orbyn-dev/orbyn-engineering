//! Shared focusable inline text-input helpers for Crew Team Setup and Bot Peek.

use gpui::{
    Context, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, SharedString, Styled, Window, div, px,
};
use orbyn_native_theme::ThemeTokens;
use orbyn_native_ui::to_gpui_hsla;

use crate::crew::LivingCrewWorkspace;

/// Result of processing a [`KeyDownEvent`] inside an inline Crew text draft box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextInputKeyOutcome {
    Submit,
    Changed,
    Escaped,
    Ignored,
}

/// Applies typing, Backspace, Enter, and Escape keystrokes to `draft`, stopping event
/// propagation when handled so shell-level shortcuts do not fire while typing.
pub(crate) fn handle_draft_key(
    draft: &mut String,
    ev: &KeyDownEvent,
    cx: &mut Context<LivingCrewWorkspace>,
) -> TextInputKeyOutcome {
    let key = ev.keystroke.key.as_str();
    let mods = &ev.keystroke.modifiers;

    match key {
        "enter" => {
            cx.stop_propagation();
            TextInputKeyOutcome::Submit
        }
        "backspace" => {
            draft.pop();
            cx.stop_propagation();
            cx.notify();
            TextInputKeyOutcome::Changed
        }
        "escape" => {
            draft.clear();
            cx.stop_propagation();
            cx.notify();
            TextInputKeyOutcome::Escaped
        }
        _ => {
            if mods.platform || mods.control || mods.alt {
                return TextInputKeyOutcome::Ignored;
            }
            if let Some(ch) = &ev.keystroke.key_char {
                if !ch.is_empty() && !ch.chars().any(char::is_control) {
                    draft.push_str(ch);
                    cx.stop_propagation();
                    cx.notify();
                    return TextInputKeyOutcome::Changed;
                }
            } else if key == "space" {
                draft.push(' ');
                cx.stop_propagation();
                cx.notify();
                return TextInputKeyOutcome::Changed;
            }
            TextInputKeyOutcome::Ignored
        }
    }
}

/// Renders a focusable single-line inline text box backed by `draft` and `focus_handle`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_draft_input(
    id: SharedString,
    draft: &str,
    placeholder: String,
    trailing_badge: Option<String>,
    focus_handle: Option<&FocusHandle>,
    focused: bool,
    tokens: &ThemeTokens,
    on_mouse_down: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
    on_key_down: impl Fn(&KeyDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let c = tokens.colors;
    let empty = draft.is_empty();
    let display = if empty {
        if focused {
            format!("| {placeholder}")
        } else {
            placeholder
        }
    } else if focused {
        format!("{draft}|")
    } else {
        draft.to_owned()
    };

    let border_color = if focused {
        c.semantic.accent_border
    } else {
        c.borders.line2
    };

    let mut box_el = div()
        .id(id)
        .min_w_0()
        .flex_1()
        .px(px(10.0))
        .py(px(6.0))
        .rounded(px(tokens.radii.md))
        .bg(to_gpui_hsla(c.surfaces.bg))
        .border_1()
        .border_color(to_gpui_hsla(border_color))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(tokens.spacing.sm))
        .cursor_pointer()
        .tab_index(0);

    if let Some(handle) = focus_handle {
        box_el = box_el.track_focus(handle);
    }

    box_el = box_el
        .on_mouse_down(MouseButton::Left, on_mouse_down)
        .on_key_down(on_key_down)
        .child(
            div()
                .min_w_0()
                .flex_1()
                .text_size(px(tokens.typography.caption))
                .text_color(to_gpui_hsla(if empty { c.text.t3 } else { c.text.t1 }))
                .child(display),
        );

    if let Some(badge) = trailing_badge {
        box_el = box_el.child(
            div()
                .text_size(px(tokens.typography.micro))
                .text_color(to_gpui_hsla(c.text.t4))
                .child(badge),
        );
    }

    box_el
}
