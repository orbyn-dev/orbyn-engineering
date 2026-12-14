//! Canonical Orbyn Light, Dark, and Dim IDE themes generated from `web/src/styles/tokens.css`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

const ORBYN_LIGHT_JSON: &str = include_str!("../themes/orbyn-light.json");
const ORBYN_DARK_JSON: &str = include_str!("../themes/orbyn-dark.json");
const ORBYN_DIM_JSON: &str = include_str!("../themes/orbyn-dim.json");

/// Orbyn color theme variants supported by the GPUI / RSCode desktop host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OrbynTheme {
    Light,
    Dark,
    Dim,
}

impl OrbynTheme {
    /// All canonical Orbyn themes in display order.
    pub const ALL: [Self; 3] = [Self::Light, Self::Dark, Self::Dim];

    /// Stable theme file identifier.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Light => "orbyn-light",
            Self::Dark => "orbyn-dark",
            Self::Dim => "orbyn-dim",
        }
    }

    /// Raw embedded VS Code / RSCode JSON color theme text.
    pub const fn theme_json(self) -> &'static str {
        match self {
            Self::Light => ORBYN_LIGHT_JSON,
            Self::Dark => ORBYN_DARK_JSON,
            Self::Dim => ORBYN_DIM_JSON,
        }
    }

    /// Parses the embedded theme JSON.
    pub fn parsed_theme(self) -> Result<Value, serde_json::Error> {
        serde_json::from_str(self.theme_json())
    }
}

/// Canonical Orbyn typography paired with the IDE themes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrbynTypography {
    pub ui_font: &'static str,
    pub mono_font: &'static str,
}

impl Default for OrbynTypography {
    fn default() -> Self {
        Self {
            ui_font: "Geist",
            mono_font: "JetBrains Mono",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn all_embedded_themes_are_valid_and_free_of_css_vars() {
        let mut backgrounds = HashSet::new();

        for theme in OrbynTheme::ALL {
            let raw = theme.theme_json();
            assert!(
                !raw.contains("var("),
                "theme {} must not contain unresolved CSS var() references",
                theme.id()
            );

            let parsed = theme.parsed_theme().expect("embedded theme JSON parses");
            assert!(
                parsed
                    .get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty()),
                "theme {} missing non-empty name",
                theme.id()
            );
            assert!(
                matches!(
                    parsed.get("type").and_then(Value::as_str),
                    Some("light" | "dark")
                ),
                "theme {} has invalid type",
                theme.id()
            );

            let colors = parsed
                .get("colors")
                .and_then(Value::as_object)
                .expect("colors object present");
            assert!(!colors.is_empty(), "theme {} colors non-empty", theme.id());

            let bg = colors
                .get("editor.background")
                .and_then(Value::as_str)
                .expect("editor.background present");
            backgrounds.insert(bg.to_string());

            let token_colors = parsed
                .get("tokenColors")
                .and_then(Value::as_array)
                .expect("tokenColors array present");
            assert!(
                !token_colors.is_empty(),
                "theme {} tokenColors non-empty",
                theme.id()
            );
        }

        assert_eq!(
            backgrounds.len(),
            3,
            "Light, Dark, and Dim must have distinct editor backgrounds"
        );
    }

    #[test]
    fn typography_defaults_match_orbyn_design_tokens() {
        let typography = OrbynTypography::default();
        assert_eq!(typography.ui_font, "Geist");
        assert_eq!(typography.mono_font, "JetBrains Mono");
    }
}
