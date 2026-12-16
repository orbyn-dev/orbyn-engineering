//! Wire DTOs and geometry validation for the transparent desktop drawing overlay.
//!
//! Aligned with the Phase 0 `DesktopOverlayCommand` schema so `orbynd` / webview callers
//! can dispatch overlay annotations without translation.

use serde::{Deserialize, Serialize};

/// Logical screen rectangle in desktop coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OverlayRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl OverlayRect {
    /// Returns true when all coordinates are finite and dimensions are non-negative.
    pub fn is_valid(&self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width >= 0.0
            && self.height >= 0.0
    }
}

/// Logical screen point in desktop coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OverlayPoint {
    pub x: f64,
    pub y: f64,
}

impl OverlayPoint {
    /// Returns true when both coordinates are finite.
    pub fn is_valid(&self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

/// Indexed UI landmark box rendered on the overlay.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverlayLandmark {
    pub id: u32,
    pub rect: OverlayRect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Operating mode for the desktop drawing overlay.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayMode {
    /// Visual guidance only (no autonomous input injection).
    #[default]
    GuideOnly,
    /// Active Computer Use execution mode.
    Controlled,
}

/// Command sent to the click-through desktop drawing overlay.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DesktopOverlayCommand {
    Mark {
        rect: OverlayRect,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    Arrow {
        from: OverlayPoint,
        to: OverlayPoint,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    Landmarks {
        items: Vec<OverlayLandmark>,
    },
    PreClickRipple {
        x: f64,
        y: f64,
    },
    Clear,
}

/// Maximum number of landmarks accepted in a single `Landmarks` command.
pub const MAX_LANDMARKS: usize = 200;

/// Maximum byte length accepted for any overlay label.
pub const MAX_LABEL_BYTES: usize = 256;

fn validate_label(label: Option<&str>) -> Result<(), &'static str> {
    if label.is_some_and(|text| text.len() > MAX_LABEL_BYTES) {
        return Err("label_too_long");
    }
    Ok(())
}

impl DesktopOverlayCommand {
    /// Validates that all coordinates in the command are finite, well-formed, and within caps.
    pub fn validate(&self) -> Result<(), &'static str> {
        match self {
            Self::Mark { rect, label } => {
                if !rect.is_valid() {
                    return Err("invalid_rect");
                }
                validate_label(label.as_deref())
            }
            Self::Arrow { from, to, label } => {
                if !(from.is_valid() && to.is_valid()) {
                    return Err("invalid_point");
                }
                validate_label(label.as_deref())
            }
            Self::Landmarks { items } => {
                if items.len() > MAX_LANDMARKS {
                    return Err("too_many_landmarks");
                }
                for item in items {
                    if !item.rect.is_valid() {
                        return Err("invalid_landmark_rect");
                    }
                    validate_label(item.label.as_deref())?;
                }
                Ok(())
            }
            Self::PreClickRipple { x, y } => (x.is_finite() && y.is_finite())
                .then_some(())
                .ok_or("invalid_point"),
            Self::Clear => Ok(()),
        }
    }
}

/// Event payload emitted on `"computer:overlay_command"`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverlayCommandEvent {
    pub mode: OverlayMode,
    pub command: DesktopOverlayCommand,
}

/// Event payload emitted on `"computer:overlay_mode"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverlayModeEvent {
    pub mode: OverlayMode,
}

/// Serializable snapshot returned by `computer_overlay_state` and mutating commands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverlayStateSnapshot {
    pub mode: OverlayMode,
    pub visible: bool,
    pub active_commands: Vec<DesktopOverlayCommand>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_overlay_command_serde_round_trip() {
        let commands = vec![
            DesktopOverlayCommand::Mark {
                rect: OverlayRect {
                    x: 10.0,
                    y: 20.0,
                    width: 120.0,
                    height: 44.0,
                },
                label: Some("Submit".to_owned()),
            },
            DesktopOverlayCommand::Arrow {
                from: OverlayPoint { x: 10.0, y: 20.0 },
                to: OverlayPoint { x: 150.0, y: 220.0 },
                label: None,
            },
            DesktopOverlayCommand::Landmarks {
                items: vec![OverlayLandmark {
                    id: 1,
                    rect: OverlayRect {
                        x: 0.0,
                        y: 0.0,
                        width: 80.0,
                        height: 30.0,
                    },
                    label: Some("Search".to_owned()),
                }],
            },
            DesktopOverlayCommand::PreClickRipple { x: 42.5, y: 99.5 },
            DesktopOverlayCommand::Clear,
        ];

        for command in commands {
            let json = serde_json::to_string(&command).expect("serialize command");
            let parsed: DesktopOverlayCommand =
                serde_json::from_str(&json).expect("deserialize command");
            assert_eq!(parsed, command);
        }

        let clear_json = serde_json::to_value(&DesktopOverlayCommand::Clear).unwrap();
        assert_eq!(clear_json, serde_json::json!({ "kind": "clear" }));

        let ripple_json =
            serde_json::to_value(&DesktopOverlayCommand::PreClickRipple { x: 12.0, y: 34.0 })
                .unwrap();
        assert_eq!(
            ripple_json,
            serde_json::json!({ "kind": "pre_click_ripple", "x": 12.0, "y": 34.0 })
        );
    }

    #[test]
    fn rejects_non_finite_and_negative_geometry() {
        let bad_rect = DesktopOverlayCommand::Mark {
            rect: OverlayRect {
                x: 0.0,
                y: 0.0,
                width: -1.0,
                height: 10.0,
            },
            label: None,
        };
        assert_eq!(bad_rect.validate(), Err("invalid_rect"));

        let nan_ripple = DesktopOverlayCommand::PreClickRipple {
            x: f64::NAN,
            y: 5.0,
        };
        assert_eq!(nan_ripple.validate(), Err("invalid_point"));

        let inf_arrow = DesktopOverlayCommand::Arrow {
            from: OverlayPoint {
                x: 0.0,
                y: f64::INFINITY,
            },
            to: OverlayPoint { x: 1.0, y: 1.0 },
            label: None,
        };
        assert_eq!(inf_arrow.validate(), Err("invalid_point"));
    }

    #[test]
    fn enforces_landmark_and_label_caps() {
        let long_label = "a".repeat(MAX_LABEL_BYTES + 1);
        let bad_mark = DesktopOverlayCommand::Mark {
            rect: OverlayRect {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
            label: Some(long_label),
        };
        assert_eq!(bad_mark.validate(), Err("label_too_long"));

        let too_many = DesktopOverlayCommand::Landmarks {
            items: (0..=MAX_LANDMARKS as u32)
                .map(|id| OverlayLandmark {
                    id,
                    rect: OverlayRect {
                        x: 0.0,
                        y: 0.0,
                        width: 10.0,
                        height: 10.0,
                    },
                    label: None,
                })
                .collect(),
        };
        assert_eq!(too_many.validate(), Err("too_many_landmarks"));
    }
}
