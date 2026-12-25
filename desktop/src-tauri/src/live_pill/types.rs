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
            screen_capture_excluded: false,
            anti_self_click_installed: false,
        }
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
