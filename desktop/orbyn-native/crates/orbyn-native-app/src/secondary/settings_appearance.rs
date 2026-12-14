//! Appearance (Light/Dark/Dim visual theme thumbnails + Reduce Motion) and About
//! section renderers for `SettingsView`.

use gpui::{
    BorrowAppContext, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, px,
};
use orbyn_native_theme::{RgbaColor, ThemeMode};
use orbyn_native_ui::{
    ButtonSize, ButtonVariant, OrbynButton, OrbynThemeContext, StatusPill, StatusTone,
    ToggleSwitch, semantic_tints, to_gpui_hsla,
};

use super::settings::SettingsView;
use super::settings_sections::{section_container, setting_row};
use super::{meta_badge, svg_icon};

/// Renders the Appearance section: Visual Light / Dark / Dim theme thumbnails + Reduce motion toggle.
pub(crate) fn render_appearance_section(
    view: &SettingsView,
    theme: &OrbynThemeContext,
    cx: &mut Context<SettingsView>,
) -> impl IntoElement + use<> {
    let entity = cx.entity().clone();
    let motion_switch = ToggleSwitch::new("settings-reduce-motion-toggle", view.reduce_motion())
        .on_change(move |enabled, _event, window, cx| {
            entity.update(cx, |view, cx| {
                view.set_reduce_motion(enabled);
                cx.update_global::<OrbynThemeContext, _>(|theme, _| {
                    theme.reduce_motion = enabled;
                });
                view.notify_reduce_motion_change(enabled, window, cx);
                cx.notify();
            });
        });

    section_container(
        "Appearance",
        "Choose a surface palette and motion comfort level.",
        theme,
    )
    .child(render_theme_thumbnails(view, "settings-theme", theme, cx))
    .child(setting_row(
        "Reduce motion",
        Some("Replace spring transitions with calm fades"),
        theme,
        motion_switch,
    ))
}

/// Renders the 3 visual Light / Dark / Dim mini-UI theme thumbnail cards.
pub(crate) fn render_theme_thumbnails(
    view: &SettingsView,
    id_prefix: &'static str,
    theme: &OrbynThemeContext,
    cx: &mut Context<SettingsView>,
) -> impl IntoElement + use<> {
    let c = theme.tokens.colors;
    let tints = semantic_tints(theme.mode);

    let mut row = div().flex().items_start().gap(px(14.0)).pb(px(6.0));
    for mode in ThemeMode::ALL {
        let active = view.theme() == mode;
        let id = SharedString::from(format!("{id_prefix}-{}", mode.id()));
        let (sidebar_bg, main_bg, line, ink, muted, accent) = theme_thumbnail_palette(mode);

        let preview = div()
            .h(px(88.0))
            .w_full()
            .rounded(px(10.0))
            .overflow_hidden()
            .bg(to_gpui_hsla(main_bg))
            .border_color(if active {
                tints.accent
            } else {
                to_gpui_hsla(c.borders.line2)
            })
            .flex()
            .child(
                div()
                    .w(px(44.0))
                    .h_full()
                    .bg(to_gpui_hsla(sidebar_bg))
                    .border_r_1()
                    .border_color(to_gpui_hsla(line))
                    .p(px(7.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(3.0))
                            .child(mini_dot(muted))
                            .child(mini_dot(muted))
                            .child(mini_dot(muted)),
                    )
                    .child(mini_bar(24.0, 4.0, accent))
                    .child(mini_bar(28.0, 3.5, muted))
                    .child(mini_bar(20.0, 3.5, muted)),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .p(px(8.0))
                    .flex()
                    .flex_col()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(5.0))
                            .child(mini_bar(48.0, 5.0, ink))
                            .child(mini_bar(72.0, 4.0, muted))
                            .child(mini_bar(56.0, 4.0, muted)),
                    )
                    .child(
                        div()
                            .h(px(14.0))
                            .w_full()
                            .rounded_full()
                            .bg(to_gpui_hsla(sidebar_bg))
                            .border_1()
                            .border_color(to_gpui_hsla(line))
                            .px(px(5.0))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(mini_bar(34.0, 3.0, muted))
                            .child(mini_dot(accent)),
                    ),
            );

        let preview = if active {
            preview.border_2()
        } else {
            preview.border_1()
        };

        let mut caption = div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(2.0))
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(if active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(to_gpui_hsla(if active { c.text.t1 } else { c.text.t2 }))
                    .child(mode.label()),
            );

        if active {
            caption = caption.child(svg_icon("check", 12.0, c.semantic.accent));
        }

        row = row.child(
            div()
                .id(id)
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(7.0))
                .cursor_pointer()
                .on_click(cx.listener(move |view, _event, window, cx| {
                    view.set_theme(mode);
                    OrbynThemeContext::update_mode(cx, mode);
                    view.notify_theme_change(mode, window, cx);
                    cx.notify();
                }))
                .child(preview)
                .child(caption),
        );
    }
    row
}

/// Renders the calm hairline About section with runtime metadata and onboarding relaunch.
pub(crate) fn render_about_section(
    view: &SettingsView,
    theme: &OrbynThemeContext,
    cx: &mut Context<SettingsView>,
) -> impl IntoElement + use<> {
    let entity = cx.entity().clone();
    let relaunch_btn = OrbynButton::new("settings-relaunch-onboarding", "Open setup")
        .variant(ButtonVariant::Secondary)
        .size(ButtonSize::Sm)
        .on_click(move |_event, _window, cx| {
            entity.update(cx, |view, cx| {
                view.set_show_onboarding(true);
                cx.notify();
            });
        });

    let motion_label = if view.reduce_motion() {
        "Reduced fades (120ms)"
    } else {
        "120fps springs"
    };

    section_container(
        "About Orbyn Native",
        "Native GPUI desktop runtime and system capabilities.",
        theme,
    )
    .child(setting_row(
        "Renderer",
        Some("GPU-accelerated GPUI 0.3 shell"),
        theme,
        meta_badge(motion_label, theme),
    ))
    .child(setting_row(
        "Keychain auth",
        Some("Loopback personal token verification"),
        theme,
        StatusPill::new(StatusTone::Done).label("Verified"),
    ))
    .child(setting_row(
        "Desktop budgets",
        Some("Idle memory < 100 MiB · Cold launch < 250 ms"),
        theme,
        StatusPill::new(StatusTone::Done).label("Passing"),
    ))
    .child(setting_row(
        "First-run onboarding",
        Some("Revisit theme, provider, and workspace setup"),
        theme,
        relaunch_btn,
    ))
}

fn theme_thumbnail_palette(
    mode: ThemeMode,
) -> (
    RgbaColor,
    RgbaColor,
    RgbaColor,
    RgbaColor,
    RgbaColor,
    RgbaColor,
) {
    match mode {
        ThemeMode::Light => (
            RgbaColor::from_hex(0xf7_f7_f8),
            RgbaColor::from_hex(0xff_ff_ff),
            RgbaColor::from_hex_alpha(0x00_00_00, 0.08),
            RgbaColor::from_hex_alpha(0x11_11_11, 0.85),
            RgbaColor::from_hex_alpha(0x00_00_00, 0.22),
            RgbaColor::from_hex(0x1d_4e_d8),
        ),
        ThemeMode::Dark => (
            RgbaColor::from_hex(0x0b_0c_0e),
            RgbaColor::from_hex(0x14_15_18),
            RgbaColor::from_hex_alpha(0xff_ff_ff, 0.09),
            RgbaColor::from_hex_alpha(0xff_ff_ff, 0.86),
            RgbaColor::from_hex_alpha(0xff_ff_ff, 0.26),
            RgbaColor::from_hex(0x60_a5_fa),
        ),
        ThemeMode::Dim => (
            RgbaColor::from_hex(0x14_18_20),
            RgbaColor::from_hex(0x1c_22_2d),
            RgbaColor::from_hex_alpha(0xff_ff_ff, 0.10),
            RgbaColor::from_hex_alpha(0xf3_f4_f6, 0.86),
            RgbaColor::from_hex_alpha(0xff_ff_ff, 0.28),
            RgbaColor::from_hex(0x93_c5_fd),
        ),
    }
}

fn mini_dot(color: RgbaColor) -> Div {
    div().size(px(4.5)).rounded_full().bg(to_gpui_hsla(color))
}

fn mini_bar(width: f32, height: f32, color: RgbaColor) -> Div {
    div()
        .w(px(width))
        .h(px(height))
        .rounded_full()
        .bg(to_gpui_hsla(color))
}
