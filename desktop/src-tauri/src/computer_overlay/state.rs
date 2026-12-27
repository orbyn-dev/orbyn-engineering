//! Pure Rust state machine for `DesktopDrawingOverlay`.
//!
//! Kept free of Tauri window handles so mode transitions, command retention, and `Clear`
//! dismissal behavior are 100% unit-tested on every OS.

use super::types::{
    DesktopOverlayCommand, OverlayDisplayBounds, OverlayMode, OverlayStateSnapshot,
};

/// Upper bound on retained overlay commands so burst dispatches cannot grow unboundedly.
const MAX_ACTIVE_COMMANDS: usize = 256;

/// Window-level action produced by applying a command to `OverlayModel`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayAction {
    /// Ensure the transparent click-through overlay is shown and emit the command.
    /// `switched_monitor` is true when moving from a different display cleared stale commands.
    ShowAndEmit { switched_monitor: bool },
    /// Emit `Clear` and immediately hide the overlay window.
    HideAndEmit,
}

/// In-memory model for the active desktop drawing overlay.
#[derive(Debug, Default, Clone)]
pub struct OverlayModel {
    mode: OverlayMode,
    visible: bool,
    active_display: Option<OverlayDisplayBounds>,
    active_scale: f64,
    active_commands: Vec<DesktopOverlayCommand>,
}

impl OverlayModel {
    pub fn set_mode(&mut self, mode: OverlayMode) -> OverlayStateSnapshot {
        self.mode = mode;
        self.snapshot()
    }

    #[cfg(test)]
    pub fn active_display(&self) -> Option<OverlayDisplayBounds> {
        self.active_display
    }

    /// Applies one overlay command in either `GuideOnly` or `Controlled` mode without
    /// changing the active display tracking.
    #[cfg(test)]
    pub fn apply(
        &mut self,
        command: DesktopOverlayCommand,
    ) -> Result<(OverlayAction, OverlayStateSnapshot), &'static str> {
        self.apply_on_display(command, None)
    }

    /// Applies one overlay command targeting `target_display`.
    ///
    /// When the overlay switches from a different monitor, stale retained commands from the
    /// previous monitor are cleared so they never render at mismatched coordinates.
    #[cfg(test)]
    pub fn apply_on_display(
        &mut self,
        command: DesktopOverlayCommand,
        target_display: Option<OverlayDisplayBounds>,
    ) -> Result<(OverlayAction, OverlayStateSnapshot), &'static str> {
        self.apply_on_display_scaled(command, target_display, 1.0)
    }

    /// Applies one overlay command targeting `target_display` with its display scale factor
    /// (used to convert physical virtual-desktop pixels into CSS coordinates on HiDPI Windows/Linux).
    pub fn apply_on_display_scaled(
        &mut self,
        command: DesktopOverlayCommand,
        target_display: Option<OverlayDisplayBounds>,
        scale_factor: f64,
    ) -> Result<(OverlayAction, OverlayStateSnapshot), &'static str> {
        command.validate()?;
        if matches!(command, DesktopOverlayCommand::Clear) {
            self.active_commands.clear();
            self.active_display = None;
            self.active_scale = 1.0;
            self.visible = false;
            return Ok((OverlayAction::HideAndEmit, self.snapshot()));
        }

        let mut switched_monitor = false;
        if let Some(next_display) = target_display
            && next_display.is_valid()
        {
            if let Some(prev_display) = self.active_display
                && prev_display != next_display
            {
                self.active_commands.clear();
                switched_monitor = true;
            }
            self.active_display = Some(next_display);
            self.active_scale = if scale_factor.is_finite() && scale_factor > 0.0 {
                scale_factor
            } else {
                1.0
            };
        }

        match command {
            DesktopOverlayCommand::Landmarks { .. } => {
                self.active_commands.retain(|existing| {
                    !matches!(existing, DesktopOverlayCommand::Landmarks { .. })
                });
                self.push_bounded(command);
                self.visible = true;
            }
            DesktopOverlayCommand::PreClickRipple { .. } => {
                // Transient visual effect: emit live without retaining in snapshot hydration.
                self.visible = true;
            }
            other => {
                self.push_bounded(other);
                self.visible = true;
            }
        }
        Ok((
            OverlayAction::ShowAndEmit { switched_monitor },
            self.snapshot(),
        ))
    }

    /// Clears all active annotations and marks the overlay hidden.
    pub fn clear(&mut self) -> OverlayStateSnapshot {
        self.active_commands.clear();
        self.active_display = None;
        self.active_scale = 1.0;
        self.visible = false;
        self.snapshot()
    }

    /// Returns a snapshot whose `active_commands` are translated into the active monitor's
    /// local coordinate space (matching `show_and_emit`) for cold webview hydration.
    pub fn snapshot(&self) -> OverlayStateSnapshot {
        let scale = if self.active_scale.is_finite() && self.active_scale > 0.0 {
            self.active_scale
        } else {
            1.0
        };
        let inv_scale = 1.0 / scale;
        let active_commands = match self.active_display {
            Some(bounds)
                if bounds.x != 0.0 || bounds.y != 0.0 || (scale - 1.0).abs() > f64::EPSILON =>
            {
                self.active_commands
                    .iter()
                    .map(|cmd| cmd.translate(-bounds.x, -bounds.y).scale(inv_scale))
                    .collect()
            }
            _ => self.active_commands.clone(),
        };
        OverlayStateSnapshot {
            mode: self.mode,
            visible: self.visible,
            active_commands,
        }
    }

    fn push_bounded(&mut self, command: DesktopOverlayCommand) {
        if self.active_commands.len() >= MAX_ACTIVE_COMMANDS {
            let overflow = self.active_commands.len() + 1 - MAX_ACTIVE_COMMANDS;
            self.active_commands.drain(0..overflow);
        }
        self.active_commands.push(command);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::computer_overlay::types::{OverlayLandmark, OverlayPoint, OverlayRect};

    fn sample_rect() -> OverlayRect {
        OverlayRect {
            x: 100.0,
            y: 120.0,
            width: 200.0,
            height: 48.0,
        }
    }

    #[test]
    fn clear_dismisses_identically_in_guide_only_and_controlled_modes() {
        for mode in [OverlayMode::GuideOnly, OverlayMode::Controlled] {
            let mut model = OverlayModel::default();
            model.set_mode(mode);

            let (action, state) = model
                .apply(DesktopOverlayCommand::Mark {
                    rect: sample_rect(),
                    label: Some("Click here".to_owned()),
                })
                .unwrap();
            assert_eq!(
                action,
                OverlayAction::ShowAndEmit {
                    switched_monitor: false
                }
            );
            assert!(state.visible);
            assert_eq!(state.mode, mode);
            assert_eq!(state.active_commands.len(), 1);

            let (clear_action, cleared) = model.apply(DesktopOverlayCommand::Clear).unwrap();
            assert_eq!(clear_action, OverlayAction::HideAndEmit);
            assert!(!cleared.visible);
            assert_eq!(cleared.mode, mode);
            assert!(cleared.active_commands.is_empty());
        }
    }

    #[test]
    fn landmarks_replace_previous_landmarks_while_preserving_other_commands() {
        let mut model = OverlayModel::default();
        model
            .apply(DesktopOverlayCommand::Arrow {
                from: OverlayPoint { x: 1.0, y: 2.0 },
                to: OverlayPoint { x: 3.0, y: 4.0 },
                label: None,
            })
            .unwrap();
        model
            .apply(DesktopOverlayCommand::Landmarks {
                items: vec![OverlayLandmark {
                    id: 1,
                    rect: sample_rect(),
                    label: Some("Old".to_owned()),
                }],
            })
            .unwrap();
        let (_, state) = model
            .apply(DesktopOverlayCommand::Landmarks {
                items: vec![OverlayLandmark {
                    id: 2,
                    rect: sample_rect(),
                    label: Some("New".to_owned()),
                }],
            })
            .unwrap();

        assert_eq!(state.active_commands.len(), 2);
        assert!(matches!(
            &state.active_commands[0],
            DesktopOverlayCommand::Arrow { .. }
        ));
        assert!(matches!(
            &state.active_commands[1],
            DesktopOverlayCommand::Landmarks { items } if items.len() == 1 && items[0].id == 2
        ));
    }

    #[test]
    fn rejects_invalid_command_without_mutating_state() {
        let mut model = OverlayModel::default();
        let err = model
            .apply(DesktopOverlayCommand::PreClickRipple {
                x: f64::NAN,
                y: 10.0,
            })
            .unwrap_err();
        assert_eq!(err, "invalid_point");
        let snapshot = model.snapshot();
        assert!(!snapshot.visible);
        assert!(snapshot.active_commands.is_empty());
    }

    #[test]
    fn pre_click_ripple_is_transient_and_not_retained_in_snapshot() {
        let mut model = OverlayModel::default();
        let (action, state) = model
            .apply(DesktopOverlayCommand::PreClickRipple { x: 42.0, y: 84.0 })
            .unwrap();
        assert_eq!(
            action,
            OverlayAction::ShowAndEmit {
                switched_monitor: false
            }
        );
        assert!(state.visible);
        assert!(state.active_commands.is_empty());
    }

    #[test]
    fn secondary_monitor_cold_hydration_translates_coordinates_and_cross_monitor_switch_clears_stale()
     {
        let primary = OverlayDisplayBounds {
            x: 0.0,
            y: 0.0,
            width: 1440.0,
            height: 900.0,
        };
        let secondary = OverlayDisplayBounds {
            x: 1440.0,
            y: 120.0,
            width: 2560.0,
            height: 1440.0,
        };

        let mut model = OverlayModel::default();
        let (action, snap) = model
            .apply_on_display(
                DesktopOverlayCommand::Circle {
                    x: 1640.0,
                    y: 420.0,
                    radius: 24.0,
                    label: Some("Monitor 2".into()),
                },
                Some(secondary),
            )
            .unwrap();
        assert_eq!(
            action,
            OverlayAction::ShowAndEmit {
                switched_monitor: false
            }
        );
        assert_eq!(model.active_display(), Some(secondary));
        // Cold hydration snapshot translates coordinates into monitor-local space.
        assert_eq!(
            snap.active_commands,
            vec![DesktopOverlayCommand::Circle {
                x: 200.0,
                y: 300.0,
                radius: 24.0,
                label: Some("Monitor 2".into()),
            }]
        );

        // Switching to primary monitor clears stale secondary-monitor commands.
        let (switch_action, switched_snap) = model
            .apply_on_display(
                DesktopOverlayCommand::Mark {
                    rect: sample_rect(),
                    label: Some("Monitor 1".into()),
                },
                Some(primary),
            )
            .unwrap();
        assert_eq!(
            switch_action,
            OverlayAction::ShowAndEmit {
                switched_monitor: true
            }
        );
        assert_eq!(model.active_display(), Some(primary));
        assert_eq!(switched_snap.active_commands.len(), 1);
        assert_eq!(
            switched_snap.active_commands[0],
            DesktopOverlayCommand::Mark {
                rect: sample_rect(),
                label: Some("Monitor 1".into()),
            }
        );
    }

    #[test]
    fn caps_retained_commands_at_max_limit() {
        let mut model = OverlayModel::default();
        for idx in 0..(MAX_ACTIVE_COMMANDS + 20) {
            model
                .apply(DesktopOverlayCommand::Mark {
                    rect: OverlayRect {
                        x: idx as f64,
                        y: 1.0,
                        width: 10.0,
                        height: 10.0,
                    },
                    label: None,
                })
                .unwrap();
        }
        let snapshot = model.snapshot();
        assert_eq!(snapshot.active_commands.len(), MAX_ACTIVE_COMMANDS);
        assert_eq!(
            snapshot.active_commands.first(),
            Some(&DesktopOverlayCommand::Mark {
                rect: OverlayRect {
                    x: 20.0,
                    y: 1.0,
                    width: 10.0,
                    height: 10.0,
                },
                label: None,
            })
        );
    }
}
