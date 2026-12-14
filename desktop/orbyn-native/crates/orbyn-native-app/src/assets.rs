//! Compile-time embedded SVG icons, provider marks, and optional font registration
//! for the Orbyn Native GPUI desktop application.

use std::borrow::Cow;

use gpui::{App, AssetSource, Result, SharedString};

/// All bundled 16×16 stroke icon names (without directory prefix or `.svg` extension).
pub const ICON_NAMES: &[&str] = &[
    "sidebar",
    "chevron-left",
    "chevron-right",
    "chevron-down",
    "search",
    "plus",
    "users",
    "git-pull-request",
    "circle-dot",
    "folder",
    "folder-open",
    "file-code",
    "git-branch",
    "terminal",
    "send",
    "square",
    "paperclip",
    "check",
    "x",
    "settings",
    "sparkles",
    "activity",
    "cpu",
    "book-open",
    "layout-panel-right",
    "pause",
    "play",
    "refresh-cw",
    "alert-triangle",
];

/// All bundled 16×16 provider brand mark names (without directory prefix or `.svg` extension).
pub const PROVIDER_NAMES: &[&str] = &[
    "claude",
    "codex",
    "gemini",
    "deepseek",
    "cursor",
    "opencode",
    "ollama",
    "lmstudio",
    "openrouter",
    "custom",
];

const ICONS: &[(&str, &[u8])] = &[
    (
        "icons/sidebar.svg",
        include_bytes!("../assets/icons/sidebar.svg"),
    ),
    (
        "icons/chevron-left.svg",
        include_bytes!("../assets/icons/chevron-left.svg"),
    ),
    (
        "icons/chevron-right.svg",
        include_bytes!("../assets/icons/chevron-right.svg"),
    ),
    (
        "icons/chevron-down.svg",
        include_bytes!("../assets/icons/chevron-down.svg"),
    ),
    (
        "icons/search.svg",
        include_bytes!("../assets/icons/search.svg"),
    ),
    ("icons/plus.svg", include_bytes!("../assets/icons/plus.svg")),
    (
        "icons/users.svg",
        include_bytes!("../assets/icons/users.svg"),
    ),
    (
        "icons/git-pull-request.svg",
        include_bytes!("../assets/icons/git-pull-request.svg"),
    ),
    (
        "icons/circle-dot.svg",
        include_bytes!("../assets/icons/circle-dot.svg"),
    ),
    (
        "icons/folder.svg",
        include_bytes!("../assets/icons/folder.svg"),
    ),
    (
        "icons/folder-open.svg",
        include_bytes!("../assets/icons/folder-open.svg"),
    ),
    (
        "icons/file-code.svg",
        include_bytes!("../assets/icons/file-code.svg"),
    ),
    (
        "icons/git-branch.svg",
        include_bytes!("../assets/icons/git-branch.svg"),
    ),
    (
        "icons/terminal.svg",
        include_bytes!("../assets/icons/terminal.svg"),
    ),
    ("icons/send.svg", include_bytes!("../assets/icons/send.svg")),
    (
        "icons/square.svg",
        include_bytes!("../assets/icons/square.svg"),
    ),
    (
        "icons/paperclip.svg",
        include_bytes!("../assets/icons/paperclip.svg"),
    ),
    (
        "icons/check.svg",
        include_bytes!("../assets/icons/check.svg"),
    ),
    ("icons/x.svg", include_bytes!("../assets/icons/x.svg")),
    (
        "icons/settings.svg",
        include_bytes!("../assets/icons/settings.svg"),
    ),
    (
        "icons/sparkles.svg",
        include_bytes!("../assets/icons/sparkles.svg"),
    ),
    (
        "icons/activity.svg",
        include_bytes!("../assets/icons/activity.svg"),
    ),
    ("icons/cpu.svg", include_bytes!("../assets/icons/cpu.svg")),
    (
        "icons/book-open.svg",
        include_bytes!("../assets/icons/book-open.svg"),
    ),
    (
        "icons/layout-panel-right.svg",
        include_bytes!("../assets/icons/layout-panel-right.svg"),
    ),
    (
        "icons/pause.svg",
        include_bytes!("../assets/icons/pause.svg"),
    ),
    ("icons/play.svg", include_bytes!("../assets/icons/play.svg")),
    (
        "icons/refresh-cw.svg",
        include_bytes!("../assets/icons/refresh-cw.svg"),
    ),
    (
        "icons/alert-triangle.svg",
        include_bytes!("../assets/icons/alert-triangle.svg"),
    ),
];

const PROVIDERS: &[(&str, &[u8])] = &[
    (
        "providers/claude.svg",
        include_bytes!("../assets/providers/claude.svg"),
    ),
    (
        "providers/codex.svg",
        include_bytes!("../assets/providers/codex.svg"),
    ),
    (
        "providers/gemini.svg",
        include_bytes!("../assets/providers/gemini.svg"),
    ),
    (
        "providers/deepseek.svg",
        include_bytes!("../assets/providers/deepseek.svg"),
    ),
    (
        "providers/cursor.svg",
        include_bytes!("../assets/providers/cursor.svg"),
    ),
    (
        "providers/opencode.svg",
        include_bytes!("../assets/providers/opencode.svg"),
    ),
    (
        "providers/ollama.svg",
        include_bytes!("../assets/providers/ollama.svg"),
    ),
    (
        "providers/lmstudio.svg",
        include_bytes!("../assets/providers/lmstudio.svg"),
    ),
    (
        "providers/openrouter.svg",
        include_bytes!("../assets/providers/openrouter.svg"),
    ),
    (
        "providers/custom.svg",
        include_bytes!("../assets/providers/custom.svg"),
    ),
];

/// Optional embedded TrueType/OpenType font payloads (`assets/fonts/*.ttf`).
/// Currently empty so the binary stays lean and uses native system fonts
/// (`.SystemUIFont` / `Menlo` on macOS) via `orbyn-native-theme`.
const EMBEDDED_FONTS: &[&[u8]] = &[];

/// Returns the GPUI asset path for a named UI icon (e.g. `"search"` -> `"icons/search.svg"`).
pub fn icon_path(name: &str) -> SharedString {
    format!("icons/{name}.svg").into()
}

/// Returns the GPUI asset path for a named provider mark (e.g. `"claude"` -> `"providers/claude.svg"`).
pub fn provider_path(name: &str) -> SharedString {
    format!("providers/{name}.svg").into()
}

/// Compile-time [`AssetSource`] serving Orbyn Native's embedded SVG icons and provider marks.
#[derive(Debug, Default, Clone, Copy)]
pub struct OrbynAssets;

impl AssetSource for OrbynAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, bytes)) = ICONS.iter().find(|(key, _)| *key == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some((_, bytes)) = PROVIDERS.iter().find(|(key, _)| *key == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        Ok(None)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let prefix = path.trim_matches('/');
        let mut results = Vec::new();
        for &(key, _) in ICONS.iter().chain(PROVIDERS.iter()) {
            if prefix.is_empty()
                || key == prefix
                || key
                    .strip_prefix(prefix)
                    .is_some_and(|rest| rest.starts_with('/'))
            {
                results.push(SharedString::from(key));
            }
        }
        Ok(results)
    }
}

/// Registers any compile-time embedded `.ttf` fonts into GPUI's text system and returns
/// the number of font payloads registered. When no custom `.ttf` files are embedded, returns
/// `Ok(0)` and the shell falls back cleanly to `.SystemUIFont` / `Menlo` (or OS equivalents).
pub fn load_embedded_fonts(cx: &mut App) -> Result<usize> {
    if EMBEDDED_FONTS.is_empty() {
        return Ok(0);
    }
    let fonts: Vec<Cow<'static, [u8]>> = EMBEDDED_FONTS
        .iter()
        .map(|bytes| Cow::Borrowed(*bytes))
        .collect();
    let count = fonts.len();
    cx.text_system().add_fonts(fonts)?;
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_valid_svg(path: &str, bytes: &[u8]) {
        assert!(!bytes.is_empty(), "asset {path} must not be empty");
        let text = std::str::from_utf8(bytes)
            .unwrap_or_else(|err| panic!("asset {path} is not valid UTF-8: {err}"));
        let trimmed = text.trim();
        assert!(
            trimmed.starts_with("<svg ") && trimmed.ends_with("</svg>"),
            "asset {path} must be a valid <svg>...</svg> document"
        );
        assert!(
            trimmed.contains("viewBox=\"0 0 16 16\""),
            "asset {path} must declare viewBox=\"0 0 16 16\""
        );
    }

    #[test]
    fn loads_all_icons_as_valid_svg() {
        let assets = OrbynAssets;
        for name in ICON_NAMES {
            let path = icon_path(name);
            let loaded = assets
                .load(path.as_ref())
                .expect("load should not fail")
                .unwrap_or_else(|| panic!("missing embedded icon {path}"));
            assert_valid_svg(path.as_ref(), loaded.as_ref());
        }
    }

    #[test]
    fn loads_all_providers_as_valid_svg() {
        let assets = OrbynAssets;
        for name in PROVIDER_NAMES {
            let path = provider_path(name);
            let loaded = assets
                .load(path.as_ref())
                .expect("load should not fail")
                .unwrap_or_else(|| panic!("missing embedded provider {path}"));
            assert_valid_svg(path.as_ref(), loaded.as_ref());
        }
    }

    #[test]
    fn lists_icons_and_providers_accurately() {
        let assets = OrbynAssets;

        let icons = assets.list("icons").expect("list icons");
        assert_eq!(icons.len(), ICON_NAMES.len());
        for name in ICON_NAMES {
            assert!(
                icons.contains(&icon_path(name)),
                "icons list missing {name}"
            );
        }

        let providers = assets.list("providers").expect("list providers");
        assert_eq!(providers.len(), PROVIDER_NAMES.len());
        for name in PROVIDER_NAMES {
            assert!(
                providers.contains(&provider_path(name)),
                "providers list missing {name}"
            );
        }

        let all = assets.list("").expect("list all");
        assert_eq!(all.len(), ICON_NAMES.len() + PROVIDER_NAMES.len());

        let icons_trailing = assets.list("icons/").expect("list icons/");
        assert_eq!(icons_trailing, icons);

        let icons_leading = assets.list("/icons/").expect("list /icons/");
        assert_eq!(icons_leading, icons);

        assert!(
            assets
                .list("icon")
                .expect("list partial segment")
                .is_empty(),
            "partial segment prefix must not match icons/"
        );
        assert!(
            assets
                .list("fonts")
                .expect("list unknown prefix")
                .is_empty(),
            "unknown prefix must return empty list"
        );
    }

    #[test]
    fn returns_none_for_unknown_asset_paths() {
        let assets = OrbynAssets;
        assert!(assets.load("icons/does-not-exist.svg").unwrap().is_none());
        assert!(assets.load("providers/unknown.svg").unwrap().is_none());
        assert!(assets.load("../etc/passwd").unwrap().is_none());
    }
}
