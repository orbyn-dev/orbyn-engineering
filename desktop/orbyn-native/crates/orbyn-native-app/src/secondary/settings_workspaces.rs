//! Workspaces & Guardrails section renderer for `SettingsView`.

use gpui::{
    Context, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, SharedString, StatefulInteractiveElement, Styled, div, px,
};
use orbyn_native_ui::{OrbynThemeContext, to_gpui_hsla};

use super::settings::{AUTO_CLEANUP_OPTIONS, ApprovalMode, SettingsView};
use super::settings_sections::{chip_button, section_card, selection_row_style, setting_row};
use super::status_pill;

/// Renders the Workspaces section (Worktrees & Guardrails + Saved workspace list).
pub(crate) fn render_workspaces_section(
    view: &SettingsView,
    focus: &FocusHandle,
    theme: &OrbynThemeContext,
    cx: &mut Context<SettingsView>,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(render_guardrails_card(view, theme, cx))
        .child(render_saved_workspaces_card(view, focus, theme, cx))
}

fn render_guardrails_card(
    view: &SettingsView,
    theme: &OrbynThemeContext,
    cx: &mut Context<SettingsView>,
) -> impl IntoElement {
    let c = theme.tokens.colors;
    let guardrails = view.guardrails();

    let mut approval_row = div().flex().items_center().gap(px(6.0));
    for mode in ApprovalMode::ALL {
        let active = guardrails.approval_mode == mode;
        let id = SharedString::from(format!("settings-approval-{}", mode.id()));
        approval_row = approval_row.child(chip_button(id, mode.label(), active, theme).on_click(
            cx.listener(move |view, _event, _window, cx| {
                view.set_approval_mode(mode);
                cx.notify();
            }),
        ));
    }

    let mut cleanup_row = div().flex().items_center().gap(px(6.0));
    for days in AUTO_CLEANUP_OPTIONS {
        let active = guardrails.auto_cleanup_days == days;
        let id = SharedString::from(format!("settings-cleanup-{days}d"));
        cleanup_row =
            cleanup_row.child(chip_button(id, format!("{days}d"), active, theme).on_click(
                cx.listener(move |view, _event, _window, cx| {
                    view.set_auto_cleanup_days(days);
                    cx.notify();
                }),
            ));
    }

    let isolated = guardrails.isolated_worktrees;
    let (bg, bd, fg) = if isolated {
        (
            c.semantic.green_bg,
            c.semantic.green_border,
            c.semantic.green,
        )
    } else {
        (c.surfaces.raise, c.borders.line, c.text.t3)
    };
    let isolated_toggle = div()
        .id("settings-isolated-worktrees-toggle")
        .px(px(10.0))
        .py(px(4.0))
        .rounded(px(theme.tokens.radii.sm))
        .bg(to_gpui_hsla(bg))
        .border_1()
        .border_color(to_gpui_hsla(bd))
        .text_size(px(theme.tokens.typography.meta))
        .text_color(to_gpui_hsla(fg))
        .cursor_pointer()
        .on_click(cx.listener(|view, _event, _window, cx| {
            view.toggle_isolated_worktrees();
            cx.notify();
        }))
        .child(if isolated { "Enabled" } else { "Disabled" });

    section_card("Worktrees & Guardrails", theme)
        .child(setting_row("Isolated worktrees", theme, isolated_toggle))
        .child(setting_row("Auto-cleanup", theme, cleanup_row))
        .child(setting_row("Approval mode", theme, approval_row))
}

fn render_saved_workspaces_card(
    view: &SettingsView,
    focus: &FocusHandle,
    theme: &OrbynThemeContext,
    cx: &mut Context<SettingsView>,
) -> impl IntoElement {
    let c = theme.tokens.colors;
    let mut ws_card = section_card("Saved Workspaces", theme);

    for ws in view.saved_workspaces() {
        let ws_id = ws.id.clone();
        let ws_id_remove = ws.id.clone();
        let active_pill = ws.active.then(|| {
            status_pill(
                "Active",
                c.semantic.green,
                c.semantic.green_bg,
                c.semantic.green_border,
                theme,
            )
        });
        let row_id = SharedString::from(format!("settings-ws-row-{}", ws.id));
        ws_card = ws_card.child(
            selection_row_style(row_id, ws.active, theme)
                .cursor_pointer()
                .on_click(cx.listener(move |view, _event, _window, cx| {
                    view.activate_workspace(&ws_id);
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(theme.tokens.typography.meta))
                                .text_color(to_gpui_hsla(c.text.t1))
                                .child(ws.name.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(theme.tokens.typography.caption))
                                .text_color(to_gpui_hsla(c.text.t3))
                                .child(ws.path.clone()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .children(active_pill)
                        .child(
                            div()
                                .id(SharedString::from(format!("settings-ws-rm-{}", ws.id)))
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(theme.tokens.radii.sm))
                                .bg(to_gpui_hsla(c.surfaces.main))
                                .border_1()
                                .border_color(to_gpui_hsla(c.borders.line))
                                .text_size(px(theme.tokens.typography.caption))
                                .text_color(to_gpui_hsla(c.text.t3))
                                .cursor_pointer()
                                .on_click(cx.listener(move |view, _event, _window, cx| {
                                    cx.stop_propagation();
                                    view.remove_workspace(&ws_id_remove);
                                    cx.notify();
                                }))
                                .child("Remove"),
                        ),
                ),
        );
    }

    let add_bar = div()
        .pt(px(4.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(workspace_input_box(
            "settings-workspace-input",
            focus,
            view.workspace_input(),
            "Type workspace path and press Enter...",
            false,
            theme,
            cx,
        ))
        .child(
            div()
                .id("settings-workspace-add-btn")
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(theme.tokens.radii.sm))
                .bg(to_gpui_hsla(c.button.btn))
                .text_size(px(theme.tokens.typography.meta))
                .text_color(to_gpui_hsla(c.button.btnt))
                .cursor_pointer()
                .on_click(cx.listener(|view, _event, _window, cx| {
                    let typed = view.workspace_input().trim().to_owned();
                    if view.add_workspace(typed) {
                        view.set_workspace_input("");
                        cx.notify();
                    }
                }))
                .child("Add workspace"),
        );

    ws_card.child(add_bar)
}

/// Shared keyboard-focusable workspace path input box used in Onboarding and Settings.
pub(crate) fn workspace_input_box(
    id: &'static str,
    focus: &FocusHandle,
    value: &str,
    placeholder: &'static str,
    for_onboarding: bool,
    theme: &OrbynThemeContext,
    cx: &mut Context<SettingsView>,
) -> impl IntoElement {
    let c = theme.tokens.colors;
    let empty = value.is_empty();
    let focus_click = focus.clone();

    div()
        .id(id)
        .flex_1()
        .px(px(10.0))
        .py(px(6.0))
        .rounded(px(theme.tokens.radii.sm))
        .bg(to_gpui_hsla(c.surfaces.bg))
        .border_1()
        .border_color(to_gpui_hsla(c.borders.line2))
        .text_size(px(theme.tokens.typography.meta))
        .text_color(to_gpui_hsla(if empty { c.text.t4 } else { c.text.t1 }))
        .track_focus(focus)
        .tab_index(0)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |_view, _event: &MouseDownEvent, window, cx| {
                window.focus(&focus_click, cx);
            }),
        )
        .on_key_down(cx.listener(move |view, ev: &KeyDownEvent, _window, cx| {
            let mods = &ev.keystroke.modifiers;
            let has_mods = mods.platform || mods.control || mods.alt;
            if view.handle_workspace_input_key(
                ev.keystroke.key.as_str(),
                ev.keystroke.key_char.as_deref(),
                has_mods,
                for_onboarding,
            ) {
                cx.notify();
            }
        }))
        .child(if empty {
            placeholder.to_owned()
        } else {
            value.to_owned()
        })
}
