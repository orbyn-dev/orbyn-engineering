//! Typed IPC payloads and state snapshots for the always-on-top `live-pill` window.

use serde::{Deserialize, Deserializer, Serialize};

/// Preserves explicit JSON `null` as `Some(None)` for tri-state patch fields while omitted keys
/// stay `None` (skipped during re-serialization).
fn deserialize_some<'de, T, D>(deserializer: D) -> Result<Option<T>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

/// Compact vs expanded visual modes of the floating pill.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LivePillMode {
    #[default]
    Ready,
    Voice,
    Approval,
}

/// Optional payload accepted by `live_pill_show` and `live_pill_toggle`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct LivePillShowOptions {
    pub mode: Option<LivePillMode>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    /// Explicitly activates keyboard focus when `Some(true)`, or releases it when `Some(false)`.
    /// Omitted / `None` preserves default non-activating display.
    #[serde(default)]
    pub focus: Option<bool>,
}

/// Bounds update accepted by `live_pill_set_bounds`.
#[derive(Debug, Clone, Deserialize)]
pub struct LivePillBoundsInput {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: f64,
    pub height: f64,
}

/// Serializable state snapshot returned by `live_pill_*` commands and emitted on `live-pill://state`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LivePillStateSnapshot {
    pub visible: bool,
    pub mode: LivePillMode,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub non_activating: bool,
    #[serde(default)]
    pub keyboard_focused: bool,
    pub screen_capture_excluded: bool,
    pub anti_self_click_installed: bool,
}

impl Default for LivePillStateSnapshot {
    fn default() -> Self {
        let (width, height) = super::preset_size_for_mode(LivePillMode::Ready);
        Self {
            visible: false,
            mode: LivePillMode::Ready,
            x: 0.0,
            y: super::TOP_MARGIN_PX,
            width,
            height,
            non_activating: false,
            keyboard_focused: false,
            screen_capture_excluded: false,
            anti_self_click_installed: false,
        }
    }
}

/// Focus transition chosen when showing the pill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShowFocusAction {
    KeepNonActivating,
    ActivateKeyboardFocus,
    KeepKeyboardFocus,
    RestoreNonActivating,
}

/// Focus release policy for a `LivePillAction`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusRelease {
    Keep,
    ReleaseWithoutRestore,
    ReleaseAndRestorePrevious,
}

/// Tracks explicit keyboard activation of `live-pill` and any previously focused native handle
/// so Escape, dismiss, or blur restores non-activating mode and prior focus cleanly.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct KeyboardFocusState {
    focused: bool,
    previous_target: Option<isize>,
    previous_non_activating: bool,
}

impl KeyboardFocusState {
    pub fn is_focused(&self) -> bool {
        self.focused
    }

    pub fn enter(&mut self, previous_target: Option<isize>, non_activating: bool) -> bool {
        let changed = !self.focused;
        if !self.focused {
            self.previous_target = previous_target.filter(|handle| *handle != 0);
            self.previous_non_activating = non_activating;
            self.focused = true;
        }
        changed
    }

    pub fn leave(&mut self) -> (bool, Option<isize>, bool) {
        let was = std::mem::replace(&mut self.focused, false);
        let non_act = std::mem::replace(&mut self.previous_non_activating, false);
        (was, self.previous_target.take(), non_act)
    }

    pub fn action_for_show(&self, request_focus: Option<bool>) -> ShowFocusAction {
        match (self.focused, request_focus) {
            (_, Some(true)) => ShowFocusAction::ActivateKeyboardFocus,
            (true, Some(false)) => ShowFocusAction::RestoreNonActivating,
            (true, None) => ShowFocusAction::KeepKeyboardFocus,
            (false, None | Some(false)) => ShowFocusAction::KeepNonActivating,
        }
    }

    /// Avoids re-applying non-activating style flags when already focused and staying focused.
    pub fn should_skip_non_activating_config(&self, action: ShowFocusAction) -> bool {
        use ShowFocusAction::{ActivateKeyboardFocus, KeepKeyboardFocus};
        self.focused && matches!(action, ActivateKeyboardFocus | KeepKeyboardFocus)
    }
}

/// Returns the native window handle to restore, or `None` when focus was not active, restoration
/// was not requested, or no prior handle was captured (never hijacking external focus to `"main"`).
pub fn resolve_restore_target(
    was_focused: bool,
    restore_previous: bool,
    previous_target: Option<isize>,
) -> Option<isize> {
    if was_focused && restore_previous {
        previous_target.filter(|handle| *handle != 0)
    } else {
        None
    }
}

/// Returns how a pill action should update explicit keyboard focus.
/// `DockInApp` releases focus without restoring the prior external app so `"main"` keeps focus.
pub fn focus_release_for_action(action: &LivePillAction) -> FocusRelease {
    match action {
        LivePillAction::DockInApp => FocusRelease::ReleaseWithoutRestore,
        LivePillAction::ReleaseFocus
        | LivePillAction::Dismiss
        | LivePillAction::ComputerPanicStop
        | LivePillAction::ApprovalDecide { .. } => FocusRelease::ReleaseAndRestorePrevious,
        _ => FocusRelease::Keep,
    }
}

/// Logical monitor rectangle used for top-center placement and resize clamping.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogicalBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Consent decision submitted from the floating pill to `"main"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LivePillApprovalDecision {
    Reject,
    AllowOnce,
    AlwaysAllow,
}

/// Strictly typed action sent from `"live-pill"` to `"main"` via `live_pill_action`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LivePillAction {
    VoiceStart,
    VoiceEnd,
    VoiceToggleMute {
        muted: bool,
    },
    SpeakerToggleMute {
        muted: bool,
    },
    DockInApp,
    Dismiss,
    ReleaseFocus,
    ControlComputer,
    ComputerPause,
    ComputerResume,
    ComputerPanicStop,
    ApprovalDecide {
        #[serde(alias = "approvalId")]
        approval_id: String,
        decision: LivePillApprovalDecision,
        #[serde(default, alias = "appId")]
        app_id: Option<String>,
        #[serde(default, alias = "bundleOrAumid")]
        bundle_or_aumid: Option<String>,
        #[serde(default, alias = "displayName")]
        display_name: Option<String>,
    },
}

/// Pending Computer Use approval item synchronized from `"main"` to `"live-pill"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LivePillApprovalPayload {
    pub id: String,
    pub app_name: String,
    #[serde(default)]
    pub app_id: Option<String>,
    #[serde(default)]
    pub bundle_or_aumid: Option<String>,
    pub action_summary: String,
    #[serde(default)]
    pub risk_level: Option<String>,
}

/// Strictly typed state patch pushed from `"main"` to `"live-pill"` via `live_pill_sync`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LivePillSyncPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<LivePillMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcut: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_phase: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_muted: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker_muted: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_elapsed_sec: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_caption: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vad_active: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_level: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub computer_active: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub computer_paused: Option<bool>,
    #[serde(
        default,
        deserialize_with = "deserialize_some",
        skip_serializing_if = "Option::is_none"
    )]
    pub computer_app_name: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_some",
        skip_serializing_if = "Option::is_none"
    )]
    pub pause_reason: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_some",
        skip_serializing_if = "Option::is_none"
    )]
    pub pending_approval: Option<Option<LivePillApprovalPayload>>,
    #[serde(
        default,
        deserialize_with = "deserialize_some",
        skip_serializing_if = "Option::is_none"
    )]
    pub decision_error: Option<Option<String>>,
}
