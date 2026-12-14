//! Section renderers and shared UI helpers for Calm Settings (`SettingsView`).

use gpui::{
    BorrowAppContext, Context, Div, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    SharedString, Stateful, StatefulInteractiveElement, Styled, div, px,
};
use orbyn_native_theme::ThemeMode;
use orbyn_native_ui::{OrbynThemeContext, ProviderLogo, to_gpui_hsla};

use super::settings::{
    ProviderConnectionStatus, SettingsSection, SettingsView, default_shortcut_bindings,
    provider_kind_from_id,
};
use super::settings_workspaces::render_workspaces_section;
use super::tray_popover::ShortcutPlatform;
use super::{meta_badge, status_pill};

/// Renders the full Settings shell with header, section tabs, and scrollable body.
pub(crate) fn render_settings_page(
    view: &SettingsView,
    focus: &FocusHandle,
    theme: &OrbynThemeContext,
    cx: &mut Context<SettingsView>,
) -> Stateful<Div> {
    let c = theme.tokens.colors;
    let tabs = render_section_tabs(view, theme, cx);
    let body: gpui::AnyElement = match view.active_section() {
        SettingsSection::Appearance => {
            render_appearance_section(view, theme, cx).into_any_element()
        }
        SettingsSection::Providers => render_providers_section(view, theme, cx).into_any_element(),
        SettingsSection::Workspaces => {
            render_workspaces_section(view, focus, theme, cx).into_any_element()
        }
        SettingsSection::Shortcuts => render_shortcuts_section(view, theme, cx).into_any_element(),
    };

    div()
        .id("settings-root")
        .size_full()
        .p(px(16.0))
        .bg(to_gpui_hsla(c.surfaces.bg))
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .text_size(px(theme.tokens.typography.heading))
                        .text_color(to_gpui_hsla(c.text.t1))
                        .child("Settings"),
                )
                .child(tabs),
        )
        .child(
            div()
                .id("settings-scroll-body")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(body),
        )
}

/// Renders the top-level Settings section switcher (`Appearance`, `Providers`, `Workspaces`, `Shortcuts`).
pub(crate) fn render_section_tabs(
    view: &SettingsView,
    theme: &OrbynThemeContext,
    cx: &mut Context<SettingsView>,
) -> impl IntoElement + use<> {
    let mut tabs = div().flex().items_center().gap(px(6.0));
    for section in SettingsSection::ALL {
        let active = view.active_section() == section;
        let id = SharedString::from(format!("settings-section-{}", section.id()));
        tabs = tabs.child(
            chip_button(id, section.label(), active, theme)
                .px(px(11.0))
                .py(px(5.0))
                .on_click(cx.listener(move |view, _event, _window, cx| {
                    view.set_active_section(section);
                    cx.notify();
                })),
        );
    }
    tabs
}

/// Renders the Appearance section (Theme mode + Reduce motion toggle).
pub(crate) fn render_appearance_section(
    view: &SettingsView,
    theme: &OrbynThemeContext,
    cx: &mut Context<SettingsView>,
) -> impl IntoElement {
    let mut theme_row = div().flex().items_center().gap(px(6.0));
    for mode in ThemeMode::ALL {
        let active = view.theme() == mode;
        let id = SharedString::from(format!("settings-theme-{}", mode.id()));
        theme_row = theme_row.child(
            primary_chip_button(id, mode.label(), active, theme).on_click(cx.listener(
                move |view, _event, window, cx| {
                    view.set_theme(mode);
                    OrbynThemeContext::update_mode(cx, mode);
                    view.notify_theme_change(mode, window, cx);
                    cx.notify();
                },
            )),
        );
    }

    let motion_btn =
        motion_toggle_button("settings-reduce-motion-toggle", view.reduce_motion(), theme)
            .on_click(cx.listener(|view, _event, window, cx| {
                let enabled = view.toggle_reduce_motion();
                cx.update_global::<OrbynThemeContext, _>(|theme, _| {
                    theme.reduce_motion = enabled;
                });
                view.notify_reduce_motion_change(enabled, window, cx);
                cx.notify();
            }));

    section_card("Appearance", theme)
        .child(setting_row("Theme", theme, theme_row))
        .child(setting_row("Reduce motion", theme, motion_btn))
}

/// Renders the Providers section with vector logos, status pills, default badge, and actions.
pub(crate) fn render_providers_section(
    view: &SettingsView,
    theme: &OrbynThemeContext,
    cx: &mut Context<SettingsView>,
) -> impl IntoElement {
    let c = theme.tokens.colors;
    let default_id = view.default_provider_id();
    let mut card = section_card("Provider & Engine Accounts", theme);

    for provider in view.providers() {
        let kind = provider_kind_from_id(&provider.id);
        let (fg, bg, bd) = provider.status.colors(theme);
        let is_default = default_id == Some(provider.id.as_str());
        let id_action = provider.id.clone();
        let id_default = provider.id.clone();
        let connected = provider.status == ProviderConnectionStatus::Connected;

        let action_label = match provider.status {
            ProviderConnectionStatus::Connected => "Disconnect",
            ProviderConnectionStatus::NeedsSignIn => "Sign in",
            ProviderConnectionStatus::NotInstalled => "Connect",
        };
        let next_status = if connected {
            ProviderConnectionStatus::NeedsSignIn
        } else {
            ProviderConnectionStatus::Connected
        };

        let mut controls = div().flex().items_center().gap(px(6.0));
        if is_default {
            controls = controls.child(status_pill(
                "Default",
                c.semantic.accent,
                c.semantic.accent_bg,
                c.semantic.accent_border,
                theme,
            ));
        } else if connected {
            let def_id = SharedString::from(format!("provider-default-{}", provider.id));
            controls = controls.child(
                chip_button(def_id, "Set default", false, theme)
                    .px(px(8.0))
                    .py(px(3.0))
                    .text_size(px(theme.tokens.typography.caption))
                    .text_color(to_gpui_hsla(c.text.t2))
                    .on_click(cx.listener(move |view, _event, window, cx| {
                        if view.set_default_provider(&id_default) {
                            view.notify_provider_change(&id_default, window, cx);
                            cx.notify();
                        }
                    })),
            );
        }

        let act_id = SharedString::from(format!("provider-action-{}", provider.id));
        controls = controls
            .child(status_pill(provider.status.label(), fg, bg, bd, theme))
            .child(
                primary_chip_button(act_id, action_label, !connected, theme)
                    .px(px(9.0))
                    .py(px(3.0))
                    .text_size(px(theme.tokens.typography.caption))
                    .on_click(cx.listener(move |view, _event, window, cx| {
                        if view.set_provider_status(&id_action, next_status) {
                            view.notify_provider_change(&id_action, window, cx);
                            cx.notify();
                        }
                    })),
            );

        card = card.child(
            div()
                .py(px(7.0))
                .border_t_1()
                .border_color(to_gpui_hsla(c.borders.line))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(ProviderLogo::new(kind).size(18.0))
                        .child(
                            div()
                                .text_size(px(theme.tokens.typography.meta))
                                .text_color(to_gpui_hsla(c.text.t1))
                                .child(provider.name.clone()),
                        )
                        .child(meta_badge(&provider.detail, theme)),
                )
                .child(controls),
        );
    }

    card
}

/// Renders the Shortcuts section with platform switcher and click-to-test keybindings.
pub(crate) fn render_shortcuts_section(
    view: &SettingsView,
    theme: &OrbynThemeContext,
    cx: &mut Context<SettingsView>,
) -> impl IntoElement {
    let c = theme.tokens.colors;
    let platform = view.shortcut_platform();
    let is_macos = platform == ShortcutPlatform::MacOs;

    let switcher = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(
            primary_chip_button("settings-shortcut-macos", "macOS", is_macos, theme).on_click(
                cx.listener(|view, _event, _window, cx| {
                    view.set_shortcut_platform(ShortcutPlatform::MacOs);
                    cx.notify();
                }),
            ),
        )
        .child(
            primary_chip_button(
                "settings-shortcut-win-linux",
                "Windows / Linux",
                !is_macos,
                theme,
            )
            .on_click(cx.listener(|view, _event, _window, cx| {
                view.set_shortcut_platform(ShortcutPlatform::Windows);
                cx.notify();
            })),
        );

    let mut card = section_card("Keyboard Shortcuts", theme).child(setting_row(
        "Platform notation",
        theme,
        switcher,
    ));

    for binding in default_shortcut_bindings() {
        let tested = view.tested_shortcut() == Some(binding.id);
        let combo = platform.format_shortcut(binding.key);
        let id = binding.id;
        let (bg, bd) = if tested {
            (c.semantic.accent_bg, c.semantic.accent_border)
        } else {
            (c.surfaces.raise, c.borders.line)
        };

        card = card.child(
            div()
                .id(SharedString::from(format!("settings-shortcut-row-{id}")))
                .px(px(10.0))
                .py(px(7.0))
                .rounded(px(theme.tokens.radii.sm))
                .bg(to_gpui_hsla(bg))
                .border_1()
                .border_color(to_gpui_hsla(bd))
                .flex()
                .items_center()
                .justify_between()
                .cursor_pointer()
                .on_click(cx.listener(move |view, _event, _window, cx| {
                    view.test_shortcut(id);
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .child(
                            div()
                                .text_size(px(theme.tokens.typography.meta))
                                .text_color(to_gpui_hsla(c.text.t1))
                                .child(binding.label),
                        )
                        .child(
                            div()
                                .text_size(px(theme.tokens.typography.caption))
                                .text_color(to_gpui_hsla(c.text.t3))
                                .child(if tested {
                                    format!("Shortcut tested: {combo}")
                                } else {
                                    binding.description.to_owned()
                                }),
                        ),
                )
                .child(meta_badge(&combo, theme)),
        );
    }

    card
}

pub(crate) fn primary_chip_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    active: bool,
    theme: &OrbynThemeContext,
) -> Stateful<Div> {
    let c = theme.tokens.colors;
    let (bg, bd, fg) = if active {
        (c.button.btn, c.button.btn, c.button.btnt)
    } else {
        (c.surfaces.raise, c.borders.line, c.text.t2)
    };
    div()
        .id(id.into())
        .px(px(10.0))
        .py(px(4.0))
        .rounded(px(theme.tokens.radii.sm))
        .bg(to_gpui_hsla(bg))
        .border_1()
        .border_color(to_gpui_hsla(bd))
        .text_size(px(theme.tokens.typography.meta))
        .text_color(to_gpui_hsla(fg))
        .cursor_pointer()
        .child(label.into())
}

pub(crate) fn chip_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    active: bool,
    theme: &OrbynThemeContext,
) -> Stateful<Div> {
    let c = theme.tokens.colors;
    let (bg, bd, fg) = if active {
        (c.surfaces.sel, c.semantic.accent_border, c.text.t1)
    } else {
        (c.surfaces.raise, c.borders.line, c.text.t3)
    };
    div()
        .id(id.into())
        .px(px(10.0))
        .py(px(4.0))
        .rounded(px(theme.tokens.radii.sm))
        .bg(to_gpui_hsla(bg))
        .border_1()
        .border_color(to_gpui_hsla(bd))
        .text_size(px(theme.tokens.typography.meta))
        .text_color(to_gpui_hsla(fg))
        .cursor_pointer()
        .child(label.into())
}

pub(crate) fn motion_toggle_button(
    id: &'static str,
    enabled: bool,
    theme: &OrbynThemeContext,
) -> Stateful<Div> {
    let c = theme.tokens.colors;
    let (bg, bd, fg) = if enabled {
        (
            c.semantic.accent_bg,
            c.semantic.accent_border,
            c.semantic.accent,
        )
    } else {
        (c.surfaces.raise, c.borders.line, c.text.t1)
    };
    div()
        .id(id)
        .px(px(10.0))
        .py(px(4.0))
        .rounded(px(theme.tokens.radii.sm))
        .bg(to_gpui_hsla(bg))
        .border_1()
        .border_color(to_gpui_hsla(bd))
        .text_size(px(theme.tokens.typography.meta))
        .text_color(to_gpui_hsla(fg))
        .cursor_pointer()
        .child(if enabled { "Enabled" } else { "Disabled" })
}

pub(crate) fn selection_row_style(
    id: impl Into<SharedString>,
    selected: bool,
    theme: &OrbynThemeContext,
) -> Stateful<Div> {
    let c = theme.tokens.colors;
    let (bg, bd) = if selected {
        (c.surfaces.sel, c.semantic.accent_border)
    } else {
        (c.surfaces.raise, c.borders.line)
    };
    div()
        .id(id.into())
        .px(px(10.0))
        .py(px(7.0))
        .rounded(px(theme.tokens.radii.sm))
        .bg(to_gpui_hsla(bg))
        .border_1()
        .border_color(to_gpui_hsla(bd))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
}

pub(crate) fn section_card(title: &str, theme: &OrbynThemeContext) -> Div {
    let c = theme.tokens.colors;
    div()
        .p(px(14.0))
        .rounded(px(theme.tokens.radii.lg))
        .bg(to_gpui_hsla(c.surfaces.main))
        .border_1()
        .border_color(to_gpui_hsla(c.borders.line))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(theme.tokens.typography.body))
                .text_color(to_gpui_hsla(c.text.t1))
                .child(title.to_owned()),
        )
}

pub(crate) fn setting_row(
    label: &str,
    theme: &OrbynThemeContext,
    control: impl IntoElement,
) -> impl IntoElement {
    let c = theme.tokens.colors;
    div()
        .pt(px(6.0))
        .border_t_1()
        .border_color(to_gpui_hsla(c.borders.line))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(theme.tokens.typography.meta))
                .text_color(to_gpui_hsla(c.text.t2))
                .child(label.to_owned()),
        )
        .child(control)
}
