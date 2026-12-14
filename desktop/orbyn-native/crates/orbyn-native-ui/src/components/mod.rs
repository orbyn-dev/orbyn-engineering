//! Core GPUI 0.3.0 native component primitives for Orbyn Native (Phase 1B).

pub mod button;
pub mod command_palette;
pub mod context_menu;
pub mod disclosure;
pub mod pane_splitter;
pub mod provider_logo;
pub mod segmented;
pub mod select;
pub mod status_pill;
pub mod text_input;
pub mod toast;
pub mod toggle_switch;
pub mod usage_meter;

pub use button::{ButtonPalette, ButtonSize, ButtonVariant, OrbynButton};
pub use command_palette::{CommandItem, CommandPalette, fuzzy_filter_commands};
pub use context_menu::{ContextMenu, ContextMenuItem, ContextMenuSection};
pub use disclosure::{DisclosureRow, resolved_chevron_angle_rad};
pub use pane_splitter::{
    KEYBOARD_LARGE_STEP_PX, KEYBOARD_STEP_PX, PaneSplitter, SplitAxis, SplitterDrag, SplitterState,
};
pub use provider_logo::{ProviderBadge, ProviderKind, ProviderLogo};
pub use segmented::{SegmentOption, SegmentedControl, selected_option_index};
pub use select::{NativeSelect, SelectOption, resolve_selected_label};
pub use status_pill::{StatusPill, StatusTone};
pub use text_input::{TextInput, TextInputBuffer, TextInputEvent, TextInputState};
pub use toast::{Toast, ToastStack, ToastTone};
pub use toggle_switch::ToggleSwitch;
pub use usage_meter::{MeterTone, UsageMeter, clamp_percent, tone_for_percent};

/// Reads the installed [`crate::theme_context::OrbynThemeContext`] from `cx`, falling back
/// to `ThemeMode::Dark` when rendering in isolated previews or tests.
pub(crate) fn read_theme_or_default(cx: &gpui::App) -> crate::theme_context::OrbynThemeContext {
    cx.try_global::<crate::theme_context::OrbynThemeContext>()
        .cloned()
        .unwrap_or_else(|| {
            crate::theme_context::OrbynThemeContext::new(orbyn_native_theme::ThemeMode::Dark)
        })
}
