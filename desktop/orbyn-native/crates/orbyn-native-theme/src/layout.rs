//! Layout geometry tokens: corner radii, spacing scale, and canonical pane dimensions.

use serde::{Deserialize, Serialize};

/// Canonical pane width tokens in logical pixels from `native-tokens.json`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PaneSizes {
    pub sidebar_width: f32,
    pub inspector_width: f32,
    pub tray_width: f32,
    pub mobile_max_width: f32,
}

impl PaneSizes {
    /// Canonical Orbyn pane widths (`layout.paneSizes` in `native-tokens.json`).
    pub const DEFAULT: Self = Self {
        sidebar_width: 244.0,
        inspector_width: 380.0,
        tray_width: 336.0,
        mobile_max_width: 430.0,
    };
}

impl Default for PaneSizes {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Standard spacing scale in logical pixels (`layout.spacing` in `native-tokens.json`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SpacingScale {
    pub base: f32,
    pub xxs: f32,
    pub xs: f32,
    pub sm: f32,
    pub md: f32,
    pub lg: f32,
    pub xl: f32,
    pub xxl: f32,
    pub titlebar_height: f32,
    pub sidebar_width: f32,
}

impl SpacingScale {
    /// Canonical Orbyn spacing scale synced with `native-tokens.json`.
    pub const DEFAULT: Self = Self {
        base: 4.0,
        xxs: 2.0,
        xs: 4.0,
        sm: 8.0,
        md: 12.0,
        lg: 16.0,
        xl: 24.0,
        xxl: 32.0,
        titlebar_height: 38.0,
        sidebar_width: 244.0,
    };
}

impl Default for SpacingScale {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Corner radius scale in logical pixels matching `layout.radii` (`[4, 6, 8, 10, 12, 14, 20, 999]`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RadiusScale {
    pub xs: f32,
    pub sm: f32,
    pub md: f32,
    pub md_lg: f32,
    pub lg: f32,
    pub xl: f32,
    pub xxl: f32,
    pub pill: f32,
}

impl RadiusScale {
    /// Canonical Orbyn radius scale synced with `native-tokens.json`.
    pub const DEFAULT: Self = Self {
        xs: 4.0,
        sm: 6.0,
        md: 8.0,
        md_lg: 10.0,
        lg: 12.0,
        xl: 14.0,
        xxl: 20.0,
        pill: 999.0,
    };

    /// Returns the ordered 8-step radius scale `[4, 6, 8, 10, 12, 14, 20, 999]`.
    pub const fn as_array(&self) -> [f32; 8] {
        [
            self.xs, self.sm, self.md, self.md_lg, self.lg, self.xl, self.xxl, self.pill,
        ]
    }
}

impl Default for RadiusScale {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Complete layout token bundle combining radii, spacing, and pane sizes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LayoutTokens {
    pub radii: RadiusScale,
    pub composer_radius: f32,
    pub menu_radius: f32,
    pub card_radius: f32,
    pub pill_radius: f32,
    pub spacing: SpacingScale,
    pub pane_sizes: PaneSizes,
}

impl LayoutTokens {
    /// Canonical Orbyn layout tokens synced with `native-tokens.json`.
    pub const DEFAULT: Self = Self {
        radii: RadiusScale::DEFAULT,
        composer_radius: 20.0,
        menu_radius: 14.0,
        card_radius: 14.0,
        pill_radius: 999.0,
        spacing: SpacingScale::DEFAULT,
        pane_sizes: PaneSizes::DEFAULT,
    };
}

impl Default for LayoutTokens {
    fn default() -> Self {
        Self::DEFAULT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radius_scale_array_matches_canonical_steps() {
        assert_eq!(
            RadiusScale::default().as_array(),
            [4.0, 6.0, 8.0, 10.0, 12.0, 14.0, 20.0, 999.0]
        );
    }

    #[test]
    fn layout_defaults_align_sidebar_width() {
        let layout = LayoutTokens::default();
        assert_eq!(
            layout.spacing.sidebar_width,
            layout.pane_sizes.sidebar_width
        );
        assert_eq!(layout.pane_sizes.sidebar_width, 244.0);
        assert_eq!(layout.spacing.titlebar_height, 38.0);
    }
}
