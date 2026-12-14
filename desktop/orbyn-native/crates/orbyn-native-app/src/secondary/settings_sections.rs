//! Calm 2-column Settings layout and section renderers for `SettingsView`.

use gpui::{
    Context, Div, FocusHandle, FontWeight, InteractiveElement, IntoElement, ParentElement,
    SharedString, Stateful, StatefulInteractiveElement, Styled, div, px,
};
use orbyn_native_theme::RgbaColor;
use orbyn_native_ui::{
    ButtonSize, ButtonVariant, OrbynButton, OrbynThemeContext, SegmentOption, SegmentedControl,
    StatusPill, StatusTone, to_gpui_hsla,
};

use super::settings::{
    ProviderConnectionStatus, SettingsSection, SettingsView, default_shortcut_bindings,
};
pub(crate) use super::settings_appearance::{
    render_about_section, render_appearance_section, render_theme_thumbnails,
};
use super::settings_workspaces::{render_guardrails_section, render_workspaces_section};
use super::tray_popover::ShortcutPlatform;
use super::{meta_badge, provider_svg, svg_icon};

/// Renders the calm 2-column Settings page: left category rail + centered single-column content.
pub(crate) fn render_settings_page(
    view: &SettingsView,
    focus: &FocusHandle,
    theme: &OrbynThemeContext,
    cx: &mut Context<SettingsView>,
) -> Stateful<Div> {
    let c = theme.tokens.colors;
    let rail = render_category_rail(view, theme, cx);

    let mut content = div()
        .w_full()
        .max_w(px(680.0))
        .mx_auto()
        .px(px(28.0))
        .py(px(24.0))
        .flex()
        .flex_col()
        .gap(px(28.0));

    match view.active_section() {
        SettingsSection::Appearance => {
            content = content
                .child(render_appearance_section(view, theme, cx))
                .child(render_providers_section(view, theme, cx))
                .child(render_guardrails_section(view, theme, cx));
        }
        SettingsSection::Providers => {
            content = content.child(render_providers_section(view, theme, cx));
        }
        SettingsSection::Workspaces => {
            content = content.child(render_workspaces_section(view, focus, theme, cx));
        }
        SettingsSection::Shortcuts => {
            content = content.child(render_shortcuts_section(view, theme, cx));
        }
        SettingsSection::About => {
            content = content.child(render_about_section(view, theme, cx));
        }
    }

    div()
        .id("settings-root")
        .size_full()
        .bg(to_gpui_hsla(c.surfaces.main))
        .flex()
        .child(rail)
        .child(
            div()
                .id("settings-scroll-body")
                .flex_1()
                .h_full()
                .min_h_0()
                .overflow_y_scroll()
                .bg(to_gpui_hsla(c.surfaces.main))
                .child(content),
        )
}

/// Renders the calm 196px left category rail with crisp 14px SVG icons.
fn render_category_rail(
    view: &SettingsView,
    theme: &OrbynThemeContext,
    cx: &mut Context<SettingsView>,
) -> impl IntoElement + use<> {
    let c = theme.tokens.colors;
    let hover_bg = to_gpui_hsla(c.surfaces.hover);

    let mut rail = div()
        .w(px(196.0))
        .h_full()
        .flex_shrink_0()
        .bg(to_gpui_hsla(c.surfaces.bg))
        .border_r_1()
        .border_color(to_gpui_hsla(c.borders.line))
        .px(px(12.0))
        .py(px(20.0))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .px(px(10.0))
                .pb(px(10.0))
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(to_gpui_hsla(c.text.t3))
                .child("Settings"),
        );

    for section in SettingsSection::ALL {
        let active = view.active_section() == section;
        let id = SharedString::from(format!("settings-section-{}", section.id()));
        let icon_color = if active { c.text.t1 } else { c.text.t3 };
        let text_color = if active { c.text.t1 } else { c.text.t2 };

        let mut row = div()
            .id(id)
            .px(px(10.0))
            .py(px(7.0))
            .rounded(px(8.0))
            .flex()
            .items_center()
            .gap(px(9.0))
            .cursor_pointer()
            .text_size(px(13.0))
            .text_color(to_gpui_hsla(text_color))
            .on_click(cx.listener(move |view, _event, _window, cx| {
                view.set_active_section(section);
                cx.notify();
            }))
            .child(svg_icon(section.icon_name(), 14.0, icon_color))
            .child(section.label());

        row = if active {
            row.bg(to_gpui_hsla(c.surfaces.sel))
                .font_weight(FontWeight::MEDIUM)
        } else {
            row.hover(move |style| style.bg(hover_bg))
        };

        rail = rail.child(row);
    }

    rail
}

/// Renders the Providers section with embedded provider SVGs, plain subtitles, and borderless StatusPills.
pub(crate) fn render_providers_section(
    view: &SettingsView,
    theme: &OrbynThemeContext,
    cx: &mut Context<SettingsView>,
) -> impl IntoElement + use<> {
    let c = theme.tokens.colors;
    let default_id = view.default_provider_id();
    let mut section = section_container(
        "Providers",
        "Connected AI models and local CLI engines.",
        theme,
    );

    for provider in view.providers() {
        let is_default = default_id == Some(provider.id.as_str());
        let connected = provider.status == ProviderConnectionStatus::Connected;
        let id_action = provider.id.clone();
        let id_default = provider.id.clone();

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

        let mut controls = div().flex().items_center().gap(px(8.0));
        if is_default {
            controls = controls.child(StatusPill::new(StatusTone::Working).label("Default"));
        } else if connected {
            let entity = cx.entity().clone();
            controls = controls.child(
                OrbynButton::new(
                    SharedString::from(format!("provider-default-{}", provider.id)),
                    "Set default",
                )
                .variant(ButtonVariant::Ghost)
                .size(ButtonSize::Sm)
                .on_click(move |_event, window, cx| {
                    entity.update(cx, |view, cx| {
                        if view.set_default_provider(&id_default) {
                            view.notify_provider_change(&id_default, window, cx);
                            cx.notify();
                        }
                    });
                }),
            );
        }

        let entity_act = cx.entity().clone();
        controls = controls
            .child(StatusPill::new(provider.status.status_tone()).label(provider.status.label()))
            .child(
                OrbynButton::new(
                    SharedString::from(format!("provider-action-{}", provider.id)),
                    action_label,
                )
                .variant(if connected {
                    ButtonVariant::Ghost
                } else {
                    ButtonVariant::Secondary
                })
                .size(ButtonSize::Sm)
                .on_click(move |_event, window, cx| {
                    entity_act.update(cx, |view, cx| {
                        if view.set_provider_status(&id_action, next_status) {
                            view.notify_provider_change(&id_action, window, cx);
                            cx.notify();
                        }
                    });
                }),
            );

        section = section.child(
            div()
                .py(px(10.0))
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
                        .gap(px(10.0))
                        .child(provider_svg(&provider.id, 16.0, c.text.t1))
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
                                        .child(provider.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(to_gpui_hsla(c.text.t3))
                                        .child(provider.detail.clone()),
                                ),
                        ),
                )
                .child(controls),
        );
    }

    section
}

/// Renders the Shortcuts section with platform SegmentedControl and calm hairline rows.
pub(crate) fn render_shortcuts_section(
    view: &SettingsView,
    theme: &OrbynThemeContext,
    cx: &mut Context<SettingsView>,
) -> impl IntoElement + use<> {
    let c = theme.tokens.colors;
    let platform = view.shortcut_platform();
    let selected_id = if platform == ShortcutPlatform::MacOs {
        "macos"
    } else {
        "win-linux"
    };
    let entity = cx.entity().clone();
    let switcher = SegmentedControl::new(
        "settings-shortcut-platform",
        vec![
            SegmentOption::new("macos", "macOS"),
            SegmentOption::new("win-linux", "Windows / Linux"),
        ],
        selected_id,
    )
    .pill(true)
    .on_select(move |id, _window, cx| {
        let next = if id.as_ref() == "macos" {
            ShortcutPlatform::MacOs
        } else {
            ShortcutPlatform::Windows
        };
        entity.update(cx, |view, cx| {
            view.set_shortcut_platform(next);
            cx.notify();
        });
    });

    let hover_bg = to_gpui_hsla(c.surfaces.hover);
    let mut section = section_container(
        "Shortcuts",
        "Click any binding to verify its active platform notation.",
        theme,
    )
    .child(setting_row("Platform notation", None, theme, switcher));

    for binding in default_shortcut_bindings() {
        let tested = view.tested_shortcut() == Some(binding.id);
        let combo = platform.format_shortcut(binding.key);
        let id = binding.id;

        section = section.child(
            div()
                .id(SharedString::from(format!("settings-shortcut-row-{id}")))
                .py(px(10.0))
                .px(px(6.0))
                .border_b_1()
                .border_color(to_gpui_hsla(c.borders.line))
                .bg(to_gpui_hsla(if tested {
                    c.surfaces.sel
                } else {
                    RgbaColor::from_hex_alpha(0x00_00_00, 0.0)
                }))
                .hover(move |s| s.bg(hover_bg))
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
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(to_gpui_hsla(c.text.t1))
                                .child(binding.label),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(to_gpui_hsla(if tested {
                                    c.semantic.accent
                                } else {
                                    c.text.t3
                                }))
                                .child(if tested {
                                    format!("Verified binding: {combo}")
                                } else {
                                    binding.description.to_owned()
                                }),
                        ),
                )
                .child(meta_badge(&combo, theme)),
        );
    }

    section
}

/// Borderless calm section container with title, optional subtitle, and whisper bottom hairline header.
pub(crate) fn section_container(title: &str, subtitle: &str, theme: &OrbynThemeContext) -> Div {
    let c = theme.tokens.colors;
    div().flex().flex_col().child(
        div()
            .pb(px(12.0))
            .mb(px(4.0))
            .border_b_1()
            .border_color(to_gpui_hsla(c.borders.line))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .text_size(px(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(to_gpui_hsla(c.text.t1))
                    .child(title.to_owned()),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(to_gpui_hsla(c.text.t3))
                    .child(subtitle.to_owned()),
            ),
    )
}

/// Borderless whisper-hairline setting row with label, optional description, and trailing control.
pub(crate) fn setting_row(
    label: &str,
    description: Option<&str>,
    theme: &OrbynThemeContext,
    control: impl IntoElement,
) -> impl IntoElement {
    let c = theme.tokens.colors;
    let mut left = div().flex().flex_col().gap(px(2.0)).child(
        div()
            .text_size(px(13.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(to_gpui_hsla(c.text.t1))
            .child(label.to_owned()),
    );
    if let Some(desc) = description {
        left = left.child(
            div()
                .text_size(px(11.5))
                .text_color(to_gpui_hsla(c.text.t3))
                .child(desc.to_owned()),
        );
    }

    div()
        .py(px(12.0))
        .border_b_1()
        .border_color(to_gpui_hsla(c.borders.line))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.0))
        .child(left)
        .child(control)
}
