//! Computer use plugin configuration, app consent, permissions, overlay, and history contracts.

pub mod protected_apps;

pub use protected_apps::{is_protected_app, is_protected_credential_app};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Tag written to `kCGEventSourceUserData` (field 42) on every synthetic `CGEvent` posted by
/// Orbyn (`"ORBYNSYN"` in ASCII) so safety monitors and the live pill ignore agent input.
pub const ORBYN_SYNTHETIC_EVENT_TAG: i64 = 0x4F52_4259_4E53_594E;

/// Canonical macOS bundle identifier for the privileged `Orbyn Computer Use.app` helper.
pub const COMPUTER_HELPER_BUNDLE_ID: &str = "com.kinqsradio.orbyn.computer-use";

/// Maximum interval between two `Esc` presses to trigger a double-`Esc` panic abort.
pub const DOUBLE_ESC_WINDOW_MS: u64 = 1_000;

wire_enum! {
#[derive(Default)]
pub enum ComputerMode {
    #[default]
    Off,
    GuideOnly,
    Controlled,
}
}

wire! {
pub struct ComputerUseConfig {
    pub enabled: bool,
    pub mode: ComputerMode,
    pub pointer_pause: bool,
    pub double_esc_abort: bool,
}
}

impl Default for ComputerUseConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: ComputerMode::Off,
            pointer_pause: true,
            double_esc_abort: true,
        }
    }
}

wire_enum! {
pub enum AppConsentDecision {
    AllowOnce,
    AlwaysAllow,
    Deny,
}
}

wire! {
pub struct AppConsentGrant {
    pub app_id: String,
    pub bundle_or_aumid: String,
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub icon_data_url: Option<String>,
    pub decision: AppConsentDecision,
    pub updated_at: String,
}
}

wire! {
pub struct UpsertAppConsentGrantRequest {
    pub app_id: String,
    pub bundle_or_aumid: String,
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub icon_data_url: Option<String>,
    pub decision: AppConsentDecision,
}
}

wire! {
pub struct SystemPermissionStatus {
    pub accessibility: bool,
    pub screen_recording: bool,
    pub microphone: bool,
    pub platform: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub helper_running: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub helper_bundle_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub helper_bundle_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub helper_installed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub ad_hoc_signed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub screen_recording_requires_relaunch: Option<bool>,
}
}

wire! {
pub struct OverlayPoint {
    pub x: f64,
    pub y: f64,
}
}

wire! {
pub struct OverlayRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
}

wire! {
pub struct OverlayLandmark {
    pub id: u32,
    pub rect: OverlayRect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub label: Option<String>,
}
}

wire! {
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DesktopOverlayCommand {
    Mark {
        rect: OverlayRect,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        label: Option<String>,
    },
    Circle {
        x: f64,
        y: f64,
        radius: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        label: Option<String>,
    },
    Arrow {
        from: OverlayPoint,
        to: OverlayPoint,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        label: Option<String>,
    },
    Landmarks {
        items: Vec<OverlayLandmark>,
    },
    AnswerCard {
        x: f64,
        y: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        title: Option<String>,
        body: String,
    },
    PreClickRipple {
        x: f64,
        y: f64,
    },
    Clear,
}
}

wire! {
pub struct ComputerHistoryEntry {
    pub id: String,
    pub timestamp: String,
    pub actor: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub app_id: Option<String>,
    pub action: String,
    pub target: String,
    pub decision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub thread_id: Option<String>,
}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computer_use_config_defaults() {
        let cfg = ComputerUseConfig::default();
        assert!(!cfg.enabled);
        assert_eq!(cfg.mode, ComputerMode::Off);
        assert!(cfg.pointer_pause);
        assert!(cfg.double_esc_abort);
    }

    #[test]
    fn computer_types_round_trip() {
        let cfg = ComputerUseConfig {
            enabled: true,
            mode: ComputerMode::Controlled,
            pointer_pause: false,
            double_esc_abort: true,
        };
        let encoded = serde_json::to_string(&cfg).unwrap();
        let decoded: ComputerUseConfig = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, cfg);

        let grant = AppConsentGrant {
            app_id: "com.apple.Safari".into(),
            bundle_or_aumid: "com.apple.Safari".into(),
            display_name: "Safari".into(),
            icon_data_url: Some("data:image/png;base64,AAA".into()),
            decision: AppConsentDecision::AlwaysAllow,
            updated_at: "2026-12-16T00:00:00Z".into(),
        };
        let encoded = serde_json::to_string(&grant).unwrap();
        let decoded: AppConsentGrant = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, grant);

        let upsert = UpsertAppConsentGrantRequest {
            app_id: "com.apple.Safari".into(),
            bundle_or_aumid: "com.apple.Safari".into(),
            display_name: "Safari".into(),
            icon_data_url: None,
            decision: AppConsentDecision::AllowOnce,
        };
        let encoded = serde_json::to_string(&upsert).unwrap();
        assert!(!encoded.contains("icon_data_url"));
        let decoded: UpsertAppConsentGrantRequest = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, upsert);

        let perms = SystemPermissionStatus {
            accessibility: true,
            screen_recording: false,
            microphone: true,
            platform: "macos".into(),
            detail: Some("Screen recording requires restart".into()),
            helper_running: Some(true),
            helper_bundle_id: Some(COMPUTER_HELPER_BUNDLE_ID.into()),
            helper_bundle_path: Some("/Applications/Orbyn Computer Use.app".into()),
            helper_installed: Some(true),
            ad_hoc_signed: Some(false),
            screen_recording_requires_relaunch: Some(true),
        };
        let encoded = serde_json::to_string(&perms).unwrap();
        let decoded: SystemPermissionStatus = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, perms);

        let minimal: SystemPermissionStatus = serde_json::from_str(
            r#"{"accessibility":false,"screen_recording":false,"microphone":false,"platform":"linux"}"#,
        )
        .unwrap();
        assert!(minimal.helper_running.is_none());
        assert!(minimal.helper_installed.is_none());

        let history = ComputerHistoryEntry {
            id: "hist_1".into(),
            timestamp: "2026-12-16T00:00:00Z".into(),
            actor: "agent".into(),
            app_id: Some("com.apple.Safari".into()),
            action: "click".into(),
            target: "Submit".into(),
            decision: "always_allow".into(),
            thread_id: None,
        };
        let encoded = serde_json::to_string(&history).unwrap();
        assert!(!encoded.contains("thread_id"));
        let decoded: ComputerHistoryEntry = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, history);
    }

    #[test]
    fn desktop_overlay_command_tagged_variants_round_trip() {
        let point = OverlayPoint { x: 12.5, y: 34.5 };
        let point_json = serde_json::to_string(&point).unwrap();
        assert_eq!(
            serde_json::from_str::<OverlayPoint>(&point_json).unwrap(),
            point
        );

        let rect = OverlayRect {
            x: 10.0,
            y: 20.0,
            width: 100.0,
            height: 40.0,
        };
        let rect_json = serde_json::to_string(&rect).unwrap();
        assert_eq!(
            serde_json::from_str::<OverlayRect>(&rect_json).unwrap(),
            rect
        );

        let landmark_without_label = OverlayLandmark {
            id: 7,
            rect: rect.clone(),
            label: None,
        };
        let landmark_val = serde_json::to_value(&landmark_without_label).unwrap();
        assert!(landmark_val.get("label").is_none());
        assert_eq!(
            serde_json::from_value::<OverlayLandmark>(landmark_val).unwrap(),
            landmark_without_label
        );

        let cases = [
            (
                DesktopOverlayCommand::Mark {
                    rect,
                    label: Some("Save".into()),
                },
                "mark",
            ),
            (
                DesktopOverlayCommand::Circle {
                    x: 120.0,
                    y: 80.0,
                    radius: 28.0,
                    label: Some("Click here".into()),
                },
                "circle",
            ),
            (
                DesktopOverlayCommand::Arrow {
                    from: OverlayPoint { x: 0.0, y: 0.0 },
                    to: OverlayPoint { x: 50.0, y: 50.0 },
                    label: None,
                },
                "arrow",
            ),
            (
                DesktopOverlayCommand::Landmarks {
                    items: vec![OverlayLandmark {
                        id: 1,
                        rect: OverlayRect {
                            x: 12.5,
                            y: 34.5,
                            width: 80.0,
                            height: 24.0,
                        },
                        label: Some("Submit".into()),
                    }],
                },
                "landmarks",
            ),
            (
                DesktopOverlayCommand::AnswerCard {
                    x: 240.0,
                    y: 160.0,
                    title: Some("Step 1".into()),
                    body: "Open Preferences to continue.".into(),
                },
                "answer_card",
            ),
            (
                DesktopOverlayCommand::PreClickRipple { x: 42.0, y: 84.0 },
                "pre_click_ripple",
            ),
            (DesktopOverlayCommand::Clear, "clear"),
        ];

        for (cmd, expected_kind) in cases {
            let val = serde_json::to_value(&cmd).unwrap();
            assert_eq!(val["kind"], expected_kind);
            if matches!(cmd, DesktopOverlayCommand::Arrow { label: None, .. }) {
                assert!(val.get("label").is_none());
            }
            let decoded: DesktopOverlayCommand = serde_json::from_value(val).unwrap();
            assert_eq!(decoded, cmd);
        }
    }

    #[test]
    fn empty_object_fails_required_field_deserialization() {
        assert!(serde_json::from_str::<ComputerUseConfig>("{}").is_err());
        assert!(serde_json::from_str::<UpsertAppConsentGrantRequest>("{}").is_err());
    }
}
