//! Pure run, scope, and preparation DTOs shared between `store` and domain modules.

use std::path::PathBuf;

use orbyn_contracts::{ModelSelection, PermissionMode, ProjectScript};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct ItemRecord {
    pub id: String,
    pub kind: String,
    pub raw: Value,
    pub exit_code: Option<i64>,
}

/// What this run asks of the engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunKind {
    Turn,
    /// `/compact`.
    Compact,
    Goal(GoalAction),
}

/// What a `/goal` message asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GoalAction {
    Set(String),
    Clear,
    Pause,
    Resume,
}

fn compact_remainder(text: &str) -> Option<&str> {
    let prefix = text.get(..8)?;
    if !prefix.eq_ignore_ascii_case("/compact") {
        return None;
    }
    let rest = &text[8..];
    if rest.is_empty() || rest.starts_with(char::is_whitespace) {
        Some(rest)
    } else {
        None
    }
}

impl RunKind {
    pub fn parse(prompt: &str) -> Self {
        let text = prompt.trim();
        if compact_remainder(text).is_some() {
            return Self::Compact;
        }
        match text.strip_prefix("/goal ").map(str::trim) {
            Some("clear") => Self::Goal(GoalAction::Clear),
            Some("pause") => Self::Goal(GoalAction::Pause),
            Some("resume") => Self::Goal(GoalAction::Resume),
            Some(objective) if !objective.is_empty() => {
                Self::Goal(GoalAction::Set(objective.to_owned()))
            }
            _ => Self::Turn,
        }
    }

    /// Returns the trimmed non-empty remainder after `/compact` when `prompt` parses as `Self::Compact`.
    pub fn compact_instructions(prompt: &str) -> Option<&str> {
        let rest = compact_remainder(prompt.trim())?.trim();
        (!rest.is_empty()).then_some(rest)
    }
}

/// Where a run may write.
#[derive(Clone, Debug)]
pub struct WriteScope {
    pub checkout: PathBuf,
    /// Where this engine resolves a relative path: the library for Claude, which
    /// runs there, and the checkout for an engine whose turn runs in it.
    pub engine_cwd: PathBuf,
    /// Inside `checkout` but still off limits: a library thread's `repo/`.
    pub excluded: Vec<PathBuf>,
    /// The core's data folder, when this scope belongs to a live core. Its
    /// protected account files are never writable, even through a checkout
    /// that is a parent of the folder. `None` only in tests.
    pub data_dir: Option<PathBuf>,
}

/// Identifies the run an action belongs to.
#[derive(Clone, Debug)]
pub struct RunScope {
    pub run_id: String,
    pub thread_id: String,
    /// The thread's project, for callers that resolve a per-project setting.
    pub project_id: String,
    pub engine: String,
    /// The engine an instance is a setup of, which is what a rule names.
    pub family: String,
    /// `None` only for callers with no file access at all.
    pub write_scope: Option<WriteScope>,
    pub mode: PermissionMode,
}

/// Immutable preparation input. Runtime authority and current thread preferences
/// stay outside this capture.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PreparationCapture {
    pub script: ProjectScript,
    pub prompt: String,
    pub attachments: Vec<String>,
    pub engine: String,
    pub selection: ModelSelection,
}
