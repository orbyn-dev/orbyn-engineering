//! Native GPUI button primitive with semantic variants and sizes.

use std::rc::Rc;

use gpui::{
    App, ClickEvent, ElementId, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use orbyn_native_theme::{RgbaColor, ThemeColors, ThemeMode};

use crate::components::read_theme_or_default;
use crate::theme_context::to_gpui_hsla;

/// Visual emphasis variant for [`OrbynButton`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ButtonVariant {
    Primary,
    #[default]
    Secondary,
    Ghost,
    Danger,
}

/// Height and padding scale for [`OrbynButton`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ButtonSize {
    Sm,
    #[default]
    Md,
}

impl ButtonSize {
    /// Logical height in pixels (`Sm = 26px`, `Md = 32px`).
    pub const fn height_px(self) -> f32 {
        match self {
            Self::Sm => 26.0,
            Self::Md => 32.0,
        }
    }

    /// Horizontal padding in logical pixels.
    pub const fn padding_x_px(self) -> f32 {
        match self {
            Self::Sm => 10.0,
            Self::Md => 12.0,
        }
    }

    /// Font size in logical pixels.
    pub const fn font_size_px(self) -> f32 {
        match self {
            Self::Sm => 12.0,
            Self::Md => 13.0,
        }
    }
}

/// Resolved palette colors for a button variant.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ButtonPalette {
    pub bg: RgbaColor,
    pub hover_bg: RgbaColor,
    pub active_bg: RgbaColor,
    pub fg: RgbaColor,
    pub border: RgbaColor,
}

impl ButtonVariant {
    /// Resolves semantic colors for `self` against the active theme palette and mode.
    pub fn palette_for_mode(self, mode: ThemeMode, colors: &ThemeColors) -> ButtonPalette {
        match self {
            Self::Primary => ButtonPalette {
                bg: colors.accent,
                hover_bg: RgbaColor {
                    a: 0.90,
                    ..colors.accent
                },
                active_bg: RgbaColor {
                    a: 0.80,
                    ..colors.accent
                },
                fg: colors.on_accent,
                border: colors.accent,
            },
            Self::Secondary => ButtonPalette {
                bg: colors.elevated,
                hover_bg: colors.hover,
                active_bg: colors.active,
                fg: colors.ink,
                border: colors.border_strong,
            },
            Self::Ghost => ButtonPalette {
                bg: RgbaColor::from_hex_alpha(0x00_00_00, 0.0),
                hover_bg: colors.hover,
                active_bg: colors.active,
                fg: colors.ink,
                border: RgbaColor::from_hex_alpha(0x00_00_00, 0.0),
            },
            Self::Danger => {
                // WCAG AA (>= 4.5:1) against #ffffff across Light, Dark, and Dim.
                let danger_fill = match mode {
                    ThemeMode::Dim => RgbaColor::from_hex(0xc9_3a_33),
                    ThemeMode::Light | ThemeMode::Dark => RgbaColor::from_hex(0xdc_26_26),
                };
                ButtonPalette {
                    bg: danger_fill,
                    hover_bg: RgbaColor {
                        a: 0.90,
                        ..danger_fill
                    },
                    active_bg: RgbaColor {
                        a: 0.80,
                        ..danger_fill
                    },
                    fg: RgbaColor::from_hex(0xff_ff_ff),
                    border: danger_fill,
                }
            }
        }
    }

    /// Resolves semantic colors for `self` against `colors` (defaulting to Dark/Light danger fill).
    pub fn palette(self, colors: &ThemeColors) -> ButtonPalette {
        self.palette_for_mode(ThemeMode::Dark, colors)
    }
}

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Native GPUI button with Light/Dark/Dim token styling, disabled state, and click handler.
#[derive(IntoElement)]
pub struct OrbynButton {
    id: ElementId,
    label: SharedString,
    variant: ButtonVariant,
    size: ButtonSize,
    disabled: bool,
    full_width: bool,
    on_click: Option<ClickHandler>,
}

impl OrbynButton {
    /// Creates a new [`OrbynButton`] with default `Secondary` variant and `Md` size.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            variant: ButtonVariant::Secondary,
            size: ButtonSize::Md,
            disabled: false,
            full_width: false,
            on_click: None,
        }
    }

    /// Sets the visual emphasis variant.
    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    /// Sets the height and typography scale.
    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    /// Disables pointer interaction and dims the button when `true`.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Stretches the button to fill its container width when `true`.
    pub fn full_width(mut self, full_width: bool) -> Self {
        self.full_width = full_width;
        self
    }

    /// Registers a click callback invoked when the button is enabled and clicked.
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for OrbynButton {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = read_theme_or_default(cx);
        let palette = self
            .variant
            .palette_for_mode(theme.mode, &theme.tokens.colors);
        let radius = match self.size {
            ButtonSize::Sm => theme.tokens.radii.sm,
            ButtonSize::Md => theme.tokens.radii.md,
        };

        let bg: Hsla = to_gpui_hsla(palette.bg);
        let hover_bg: Hsla = to_gpui_hsla(palette.hover_bg);
        let active_bg: Hsla = to_gpui_hsla(palette.active_bg);
        let fg: Hsla = to_gpui_hsla(palette.fg);
        let border: Hsla = to_gpui_hsla(palette.border);

        let mut el = div()
            .id(self.id)
            .h(px(self.size.height_px()))
            .px(px(self.size.padding_x_px()))
            .rounded(px(radius))
            .bg(bg)
            .border_1()
            .border_color(border)
            .flex()
            .items_center()
            .justify_center()
            .whitespace_nowrap()
            .text_size(px(self.size.font_size_px()))
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .child(self.label);

        if self.full_width {
            el = el.w_full();
        }

        if self.disabled {
            el = el.opacity(0.48).cursor_default();
        } else {
            el = el
                .cursor_pointer()
                .hover(move |style| style.bg(hover_bg))
                .active(move |style| style.bg(active_bg));
            if let Some(handler) = self.on_click {
                el = el.on_click(move |event, window, cx| handler(event, window, cx));
            }
        }

        el
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_native_theme::ThemeMode;

    #[test]
    fn button_sizes_match_spec_heights() {
        assert_eq!(ButtonSize::Sm.height_px(), 26.0);
        assert_eq!(ButtonSize::Md.height_px(), 32.0);
        assert!(ButtonSize::Sm.font_size_px() < ButtonSize::Md.font_size_px());
    }

    #[test]
    fn button_variants_resolve_valid_colors_across_themes() {
        for mode in ThemeMode::ALL {
            let colors = ThemeColors::for_mode(mode);
            for variant in [
                ButtonVariant::Primary,
                ButtonVariant::Secondary,
                ButtonVariant::Ghost,
                ButtonVariant::Danger,
            ] {
                let pal = variant.palette(&colors);
                assert!(pal.bg.is_valid(), "{variant:?} bg invalid in {mode:?}");
                assert!(pal.fg.is_valid(), "{variant:?} fg invalid in {mode:?}");
                assert!(
                    pal.border.is_valid(),
                    "{variant:?} border invalid in {mode:?}"
                );
            }
        }
    }

    #[test]
    fn danger_button_meets_wcag_aa_contrast_across_all_modes() {
        for mode in ThemeMode::ALL {
            let colors = ThemeColors::for_mode(mode);
            let pal = ButtonVariant::Danger.palette_for_mode(mode, &colors);
            let ratio = pal.fg.contrast_ratio_over(pal.bg);
            assert!(
                ratio >= 4.5,
                "Danger button contrast in {mode:?} too low: {ratio:.2}"
            );
        }
    }

    #[test]
    fn default_variant_is_secondary_and_size_is_md() {
        assert_eq!(ButtonVariant::default(), ButtonVariant::Secondary);
        assert_eq!(ButtonSize::default(), ButtonSize::Md);
    }
}
