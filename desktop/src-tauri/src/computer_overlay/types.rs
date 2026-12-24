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

/// Logical bounds of a target display/monitor in desktop coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OverlayDisplayBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl OverlayDisplayBounds {
    /// Returns true when all coordinates are finite and dimensions are positive.
    pub fn is_valid(&self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width > 0.0
            && self.height > 0.0
    }

    /// Returns true when desktop point `pt` falls inside this display's bounds.
    pub fn contains(&self, pt: OverlayPoint) -> bool {
        pt.x >= self.x
            && pt.x < self.x + self.width
            && pt.y >= self.y
            && pt.y < self.y + self.height
    }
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
    Circle {
        x: f64,
        y: f64,
        radius: f64,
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
    AnswerCard {
        x: f64,
        y: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        body: String,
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

/// Maximum byte length accepted for an `AnswerCard` body.
pub const MAX_ANSWER_BODY_BYTES: usize = 1024;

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
            Self::Circle {
                x,
                y,
                radius,
                label,
            } => {
                if !(x.is_finite() && y.is_finite() && radius.is_finite() && *radius > 0.0) {
                    return Err("invalid_circle");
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
            Self::AnswerCard { x, y, title, body } => {
                if !(x.is_finite() && y.is_finite()) {
                    return Err("invalid_point");
                }
                validate_label(title.as_deref())?;
                if body.trim().is_empty() {
                    return Err("empty_answer_body");
                }
                if body.len() > MAX_ANSWER_BODY_BYTES {
                    return Err("answer_body_too_long");
                }
                Ok(())
            }
            Self::PreClickRipple { x, y } => (x.is_finite() && y.is_finite())
                .then_some(())
                .ok_or("invalid_point"),
            Self::Clear => Ok(()),
        }
    }

    /// Returns a representative desktop coordinate for multi-monitor selection.
    pub fn anchor_point(&self) -> Option<OverlayPoint> {
        match self {
            Self::Mark { rect, .. } => Some(OverlayPoint {
                x: rect.x + rect.width * 0.5,
                y: rect.y + rect.height * 0.5,
            }),
            Self::Circle { x, y, .. }
            | Self::AnswerCard { x, y, .. }
            | Self::PreClickRipple { x, y } => Some(OverlayPoint { x: *x, y: *y }),
            Self::Arrow { to, .. } => Some(*to),
            Self::Landmarks { items } => items.first().map(|item| OverlayPoint {
                x: item.rect.x + item.rect.width * 0.5,
                y: item.rect.y + item.rect.height * 0.5,
            }),
            Self::Clear => None,
        }
    }

    /// Translates all geometry coordinates by `(dx, dy)` (e.g. from desktop space into monitor-local space).
    pub fn translate(&self, dx: f64, dy: f64) -> Self {
        if dx == 0.0 && dy == 0.0 {
            return self.clone();
        }
        match self {
            Self::Mark { rect, label } => Self::Mark {
                rect: OverlayRect {
                    x: rect.x + dx,
                    y: rect.y + dy,
                    width: rect.width,
                    height: rect.height,
                },
                label: label.clone(),
            },
            Self::Circle {
                x,
                y,
                radius,
                label,
            } => Self::Circle {
                x: x + dx,
                y: y + dy,
                radius: *radius,
                label: label.clone(),
            },
            Self::Arrow { from, to, label } => Self::Arrow {
                from: OverlayPoint {
                    x: from.x + dx,
                    y: from.y + dy,
                },
                to: OverlayPoint {
                    x: to.x + dx,
                    y: to.y + dy,
                },
                label: label.clone(),
            },
            Self::Landmarks { items } => Self::Landmarks {
                items: items
                    .iter()
                    .map(|item| OverlayLandmark {
                        id: item.id,
                        rect: OverlayRect {
                            x: item.rect.x + dx,
                            y: item.rect.y + dy,
                            width: item.rect.width,
                            height: item.rect.height,
                        },
                        label: item.label.clone(),
                    })
                    .collect(),
            },
            Self::AnswerCard { x, y, title, body } => Self::AnswerCard {
                x: x + dx,
                y: y + dy,
                title: title.clone(),
                body: body.clone(),
            },
            Self::PreClickRipple { x, y } => Self::PreClickRipple {
                x: x + dx,
                y: y + dy,
            },
            Self::Clear => Self::Clear,
        }
    }

    /// Scales all geometry coordinates and sizes by `factor` (e.g. physical pixels to CSS pixels).
    pub fn scale(&self, factor: f64) -> Self {
        if !factor.is_finite() || factor <= 0.0 || (factor - 1.0).abs() < f64::EPSILON {
            return self.clone();
        }
        let sp = |p: &OverlayPoint| OverlayPoint {
            x: p.x * factor,
            y: p.y * factor,
        };
        let sr = |r: &OverlayRect| OverlayRect {
            x: r.x * factor,
            y: r.y * factor,
            width: r.width * factor,
            height: r.height * factor,
        };
        let mut out = self.clone();
        match &mut out {
            Self::Mark { rect, .. } => *rect = sr(rect),
            Self::Circle { x, y, radius, .. } => {
                *x *= factor;
                *y *= factor;
                *radius *= factor;
            }
            Self::Arrow { from, to, .. } => {
                *from = sp(from);
                *to = sp(to);
            }
            Self::Landmarks { items } => items.iter_mut().for_each(|i| i.rect = sr(&i.rect)),
            Self::AnswerCard { x, y, .. } | Self::PreClickRipple { x, y } => {
                *x *= factor;
                *y *= factor;
            }
            Self::Clear => {}
        }
        out
    }
}

/// Event payload emitted on `"computer:overlay_command"`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverlayCommandEvent {
    pub mode: OverlayMode,
    pub command: DesktopOverlayCommand,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<OverlayDisplayBounds>,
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
            DesktopOverlayCommand::Circle {
                x: 80.0,
                y: 90.0,
                radius: 24.0,
                label: Some("Focus".to_owned()),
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
            DesktopOverlayCommand::AnswerCard {
                x: 200.0,
                y: 120.0,
                title: Some("Tip".to_owned()),
                body: "Click the settings icon.".to_owned(),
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

        let bad_circle = DesktopOverlayCommand::Circle {
            x: 10.0,
            y: 20.0,
            radius: 0.0,
            label: None,
        };
        assert_eq!(bad_circle.validate(), Err("invalid_circle"));

        let empty_answer = DesktopOverlayCommand::AnswerCard {
            x: 10.0,
            y: 20.0,
            title: None,
            body: "   ".to_owned(),
        };
        assert_eq!(empty_answer.validate(), Err("empty_answer_body"));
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
