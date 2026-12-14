//! Workspaces & Guardrails calm hairline section renderer for `SettingsView`.

use gpui::{
    Context, FocusHandle, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, SharedString, StatefulInteractiveElement, Styled, div, px,
};
use orbyn_native_theme::RgbaColor;
use orbyn_native_ui::{
    ButtonSize, ButtonVariant, OrbynButton, OrbynThemeContext, SegmentOption, SegmentedControl,
    StatusPill, StatusTone, ToggleSwitch, to_gpui_hsla,
};

use super::settings::{AUTO_CLEANUP_OPTIONS, ApprovalMode, SettingsView};
use super::settings_sections::{section_container, setting_row};
use super::svg_icon;

/// Renders the Workspaces section (Guardrails + Saved Workspaces) with whisper hairlines.
pub(crate) fn render_workspaces_section(
    view: &SettingsView,
    focus: &FocusHandle,
    theme: &OrbynThemeContext,
    cx: &mut Context<SettingsView>,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(28.0))
        .child(render_guardrails_section(view, theme, cx))
        .child(render_saved_workspaces_section(view, focus, theme, cx))
}

/// Renders the calm hairline Worktrees & Guardrails controls (shared with default overview).
pub(crate) fn render_guardrails_section(
    view: &SettingsView,
    theme: &OrbynThemeContext,
    cx: &mut Context<SettingsView>,
) -> impl IntoElement {
    let guardrails = view.guardrails();

    let entity_iso = cx.entity().clone();
    let isolated_toggle = ToggleSwitch::new(
        "settings-isolated-worktrees-toggle",
        guardrails.isolated_worktrees,
    )
    .on_change(move |_, _event, _window, cx| {
        entity_iso.update(cx, |view, cx| {
            view.toggle_isolated_worktrees();
            cx.notify();
        });
    });

    let entity_clean_sw = cx.entity().clone();
    let cleanup_toggle =
        ToggleSwitch::new("settings-auto-cleanup-toggle", view.auto_cleanup_enabled()).on_change(
            move |_, _event, _window, cx| {
                entity_clean_sw.update(cx, |view, cx| {
                    view.toggle_auto_cleanup();
                    cx.notify();
                });
            },
        );

    let entity_days = cx.entity().clone();
    let cleanup_days = SegmentedControl::new(
        "settings-cleanup-days",
        AUTO_CLEANUP_OPTIONS
            .iter()
            .map(|d| SegmentOption::new(format!("{d}d"), format!("{d}d")))
            .collect(),
        format!("{}d", guardrails.auto_cleanup_days),
    )
    .pill(true)
    .on_select(move |id, _window, cx| {
        if let Some(days) = id.as_ref().strip_suffix('d').and_then(|s| s.parse().ok()) {
            entity_days.update(cx, |view, cx| {
                view.set_auto_cleanup_days(days);
                cx.notify();
            });
        }
    });

    let mut cleanup_controls = div().flex().items_center().gap(px(10.0));
    if view.auto_cleanup_enabled() {
        cleanup_controls = cleanup_controls.child(cleanup_days);
    }
    cleanup_controls = cleanup_controls.child(cleanup_toggle);

    let entity_approval = cx.entity().clone();
    let approval_control = SegmentedControl::new(
        "settings-approval-mode",
        ApprovalMode::ALL
            .iter()
            .map(|m| SegmentOption::new(m.id(), m.label()))
            .collect(),
        guardrails.approval_mode.id(),
    )
    .pill(true)
    .on_select(move |id, _window, cx| {
        let mode = if id.as_ref() == ApprovalMode::Auto.id() {
            ApprovalMode::Auto
        } else {
            ApprovalMode::Supervised
        };
        entity_approval.update(cx, |view, cx| {
            view.set_approval_mode(mode);
            cx.notify();
        });
    });

    let cleanup_label = if view.auto_cleanup_enabled() {
        format!("Auto-cleanup ({}d)", guardrails.auto_cleanup_days)
    } else {
        "Auto-cleanup".to_owned()
    };

    section_container(
        "Workspaces",
        "Git worktree isolation, cleanup cadence, and tool approval guardrails.",
        theme,
    )
    .child(setting_row(
        "Isolated worktrees",
        Some("Run agent tasks in sibling git worktrees by default"),
        theme,
        isolated_toggle,
    ))
    .child(setting_row(
        &cleanup_label,
        Some("Prune merged task worktrees after inactivity"),
        theme,
        cleanup_controls,
    ))
    .child(setting_row(
        "Approval mode",
        Some("Supervised pauses before shell or file mutations"),
        theme,
        approval_control,
    ))
}

fn render_saved_workspaces_section(
    view: &SettingsView,
    focus: &FocusHandle,
    theme: &OrbynThemeContext,
    cx: &mut Context<SettingsView>,
) -> impl IntoElement {
    let c = theme.tokens.colors;
    let hover_bg = to_gpui_hsla(c.surfaces.hover);
    let mut section = section_container(
        "Saved Workspaces",
        "Switch active repository roots or register a new local checkout.",
        theme,
    );

    for ws in view.saved_workspaces() {
        let ws_id = ws.id.clone();
        let ws_id_remove = ws.id.clone();
        let entity_rm = cx.entity().clone();
        let active_pill = ws
            .active
            .then(|| StatusPill::new(StatusTone::Done).label("Active"));
        let row_id = SharedString::from(format!("settings-ws-row-{}", ws.id));

        section = section.child(
            div()
                .id(row_id)
                .py(px(10.0))
                .px(px(6.0))
                .border_b_1()
                .border_color(to_gpui_hsla(c.borders.line))
                .bg(to_gpui_hsla(if ws.active {
                    c.surfaces.sel
                } else {
                    RgbaColor::from_hex_alpha(0x00_00_00, 0.0)
                }))
                .hover(move |s| s.bg(hover_bg))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .cursor_pointer()
                .on_click(cx.listener(move |view, _event, _window, cx| {
                    view.activate_workspace(&ws_id);
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(svg_icon(
                            if ws.active { "folder-open" } else { "folder" },
                            15.0,
                            if ws.active { c.text.t1 } else { c.text.t3 },
                        ))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(1.0))
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(to_gpui_hsla(c.text.t1))
                                        .child(ws.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(to_gpui_hsla(c.text.t3))
                                        .child(ws.path.clone()),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .children(active_pill)
                        .child(
                            OrbynButton::new(
                                SharedString::from(format!("settings-ws-rm-{}", ws.id)),
                                "Remove",
                            )
                            .variant(ButtonVariant::Ghost)
                            .size(ButtonSize::Sm)
                            .on_click(move |_event, _window, cx| {
                                cx.stop_propagation();
                                entity_rm.update(cx, |view, cx| {
                                    view.remove_workspace(&ws_id_remove);
                                    cx.notify();
                                });
                            }),
                        ),
                ),
        );
    }

    let entity_add = cx.entity().clone();
    let add_bar = div()
        .pt(px(12.0))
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
            OrbynButton::new("settings-workspace-add-btn", "Add workspace")
                .variant(ButtonVariant::Primary)
                .size(ButtonSize::Md)
                .on_click(move |_event, _window, cx| {
                    entity_add.update(cx, |view, cx| {
                        let typed = view.workspace_input().trim().to_owned();
                        if view.add_workspace(typed) {
                            view.set_workspace_input("");
                            cx.notify();
                        }
                    });
                }),
        );

    section.child(add_bar)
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
        .h(px(32.0))
        .px(px(11.0))
        .rounded(px(theme.tokens.radii.md))
        .bg(to_gpui_hsla(c.surfaces.bg))
        .border_1()
        .border_color(to_gpui_hsla(c.borders.line2))
        .flex()
        .items_center()
        .text_size(px(13.0))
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
