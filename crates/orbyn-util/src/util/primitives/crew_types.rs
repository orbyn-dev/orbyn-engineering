//! Pure persisted Crew schema types and constants shared between `store` and `crew`/`source_control`.

use serde::{Deserialize, Serialize};

/// The waiting merges (High and Medium risk) a person may have before Crew pauses new low-priority starts.
pub const DEFAULT_LIMIT: u32 = 8;

/// How much of the low-risk work is picked for a closer look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sampling {
    /// No sampling. The default.
    #[default]
    Off,
    /// One merge in four, rounded up.
    OneInFour,
}

/// How urgent a task is. Only `Low` can be paused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Priority {
    High,
    Medium,
    Low,
}

/// Which Crew trigger a held start came from. A stored value, so the names never change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PausedKind {
    /// A fix for a person's merge Comment.
    CommentFix,
    /// A fix for a confirmed review finding.
    ReviewFix,
    /// The worker of a check created from a confirmed escape.
    EscapeCheck,
    /// A background crew run. Reserved: no background trigger creates a crew task yet, so nothing stores this today.
    Background,
    /// A Crew-started launch that named no trigger. A bug in the caller, kept visible rather than labelled as another kind.
    Unknown,
}

impl PausedKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CommentFix => "comment_fix",
            Self::ReviewFix => "review_fix",
            Self::EscapeCheck => "escape_check",
            Self::Background => "background",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "comment_fix" => Self::CommentFix,
            "review_fix" => Self::ReviewFix,
            "escape_check" => Self::EscapeCheck,
            "background" => Self::Background,
            "unknown" => Self::Unknown,
            _ => return None,
        })
    }
}

/// A person's capacity settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CapacitySettings {
    /// Waiting High and Medium merges allowed before a new low-priority Crew start pauses.
    pub limit: u32,
    pub sampling: Sampling,
    /// Whether a new low-priority Crew start may pause at all. Off by default; only a person turns it on.
    pub pause_enabled: bool,
}

impl Default for CapacitySettings {
    fn default() -> Self {
        Self {
            limit: DEFAULT_LIMIT,
            sampling: Sampling::Off,
            pause_enabled: false,
        }
    }
}

/// A run of lines in the merged (new) file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    /// Repository-relative, with `/` separators.
    pub path: String,
    /// First line, counting from 1.
    pub start: u32,
    /// Number of lines, at least 1.
    pub len: u32,
}

/// Who wrote a hunk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Author {
    Agent {
        engine: String,
        model: Option<String>,
    },
    Person,
    Unknown {
        engine: String,
        model: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthoredHunk {
    pub hunk: Hunk,
    pub author: Author,
}

/// What a replayed lane is. There is no builder kind: a backtest replays reviews and checks only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaneKind {
    Review,
    Check,
}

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

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ReviewTarget {
    pub github: bool,
    pub host: String,
    pub repository: String,
    pub repository_id: u64,
    pub number: u64,
    pub head: String,
    pub base: String,
}

impl Author {
    /// The same engine and model as an `Unknown` author: what a line nobody confirmed reads as.
    pub fn unconfirmed(&self) -> Author {
        match self {
            Author::Agent { engine, model } | Author::Unknown { engine, model } => {
                Author::Unknown {
                    engine: engine.clone(),
                    model: model.clone(),
                }
            }
            Author::Person => Author::Person,
        }
    }
}

impl ReviewTarget {
    pub fn resource(&self) -> String {
        format!(
            "https://{}/{}/{}/{}",
            self.host,
            self.repository,
            if self.github {
                "pull"
            } else {
                "-/merge_requests"
            },
            self.number
        )
    }

    pub fn root(&self) -> String {
        if self.github {
            format!("repos/{}", self.repository)
        } else {
            format!("projects/{}", self.repository_id)
        }
    }

    pub fn comments(&self) -> String {
        if self.github {
            format!("{}/issues/{}/comments", self.root(), self.number)
        } else {
            format!("{}/merge_requests/{}/notes", self.root(), self.number)
        }
    }

    pub fn url(&self, id: u64) -> String {
        if self.github {
            format!(
                "https://{}/{}/pull/{}#issuecomment-{id}",
                self.host, self.repository, self.number
            )
        } else {
            format!(
                "https://{}/{}/-/merge_requests/{}#note_{id}",
                self.host, self.repository, self.number
            )
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct CommentReceipt {
    pub id: u64,
    pub author_id: u64,
    pub url: String,
}
