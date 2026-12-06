//! The independent oracle's settings (slice 4m): the mutation gate, the rounds a failed key is strengthened for, and
//! which tasks get a key at all.
//!
//! Every value here is the Designer's **Proposed** (Crew Designs v22); Engineering sets the real ones. Nothing in this
//! slice reads a config, a store or a file, and a screen that shows these values must keep saying Proposed.

/// Rounds a failing key goes back to its author for, before Crew asks the person. Proposed.
pub const ROUNDS: u8 = 2;

/// Maximum rounds a project setting can configure.
pub const MAX_ROUNDS: u8 = 5;

/// How the independent oracle verifies a task's changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RunnerKind {
    /// A distinct second engine writes an independent answer key blind to the builder's code.
    SecondEngine,
    /// A mutation or property test runner checks whether the answer key catches breaks in changed code.
    #[default]
    MutationRunner,
}

impl RunnerKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SecondEngine => "second_engine",
            Self::MutationRunner => "mutation_runner",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "second_engine" => Some(Self::SecondEngine),
            "mutation_runner" => Some(Self::MutationRunner),
            _ => None,
        }
    }
}

/// Per-project persisted settings for the independent oracle layer.
///
/// Opt-in: `enabled` defaults to `false` (`Off`), and `gate_enabled` defaults to `false`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectOracleSettings {
    /// Opt-in switch for the project. Default `false` (`Off`).
    pub enabled: bool,
    /// Which independent oracle mechanism to run: second distinct engine or mutation/property runner.
    pub runner_kind: RunnerKind,
    /// Optional explicit engine id when `runner_kind == RunnerKind::SecondEngine` (`None` = auto-pick).
    pub engine_id: Option<String>,
    /// Optional explicit mutation/property runner command when `runner_kind == RunnerKind::MutationRunner`.
    pub tool_command: Option<String>,
    /// Whether surviving mutants or failures block merge (only applies when area mode is `Full` or `On`).
    pub gate_enabled: bool,
    /// Number of strengthening rounds before asking a person.
    pub rounds: u8,
}

impl Default for ProjectOracleSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            runner_kind: RunnerKind::MutationRunner,
            engine_id: None,
            tool_command: None,
            gate_enabled: false,
            rounds: ROUNDS,
        }
    }
}

/// The oracle's settings: whether the gate runs, and how many rounds a failing key gets. Proposed in full.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Whether the mutation gate runs at all. Off means no key is ever validated: every one reads Not measured, never
    /// passed.
    pub gate: bool,
    /// Rounds a failed key is strengthened for before Crew asks the person (`gate::after_failure` takes it).
    pub rounds: u8,
}

/// The Designer's Proposed values: the gate is On, and a failed key gets two rounds before the person is asked.
pub fn proposed() -> Settings {
    Settings {
        gate: true,
        rounds: ROUNDS,
    }
}

/// Whether a task gets an independent answer key. Proposed: a task that changes code and has a check to write. A
/// documentation-only task has no mutants, so it is skipped and no key is written for it.
pub fn wants_key(changes_code: bool, has_check: bool) -> bool {
    changes_code && has_check
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_proposed_settings_are_the_designs() {
        let settings = proposed();
        assert!(settings.gate, "the gate is On");
        assert_eq!(settings.rounds, ROUNDS);
        assert_eq!(settings.rounds, 2, "two rounds, then the person");
    }

    #[test]
    fn a_code_task_with_a_check_to_write_gets_a_key() {
        assert!(wants_key(true, true));
    }

    #[test]
    fn a_documentation_only_task_gets_no_key() {
        // No mutants and no check to write: the task is skipped, not gated.
        assert!(!wants_key(false, true));
        assert!(!wants_key(false, false));
    }

    #[test]
    fn a_code_task_with_no_check_to_write_gets_no_key() {
        assert!(!wants_key(true, false));
    }
}
