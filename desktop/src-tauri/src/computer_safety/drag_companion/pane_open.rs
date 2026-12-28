//! Step state machine, pane opening, and step-transition error handling for the macOS Drag-to-Grant TCC Companion.

use serde::{Deserialize, Serialize};

use super::super::permissions_guide::PermissionPane;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TccStep {
    Accessibility,
    ScreenRecording,
    Complete,
}

impl TccStep {
    pub const fn pane(self) -> Option<PermissionPane> {
        match self {
            Self::Accessibility => Some(PermissionPane::Accessibility),
            Self::ScreenRecording => Some(PermissionPane::ScreenRecording),
            Self::Complete => None,
        }
    }

    #[allow(dead_code)]
    pub const fn headline(self) -> &'static str {
        match self {
            Self::Accessibility => "1/2 Allow Accessibility",
            Self::ScreenRecording => "2/2 Allow Screen Recording",
            Self::Complete => "Computer Access granted",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepTransition {
    None,
    AdvanceTo(PermissionPane),
    AutoDismiss,
}

pub const fn resolve_tcc_step(ax: bool, sr: bool) -> TccStep {
    match (ax, sr) {
        (false, _) => TccStep::Accessibility,
        (true, false) => TccStep::ScreenRecording,
        (true, true) => TccStep::Complete,
    }
}

pub const fn step_transition_action(prev: TccStep, next: TccStep) -> StepTransition {
    match (prev, next) {
        (_, TccStep::Complete) => StepTransition::AutoDismiss,
        (p, TccStep::ScreenRecording) if !matches!(p, TccStep::ScreenRecording) => {
            StepTransition::AdvanceTo(PermissionPane::ScreenRecording)
        }
        (p, TccStep::Accessibility) if !matches!(p, TccStep::Accessibility) => {
            StepTransition::AdvanceTo(PermissionPane::Accessibility)
        }
        _ => StepTransition::None,
    }
}

#[allow(dead_code)]
pub const fn manual_pane_hint(pane: PermissionPane) -> &'static str {
    match pane {
        PermissionPane::Accessibility => {
            "Open System Settings -> Privacy & Security -> Accessibility manually, or retry."
        }
        PermissionPane::ScreenRecording => {
            "Open System Settings -> Privacy & Security -> Screen & System Audio Recording manually, or retry."
        }
        PermissionPane::Microphone => {
            "Open System Settings -> Privacy & Security -> Microphone manually, or retry."
        }
    }
}

#[allow(dead_code)]
pub fn format_pane_open_error(pane: PermissionPane, detail: &str) -> String {
    let pane_name = match pane {
        PermissionPane::Accessibility => "Accessibility",
        PermissionPane::ScreenRecording => "Screen Recording",
        PermissionPane::Microphone => "Microphone",
    };
    let detail = detail.trim();
    if detail.is_empty() {
        format!(
            "Could not open System Settings ({pane_name}). {}",
            manual_pane_hint(pane)
        )
    } else {
        format!(
            "Could not open System Settings ({pane_name}): {detail}. {}",
            manual_pane_hint(pane)
        )
    }
}

#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaneOpenOutcome {
    Opened {
        pane_opened: bool,
    },
    Failed {
        pane: PermissionPane,
        pane_opened: bool,
        error: String,
    },
}

#[allow(dead_code)]
pub fn try_open_step_pane<F>(step: TccStep, open_pane: F) -> PaneOpenOutcome
where
    F: FnOnce(PermissionPane) -> Result<(), String>,
{
    let Some(pane) = step.pane() else {
        return PaneOpenOutcome::Opened { pane_opened: true };
    };
    match open_pane(pane) {
        Ok(()) => PaneOpenOutcome::Opened { pane_opened: true },
        Err(detail) => PaneOpenOutcome::Failed {
            pane,
            pane_opened: false,
            error: format_pane_open_error(pane, &detail),
        },
    }
}

#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepAdvanceOutcome {
    NoChange,
    Advanced {
        next_step: TccStep,
        pane_opened: bool,
    },
    PaneOpenFailed {
        next_step: TccStep,
        pane: PermissionPane,
        pane_opened: bool,
        grants: (bool, bool),
        error: String,
    },
    AutoDismiss {
        grants: (bool, bool),
    },
}

#[allow(dead_code)]
pub fn apply_step_transition<F>(
    current_step: TccStep,
    grants: (bool, bool),
    open_pane: F,
) -> StepAdvanceOutcome
where
    F: FnOnce(PermissionPane) -> Result<(), String>,
{
    let next = resolve_tcc_step(grants.0, grants.1);
    match step_transition_action(current_step, next) {
        StepTransition::None => StepAdvanceOutcome::NoChange,
        StepTransition::AutoDismiss => StepAdvanceOutcome::AutoDismiss { grants },
        StepTransition::AdvanceTo(pane) => match open_pane(pane) {
            Ok(()) => StepAdvanceOutcome::Advanced {
                next_step: next,
                pane_opened: true,
            },
            Err(detail) => StepAdvanceOutcome::PaneOpenFailed {
                next_step: next,
                pane,
                pane_opened: false,
                grants,
                error: format_pane_open_error(pane, &detail),
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::super::build_status_with_errors;
    use super::*;

    #[test]
    fn ux139_pane_open_failures_do_not_mark_opened_and_preserve_step1_grant() {
        let step1_fail = try_open_step_pane(TccStep::Accessibility, |pane| {
            assert_eq!(pane, PermissionPane::Accessibility);
            Err("open exited with exit status: 1".to_owned())
        });
        match step1_fail {
            PaneOpenOutcome::Failed {
                pane,
                pane_opened,
                error,
            } => {
                assert_eq!(pane, PermissionPane::Accessibility);
                assert!(!pane_opened);
                assert!(error.contains("Accessibility"));
                assert!(error.contains("open exited with exit status: 1"));
                assert!(error.contains("System Settings"));
                assert!(error.contains("retry"));
            }
            PaneOpenOutcome::Opened { .. } => panic!("expected step 1 pane open failure"),
        }

        assert_eq!(
            try_open_step_pane(TccStep::Accessibility, |_| Ok(())),
            PaneOpenOutcome::Opened { pane_opened: true }
        );

        let step2_fail = apply_step_transition(TccStep::Accessibility, (true, false), |pane| {
            assert_eq!(pane, PermissionPane::ScreenRecording);
            Err("launch services denied".to_owned())
        });
        match step2_fail {
            StepAdvanceOutcome::PaneOpenFailed {
                next_step,
                pane,
                pane_opened,
                grants,
                error,
            } => {
                assert_eq!(next_step, TccStep::ScreenRecording);
                assert_eq!(pane, PermissionPane::ScreenRecording);
                assert!(!pane_opened);
                assert_eq!(grants, (true, false));
                assert!(error.contains("Screen Recording"));
                assert!(error.contains("launch services denied"));
                assert!(error.contains("retry"));
            }
            other => panic!("expected step 2 PaneOpenFailed, got {other:?}"),
        }

        assert_eq!(
            apply_step_transition(TccStep::Accessibility, (true, false), |_| Ok(())),
            StepAdvanceOutcome::Advanced {
                next_step: TccStep::ScreenRecording,
                pane_opened: true,
            }
        );

        assert_eq!(
            apply_step_transition(TccStep::ScreenRecording, (true, true), |_| {
                panic!("pane opener must not be called when already complete")
            }),
            StepAdvanceOutcome::AutoDismiss {
                grants: (true, true),
            }
        );

        let err_status = build_status_with_errors(
            true,
            false,
            false,
            Some("/Applications/Orbyn Computer Use.app".to_owned()),
            Some(format_pane_open_error(
                PermissionPane::ScreenRecording,
                "failed",
            )),
            None,
        );
        assert!(err_status.accessibility);
        assert!(!err_status.screen_recording);
        assert!(!err_status.open);
        assert!(err_status.pane_open_error.is_some());
        assert!(err_status.helper_error.is_none());
        let serialized = serde_json::to_value(&err_status).unwrap();
        assert!(serialized.get("pane_open_error").is_some());
        assert!(serialized.get("helper_error").is_none());

        let done_status = build_status_with_errors(
            true,
            true,
            false,
            Some("/Applications/Orbyn Computer Use.app".to_owned()),
            Some("stale error".to_owned()),
            None,
        );
        assert!(done_status.all_granted);
        assert!(done_status.pane_open_error.is_none());
        assert_eq!(TccStep::Accessibility.headline(), "1/2 Allow Accessibility");
        assert_eq!(
            TccStep::ScreenRecording.headline(),
            "2/2 Allow Screen Recording"
        );
        assert_eq!(TccStep::Complete.headline(), "Computer Access granted");
        for step in [
            TccStep::Accessibility,
            TccStep::ScreenRecording,
            TccStep::Complete,
        ] {
            assert!(step.headline().chars().count() <= 26);
        }
    }
}
