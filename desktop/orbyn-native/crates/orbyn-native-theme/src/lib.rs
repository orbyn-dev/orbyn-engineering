//! Orbyn Native design tokens, Light/Dark/Dim palettes, typography, layout
//! geometry, bot face specs, and 120fps spring physics solver.

pub mod bot_faces;
pub mod color;
pub mod layout;
pub mod palette;
pub mod spring;
pub mod tokens;

pub use bot_faces::{BOT_FACE_SPECS, BotFaceSpec, BotFaceState, bot_face_spec};
pub use color::{ColorParseError, RgbaColor, parse_css_color};
pub use layout::{LayoutTokens, PaneSizes, RadiusScale, SpacingScale};
pub use palette::{
    BorderColors, BotStateColors, ButtonColors, RoleColors, SemanticColors, ShadowTokens,
    SurfaceColors, TextColors, ThemeColors,
};
pub use spring::{MotionTokens, ReduceMotionConfig, SpringConfig, SpringState};
pub use tokens::{IconContract, ThemeMode, ThemeTokens, TypographyTokens};
