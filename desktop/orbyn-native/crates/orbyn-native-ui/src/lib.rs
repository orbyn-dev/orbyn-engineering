//! GPUI 120fps component kit, spring motion engine, animated `BotFace`, and `TeamCollabStrip`
//! for Orbyn Native.

pub mod bot_face;
pub mod components;
pub mod markdown;
pub mod motion;
pub mod team_collab_strip;
pub mod terminal;
pub mod theme_context;

pub use bot_face::{BotExpression, BotFace, BotRole, BotRolePalette};
pub use components::{
    ButtonPalette, ButtonSize, ButtonVariant, CommandItem, CommandPalette, ContextMenu,
    ContextMenuItem, ContextMenuSection, DisclosureRow, KEYBOARD_LARGE_STEP_PX, KEYBOARD_STEP_PX,
    MeterTone, NativeSelect, OrbynButton, PaneSplitter, ProviderBadge, ProviderKind, ProviderLogo,
    SegmentOption, SegmentedControl, SelectOption, SplitAxis, SplitterState, StatusPill,
    StatusTone, TextInput, TextInputBuffer, TextInputEvent, TextInputState, Toast, ToastStack,
    ToastTone, ToggleSwitch, UsageMeter, clamp_percent, fuzzy_filter_commands,
    resolve_selected_label, resolved_chevron_angle_rad, selected_option_index, tone_for_percent,
};
pub use motion::{
    BotFaceFrame, ReduceMotionFade, SpringDynamics, SpringPreset, SpringTrack,
    evaluate_bot_face_frame,
};
pub use team_collab_strip::{CollabMember, HandoffArc, TeamCollabStrip};
pub use theme_context::{
    OrbynThemeContext, SemanticTints, semantic_tints, to_gpui_hsla, to_gpui_rgba,
};
