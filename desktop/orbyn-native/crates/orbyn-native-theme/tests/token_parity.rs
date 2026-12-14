//! Black-box parity tests asserting 100% alignment between `orbyn-native-theme`
//! and `desktop/orbyn-native/tokens/native-tokens.json`.

use orbyn_native_theme::{
    BotFaceState, IconContract, LayoutTokens, MotionTokens, RgbaColor, ThemeColors, ThemeMode,
    ThemeTokens, TypographyTokens, parse_css_color,
};
use serde_json::Value;

const NATIVE_TOKENS_JSON: &str = include_str!("../../../tokens/native-tokens.json");

fn load_tokens_json() -> Value {
    serde_json::from_str(NATIVE_TOKENS_JSON).expect("native-tokens.json must be valid JSON")
}

fn assert_color_eq(actual: RgbaColor, css: &str, label: &str) {
    let expected = parse_css_color(css)
        .unwrap_or_else(|err| panic!("failed to parse {label} ({css:?}): {err}"));
    let eps = 1e-6;
    assert!(
        (actual.r - expected.r).abs() <= eps
            && (actual.g - expected.g).abs() <= eps
            && (actual.b - expected.b).abs() <= eps
            && (actual.a - expected.a).abs() <= eps,
        "color mismatch for {label}: actual={actual:?}, expected={expected:?} (css={css:?})"
    );
}

fn json_str<'a>(root: &'a Value, path: &[&str]) -> &'a str {
    let mut cur = root;
    for key in path {
        cur = cur
            .get(*key)
            .unwrap_or_else(|| panic!("missing JSON key {key:?} in path {path:?}"));
    }
    cur.as_str()
        .unwrap_or_else(|| panic!("expected string at {path:?}"))
}

fn json_f32(root: &Value, path: &[&str]) -> f32 {
    let mut cur = root;
    for key in path {
        cur = cur
            .get(*key)
            .unwrap_or_else(|| panic!("missing JSON key {key:?} in path {path:?}"));
    }
    cur.as_f64()
        .unwrap_or_else(|| panic!("expected number at {path:?}")) as f32
}

fn json_u32(root: &Value, path: &[&str]) -> u32 {
    let mut cur = root;
    for key in path {
        cur = cur
            .get(*key)
            .unwrap_or_else(|| panic!("missing JSON key {key:?} in path {path:?}"));
    }
    cur.as_u64()
        .unwrap_or_else(|| panic!("expected unsigned int at {path:?}")) as u32
}

fn json_bool(root: &Value, path: &[&str]) -> bool {
    let mut cur = root;
    for key in path {
        cur = cur
            .get(*key)
            .unwrap_or_else(|| panic!("missing JSON key {key:?} in path {path:?}"));
    }
    cur.as_bool()
        .unwrap_or_else(|| panic!("expected bool at {path:?}"))
}

#[test]
fn meta_fonts_match_native_tokens_json() {
    let json = load_tokens_json();
    let typo = TypographyTokens::default();
    assert_eq!(typo.ui_font, json_str(&json, &["meta", "fonts", "ui"]));
    assert_eq!(typo.mono_font, json_str(&json, &["meta", "fonts", "mono"]));
    assert_eq!(
        typo.mono_ligatures,
        json_bool(&json, &["meta", "fonts", "monoLigatures"])
    );
}

#[test]
fn meta_pill_style_and_icon_contract_match_native_tokens_json() {
    let json = load_tokens_json();
    let tokens = ThemeTokens::for_mode(ThemeMode::Dark);
    let icon = IconContract::default();
    assert_eq!(tokens.icon_contract, icon);
    assert_eq!(tokens.pill_style, json_str(&json, &["meta", "pillStyle"]));
    assert_eq!(
        icon.stroke_width_px,
        json_f32(&json, &["meta", "iconContract", "strokeWidthPx"])
    );
    assert_eq!(
        icon.style,
        json_str(&json, &["meta", "iconContract", "style"])
    );
}

#[test]
fn all_theme_palettes_and_shadows_match_native_tokens_json() {
    let json = load_tokens_json();

    for mode in ThemeMode::ALL {
        let id = mode.id();
        let colors = ThemeColors::for_mode(mode);

        // Surfaces
        assert_color_eq(
            colors.surfaces.bg,
            json_str(&json, &["themes", id, "surfaces", "bg"]),
            &format!("{id}.surfaces.bg"),
        );
        assert_color_eq(
            colors.surfaces.main,
            json_str(&json, &["themes", id, "surfaces", "main"]),
            &format!("{id}.surfaces.main"),
        );
        assert_color_eq(
            colors.surfaces.raise,
            json_str(&json, &["themes", id, "surfaces", "raise"]),
            &format!("{id}.surfaces.raise"),
        );
        assert_color_eq(
            colors.surfaces.popover,
            json_str(&json, &["themes", id, "surfaces", "popover"]),
            &format!("{id}.surfaces.popover"),
        );
        assert_color_eq(
            colors.surfaces.sel,
            json_str(&json, &["themes", id, "surfaces", "sel"]),
            &format!("{id}.surfaces.sel"),
        );
        assert_color_eq(
            colors.surfaces.hover,
            json_str(&json, &["themes", id, "surfaces", "hover"]),
            &format!("{id}.surfaces.hover"),
        );

        // Borders
        assert_color_eq(
            colors.borders.line,
            json_str(&json, &["themes", id, "borders", "line"]),
            &format!("{id}.borders.line"),
        );
        assert_color_eq(
            colors.borders.line2,
            json_str(&json, &["themes", id, "borders", "line2"]),
            &format!("{id}.borders.line2"),
        );

        // Text
        assert_color_eq(
            colors.text.t1,
            json_str(&json, &["themes", id, "text", "t1"]),
            &format!("{id}.text.t1"),
        );
        assert_color_eq(
            colors.text.t2,
            json_str(&json, &["themes", id, "text", "t2"]),
            &format!("{id}.text.t2"),
        );
        assert_color_eq(
            colors.text.t3,
            json_str(&json, &["themes", id, "text", "t3"]),
            &format!("{id}.text.t3"),
        );
        assert_color_eq(
            colors.text.t4,
            json_str(&json, &["themes", id, "text", "t4"]),
            &format!("{id}.text.t4"),
        );

        // Button
        assert_color_eq(
            colors.button.btn,
            json_str(&json, &["themes", id, "button", "btn"]),
            &format!("{id}.button.btn"),
        );
        assert_color_eq(
            colors.button.btnt,
            json_str(&json, &["themes", id, "button", "btnt"]),
            &format!("{id}.button.btnt"),
        );

        // Semantic
        assert_color_eq(
            colors.semantic.accent,
            json_str(&json, &["themes", id, "semantic", "accent"]),
            &format!("{id}.semantic.accent"),
        );
        assert_color_eq(
            colors.semantic.accent_bg,
            json_str(&json, &["themes", id, "semantic", "accentBg"]),
            &format!("{id}.semantic.accentBg"),
        );
        assert_color_eq(
            colors.semantic.green,
            json_str(&json, &["themes", id, "semantic", "green"]),
            &format!("{id}.semantic.green"),
        );
        assert_color_eq(
            colors.semantic.green_bg,
            json_str(&json, &["themes", id, "semantic", "greenBg"]),
            &format!("{id}.semantic.greenBg"),
        );
        assert_color_eq(
            colors.semantic.amber,
            json_str(&json, &["themes", id, "semantic", "amber"]),
            &format!("{id}.semantic.amber"),
        );
        assert_color_eq(
            colors.semantic.amber_bg,
            json_str(&json, &["themes", id, "semantic", "amberBg"]),
            &format!("{id}.semantic.amberBg"),
        );
        assert_color_eq(
            colors.semantic.red,
            json_str(&json, &["themes", id, "semantic", "red"]),
            &format!("{id}.semantic.red"),
        );
        assert_color_eq(
            colors.semantic.red_bg,
            json_str(&json, &["themes", id, "semantic", "redBg"]),
            &format!("{id}.semantic.redBg"),
        );
        assert_color_eq(
            colors.semantic.purple,
            json_str(&json, &["themes", id, "semantic", "purple"]),
            &format!("{id}.semantic.purple"),
        );
        assert_color_eq(
            colors.semantic.purple_bg,
            json_str(&json, &["themes", id, "semantic", "purpleBg"]),
            &format!("{id}.semantic.purpleBg"),
        );

        // Roles
        assert_color_eq(
            colors.roles.chief,
            json_str(&json, &["themes", id, "roles", "chief"]),
            &format!("{id}.roles.chief"),
        );
        assert_color_eq(
            colors.roles.builder,
            json_str(&json, &["themes", id, "roles", "builder"]),
            &format!("{id}.roles.builder"),
        );
        assert_color_eq(
            colors.roles.reviewer,
            json_str(&json, &["themes", id, "roles", "reviewer"]),
            &format!("{id}.roles.reviewer"),
        );
        assert_color_eq(
            colors.roles.researcher,
            json_str(&json, &["themes", id, "roles", "researcher"]),
            &format!("{id}.roles.researcher"),
        );

        // Shadows
        assert_eq!(
            colors.shadows.popover,
            json_str(&json, &["themes", id, "shadows", "popover"])
        );
        assert_eq!(
            colors.shadows.sheet,
            json_str(&json, &["themes", id, "shadows", "sheet"])
        );
        assert_eq!(
            colors.shadows.card,
            json_str(&json, &["themes", id, "shadows", "card"])
        );

        // Convenience fields stay synced with structured groups
        assert_eq!(colors.canvas, colors.surfaces.main);
        assert_eq!(colors.surface, colors.surfaces.bg);
        assert_eq!(colors.elevated, colors.surfaces.popover);
        assert_eq!(colors.border, colors.borders.line);
        assert_eq!(colors.border_strong, colors.borders.line2);
        assert_eq!(colors.ink, colors.text.t1);
        assert_eq!(colors.ink_muted, colors.text.t3);
        assert_eq!(colors.accent, colors.button.btn);
        assert_eq!(colors.on_accent, colors.button.btnt);
        assert_eq!(colors.success, colors.semantic.green);
        assert_eq!(colors.warning, colors.semantic.amber);
        assert_eq!(colors.danger, colors.semantic.red);
        assert_eq!(colors.hover, colors.surfaces.hover);
        assert_eq!(colors.active, colors.surfaces.sel);
        assert_eq!(colors.bot.chief, colors.roles.chief);
        assert_eq!(colors.bot.build, colors.roles.builder);
        assert_eq!(colors.bot.review, colors.roles.reviewer);
        assert_eq!(colors.bot.research, colors.roles.researcher);
    }
}

#[test]
fn layout_tokens_match_native_tokens_json() {
    let json = load_tokens_json();
    let tokens = ThemeTokens::for_mode(ThemeMode::Dark);
    let layout = LayoutTokens::default();
    assert_eq!(tokens.layout, layout);
    assert_eq!(tokens.radii, layout.radii);
    assert_eq!(tokens.spacing, layout.spacing);
    assert_eq!(tokens.pane_sizes, layout.pane_sizes);

    let json_radii: Vec<f32> = json["layout"]["radii"]
        .as_array()
        .expect("layout.radii array")
        .iter()
        .map(|v| v.as_f64().expect("radius number") as f32)
        .collect();
    assert_eq!(layout.radii.as_array().as_slice(), json_radii.as_slice());
    assert_eq!(
        layout.composer_radius,
        json_f32(&json, &["layout", "composerRadius"])
    );
    assert_eq!(
        layout.menu_radius,
        json_f32(&json, &["layout", "menuRadius"])
    );
    assert_eq!(
        layout.card_radius,
        json_f32(&json, &["layout", "cardRadius"])
    );
    assert_eq!(
        layout.pill_radius,
        json_f32(&json, &["layout", "pillRadius"])
    );

    assert_eq!(
        layout.spacing.base,
        json_f32(&json, &["layout", "spacing", "base"])
    );
    assert_eq!(
        layout.spacing.xs,
        json_f32(&json, &["layout", "spacing", "xs"])
    );
    assert_eq!(
        layout.spacing.sm,
        json_f32(&json, &["layout", "spacing", "sm"])
    );
    assert_eq!(
        layout.spacing.md,
        json_f32(&json, &["layout", "spacing", "md"])
    );
    assert_eq!(
        layout.spacing.lg,
        json_f32(&json, &["layout", "spacing", "lg"])
    );
    assert_eq!(
        layout.spacing.xl,
        json_f32(&json, &["layout", "spacing", "xl"])
    );
    assert_eq!(
        layout.spacing.xxl,
        json_f32(&json, &["layout", "spacing", "xxl"])
    );
    assert_eq!(
        layout.spacing.titlebar_height,
        json_f32(&json, &["platform", "macos", "titlebarHeight"])
    );
    assert_eq!(
        layout.spacing.sidebar_width,
        json_f32(&json, &["layout", "paneSizes", "sidebarWidth"])
    );

    assert_eq!(
        layout.pane_sizes.sidebar_width,
        json_f32(&json, &["layout", "paneSizes", "sidebarWidth"])
    );
    assert_eq!(
        layout.pane_sizes.inspector_width,
        json_f32(&json, &["layout", "paneSizes", "inspectorWidth"])
    );
    assert_eq!(
        layout.pane_sizes.tray_width,
        json_f32(&json, &["layout", "paneSizes", "trayWidth"])
    );
    assert_eq!(
        layout.pane_sizes.mobile_max_width,
        json_f32(&json, &["layout", "paneSizes", "mobileMaxWidth"])
    );
}

#[test]
fn motion_tokens_match_native_tokens_json() {
    let json = load_tokens_json();
    let tokens = ThemeTokens::for_mode(ThemeMode::Dark);
    let motion = MotionTokens::default();
    assert_eq!(tokens.motion, motion);

    assert_eq!(motion.fps_target, json_u32(&json, &["motion", "fpsTarget"]));

    for (name, spring) in [
        ("snappy", motion.snappy),
        ("drawer", motion.drawer),
        ("handoff", motion.handoff),
    ] {
        assert_eq!(
            spring.stiffness,
            json_f32(&json, &["motion", "springs", name, "stiffness"])
        );
        assert_eq!(
            spring.damping,
            json_f32(&json, &["motion", "springs", name, "damping"])
        );
        assert_eq!(
            spring.mass,
            json_f32(&json, &["motion", "springs", name, "mass"])
        );
    }

    assert_eq!(
        motion.reduce_motion.duration_ms,
        json_u32(&json, &["motion", "reduceMotion", "durationMs"])
    );
    assert_eq!(
        motion.reduce_motion.easing,
        json_str(&json, &["motion", "reduceMotion", "easing"])
    );
    assert_eq!(
        motion.reduce_motion.disable_translation,
        json_bool(&json, &["motion", "reduceMotion", "disableTranslation"])
    );
}

#[test]
fn bot_faces_match_native_tokens_json() {
    let json = load_tokens_json();
    let faces_obj = json["botFaces"]
        .as_object()
        .expect("botFaces must be an object");
    assert_eq!(faces_obj.len(), BotFaceState::ALL.len());

    for state in BotFaceState::ALL {
        let id = state.id();
        let spec = state.spec();
        assert_eq!(spec.label, json_str(&json, &["botFaces", id, "label"]));
        assert_eq!(spec.role, json_str(&json, &["botFaces", id, "role"]));
        assert_eq!(
            spec.animation,
            json_str(&json, &["botFaces", id, "animation"])
        );
        assert_eq!(
            spec.duration_ms,
            json_u32(&json, &["botFaces", id, "durationMs"])
        );
        let props: Vec<&str> = json["botFaces"][id]["gpuProperties"]
            .as_array()
            .expect("gpuProperties array")
            .iter()
            .map(|v| v.as_str().expect("gpuProperty string"))
            .collect();
        assert_eq!(spec.gpu_properties, props.as_slice());
        assert_eq!(
            spec.ring_token,
            json_str(&json, &["botFaces", id, "ringToken"])
        );
        assert_eq!(
            spec.accent_token,
            json_str(&json, &["botFaces", id, "accentToken"])
        );
    }
}
