//! ADE ↔ IDE mode coordination and workspace-context handoff.
//!
//! Coordinates mode switching, file-open requests and code/diagnostic handoffs
//! between the ADE workbench and the desktop IDE shell over `ShellEvent`. This
//! state lives in memory only and never exposes the person key (`x-orbyn-person`)
//! to IDE extensions.

use std::path::{Component, Path};
use std::sync::RwLock;

use orbyn_contracts::{
    IdeDockState, IdeFileLocation, IdeMode, IdeOpenFileRequest, IdeSelectionHandoff, IdeStatus,
    SetIdeMode, ShellEvent,
};

use crate::shell::ShellBridge;
use orbyn_util::error::{CoreError, Result};

/// Message returned when IDE mode is requested without the desktop IDE shell.
pub const IDE_UNAVAILABLE_REASON: &str =
    "IDE mode needs the Orbyn desktop IDE shell. Your ADE workspace stays ready here.";

const DEFAULT_IDE_HOST: &str = "rscode-gpui";
const MAX_PATH_CHARS: usize = 4_096;
const MAX_ID_CHARS: usize = 256;
const MAX_LANGUAGE_CHARS: usize = 64;
const MAX_EXCERPT_CHARS: usize = 16_384;
const MAX_NOTE_CHARS: usize = 4_096;

/// In-memory ADE ↔ IDE coordination state owned by `Core`.
pub struct IdeState {
    status: RwLock<IdeStatus>,
}

impl IdeState {
    /// Initializes IDE availability from `ORBYN_IDE_MODE` and `ORBYN_IDE_HOST`.
    pub fn from_env() -> Self {
        let available = matches!(
            std::env::var("ORBYN_IDE_MODE")
                .ok()
                .map(|v| v.trim().to_ascii_lowercase())
                .as_deref(),
            Some("1" | "true")
        );
        let host = if available {
            let configured = std::env::var("ORBYN_IDE_HOST")
                .ok()
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty());
            Some(configured.unwrap_or_else(|| DEFAULT_IDE_HOST.to_owned()))
        } else {
            None
        };
        Self::new(available, host)
    }

    /// Constructs IDE state with explicit availability and host (used by tests).
    pub fn new(available: bool, host: Option<String>) -> Self {
        let (host, reason) = if available {
            let resolved_host = host
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
                .or_else(|| Some(DEFAULT_IDE_HOST.to_owned()));
            (resolved_host, None)
        } else {
            (None, Some(IDE_UNAVAILABLE_REASON.to_owned()))
        };
        Self {
            status: RwLock::new(IdeStatus {
                available,
                mode: IdeMode::Ade,
                dock: IdeDockState::Docked,
                host,
                project_id: None,
                worktree_path: None,
                active_file: None,
                reason,
            }),
        }
    }

    pub fn status(&self) -> IdeStatus {
        self.status
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub fn set_mode(&self, shell: &ShellBridge, req: SetIdeMode) -> Result<IdeStatus> {
        let next = {
            let mut status = self
                .status
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if req.mode == IdeMode::Ide && !status.available {
                return Err(CoreError::Invalid(IDE_UNAVAILABLE_REASON.to_owned()));
            }
            status.mode = req.mode;
            if req.mode == IdeMode::Ide {
                status.dock = IdeDockState::Hidden;
            } else if let Some(dock) = req.dock {
                status.dock = dock;
            }
            status.clone()
        };
        shell.publish(ShellEvent::IdeModeChanged {
            status: next.clone(),
        });
        Ok(next)
    }

    pub fn open_file(&self, shell: &ShellBridge, req: IdeOpenFileRequest) -> Result<IdeStatus> {
        validate_path(&req.path)?;
        validate_optional_field(req.project_id.as_deref(), "Project ID", MAX_ID_CHARS)?;
        validate_optional_field(req.worktree_id.as_deref(), "Worktree ID", MAX_ID_CHARS)?;
        validate_optional_field(req.repo_id.as_deref(), "Repository ID", MAX_ID_CHARS)?;
        validate_worktree_path(req.worktree_path.as_deref())?;
        if req.line == Some(0) {
            return Err(CoreError::Invalid("Line must be at least 1.".to_owned()));
        }
        if req.column == Some(0) {
            return Err(CoreError::Invalid("Column must be at least 1.".to_owned()));
        }
        let (next, mode_changed) = {
            let mut status = self
                .status
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !status.available {
                return Err(CoreError::Invalid(IDE_UNAVAILABLE_REASON.to_owned()));
            }
            let project_changed = req
                .project_id
                .as_ref()
                .is_some_and(|id| status.project_id.as_ref() != Some(id));
            if let Some(project_id) = &req.project_id {
                status.project_id = Some(project_id.clone());
            }
            if let Some(worktree_path) = &req.worktree_path {
                status.worktree_path = Some(worktree_path.clone());
            } else if project_changed {
                status.worktree_path = None;
            }
            status.active_file = Some(IdeFileLocation {
                path: req.path.clone(),
                line: req.line,
                column: req.column,
            });
            let switch = req.switch_to_ide.unwrap_or(true);
            let mode_changed = switch && status.mode != IdeMode::Ide;
            if switch {
                status.mode = IdeMode::Ide;
                status.dock = IdeDockState::Hidden;
            }
            (status.clone(), mode_changed)
        };
        shell.publish(ShellEvent::IdeOpenFile { request: req });
        if mode_changed {
            shell.publish(ShellEvent::IdeModeChanged {
                status: next.clone(),
            });
        }
        Ok(next)
    }

    pub fn handoff_selection(
        &self,
        shell: &ShellBridge,
        handoff: IdeSelectionHandoff,
    ) -> Result<()> {
        validate_path(&handoff.path)?;
        validate_optional_field(handoff.project_id.as_deref(), "Project ID", MAX_ID_CHARS)?;
        validate_optional_field(handoff.thread_id.as_deref(), "Thread ID", MAX_ID_CHARS)?;
        validate_optional_field(handoff.language.as_deref(), "Language", MAX_LANGUAGE_CHARS)?;
        if handoff.line < 1 {
            return Err(CoreError::Invalid(
                "Selection line must be at least 1.".to_owned(),
            ));
        }
        if let Some(end_line) = handoff.end_line
            && end_line < handoff.line
        {
            return Err(CoreError::Invalid(
                "Selection end line must be at least the start line.".to_owned(),
            ));
        }
        if let Some(excerpt) = &handoff.excerpt
            && excerpt.chars().count() > MAX_EXCERPT_CHARS
        {
            return Err(CoreError::Invalid(format!(
                "Selection excerpt exceeds the {MAX_EXCERPT_CHARS}-character limit."
            )));
        }
        if let Some(diagnostic) = &handoff.diagnostic
            && diagnostic.chars().count() > MAX_NOTE_CHARS
        {
            return Err(CoreError::Invalid(format!(
                "Diagnostic message exceeds the {MAX_NOTE_CHARS}-character limit."
            )));
        }
        if let Some(prompt) = &handoff.prompt
            && prompt.chars().count() > MAX_NOTE_CHARS
        {
            return Err(CoreError::Invalid(format!(
                "Prompt exceeds the {MAX_NOTE_CHARS}-character limit."
            )));
        }
        {
            let status = self
                .status
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !status.available {
                return Err(CoreError::Invalid(IDE_UNAVAILABLE_REASON.to_owned()));
            }
        }
        shell.publish(ShellEvent::IdeSelectionHandoff { handoff });
        Ok(())
    }
}

fn validate_optional_field(value: Option<&str>, label: &str, max_chars: usize) -> Result<()> {
    let Some(value) = value else {
        return Ok(());
    };
    if value.chars().count() > max_chars {
        return Err(CoreError::Invalid(format!(
            "{label} exceeds the {max_chars}-character limit."
        )));
    }
    if value.chars().any(char::is_control) {
        return Err(CoreError::Invalid(format!(
            "{label} must not contain control characters."
        )));
    }
    Ok(())
}

fn validate_worktree_path(path: Option<&str>) -> Result<()> {
    let Some(path) = path else {
        return Ok(());
    };
    validate_optional_field(Some(path), "Worktree path", MAX_PATH_CHARS)?;
    if path.trim().is_empty() {
        return Err(CoreError::Invalid(
            "Worktree path must not be empty.".to_owned(),
        ));
    }
    let parsed = Path::new(path);
    if !parsed.is_absolute() {
        return Err(CoreError::Invalid(
            "Worktree path must be absolute.".to_owned(),
        ));
    }
    if path.split(['/', '\\']).any(|segment| segment == "..")
        || parsed
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(CoreError::Invalid(
            "Worktree path must not contain parent directory traversal.".to_owned(),
        ));
    }
    Ok(())
}

fn validate_path(path: &str) -> Result<()> {
    if path.trim().is_empty() {
        return Err(CoreError::Invalid(
            "File path must not be empty.".to_owned(),
        ));
    }
    if path.chars().count() > MAX_PATH_CHARS {
        return Err(CoreError::Invalid(format!(
            "File path exceeds the {MAX_PATH_CHARS}-character limit."
        )));
    }
    if path.chars().any(char::is_control) {
        return Err(CoreError::Invalid(
            "File path must not contain control characters.".to_owned(),
        ));
    }
    if path.contains('\\') {
        return Err(CoreError::Invalid(
            "File path must use forward slashes.".to_owned(),
        ));
    }
    if path.starts_with('/') {
        return Err(CoreError::Invalid(
            "File path must be workspace-relative.".to_owned(),
        ));
    }
    if path.split(['/', '\\']).any(|segment| segment == "..") {
        return Err(CoreError::Invalid(
            "File path must not contain parent directory traversal.".to_owned(),
        ));
    }
    if Path::new(path).components().any(|component| {
        matches!(
            component,
            Component::RootDir | Component::Prefix(_) | Component::ParentDir
        )
    }) {
        return Err(CoreError::Invalid(
            "File path must be workspace-relative without parent traversal.".to_owned(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
