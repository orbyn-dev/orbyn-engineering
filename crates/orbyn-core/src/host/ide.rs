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

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::host::shell::ShellBridge;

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
            if let Some(dock) = req.dock {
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
            if let Some(project_id) = &req.project_id {
                status.project_id = Some(project_id.clone());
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

impl Core {
    /// Returns the current ADE ↔ IDE mode status.
    pub fn ide_status(&self) -> IdeStatus {
        self.ide.status()
    }

    /// Switches between ADE and IDE mode (and optional dock state) and notifies windows.
    pub fn set_ide_mode(&self, req: SetIdeMode) -> Result<IdeStatus> {
        self.ide.set_mode(&self.shell, req)
    }

    /// Opens a file location in the IDE shell and optionally switches into IDE mode.
    pub fn open_in_ide(&self, req: IdeOpenFileRequest) -> Result<IdeStatus> {
        self.ide.open_file(&self.shell, req)
    }

    /// Validates and forwards a code selection or diagnostic from the IDE to ADE windows.
    pub fn handoff_ide_selection(&self, handoff: IdeSelectionHandoff) -> Result<()> {
        self.ide.handoff_selection(&self.shell, handoff)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_state_reports_reason_and_refuses_ide_mode() {
        let ide = IdeState::new(false, None);
        let shell = ShellBridge::default();

        let status = ide.status();
        assert!(!status.available);
        assert_eq!(status.mode, IdeMode::Ade);
        assert_eq!(status.dock, IdeDockState::Docked);
        assert_eq!(status.host, None);
        assert_eq!(status.reason.as_deref(), Some(IDE_UNAVAILABLE_REASON));

        let err = ide
            .set_mode(
                &shell,
                SetIdeMode {
                    mode: IdeMode::Ide,
                    dock: None,
                },
            )
            .unwrap_err();
        assert!(matches!(err, CoreError::Invalid(msg) if msg == IDE_UNAVAILABLE_REASON));

        // Staying in ADE mode and toggling dock is still allowed.
        let updated = ide
            .set_mode(
                &shell,
                SetIdeMode {
                    mode: IdeMode::Ade,
                    dock: Some(IdeDockState::Hidden),
                },
            )
            .unwrap();
        assert_eq!(updated.mode, IdeMode::Ade);
        assert_eq!(updated.dock, IdeDockState::Hidden);
    }

    #[test]
    fn available_state_switches_mode_and_publishes_shell_event() {
        let ide = IdeState::new(true, None);
        let shell = ShellBridge::default();
        let mut watch = shell.watch();

        let status = ide.status();
        assert!(status.available);
        assert_eq!(status.host.as_deref(), Some(DEFAULT_IDE_HOST));
        assert_eq!(status.reason, None);

        let to_ide = ide
            .set_mode(
                &shell,
                SetIdeMode {
                    mode: IdeMode::Ide,
                    dock: Some(IdeDockState::Hidden),
                },
            )
            .unwrap();
        assert_eq!(to_ide.mode, IdeMode::Ide);
        assert_eq!(to_ide.dock, IdeDockState::Hidden);
        assert_eq!(
            watch.events.try_recv().unwrap(),
            ShellEvent::IdeModeChanged {
                status: to_ide.clone()
            }
        );

        let back_to_ade = ide
            .set_mode(
                &shell,
                SetIdeMode {
                    mode: IdeMode::Ade,
                    dock: Some(IdeDockState::Docked),
                },
            )
            .unwrap();
        assert_eq!(back_to_ade.mode, IdeMode::Ade);
        assert_eq!(back_to_ade.dock, IdeDockState::Docked);
        assert_eq!(
            watch.events.try_recv().unwrap(),
            ShellEvent::IdeModeChanged {
                status: back_to_ade
            }
        );
    }

    #[test]
    fn open_file_validates_path_and_emits_events() {
        let ide = IdeState::new(true, Some("custom-host".into()));
        let shell = ShellBridge::default();
        let mut watch = shell.watch();

        // Rejects traversal, backslashes, absolute/drive paths, empty, control characters and oversized paths.
        for bad in [
            "",
            "   ",
            "../secret",
            "src/../../etc/passwd",
            "..\\secret",
            "src\\..\\..\\etc\\passwd",
            "/etc/passwd",
            "C:\\Windows\\win.ini",
            "src/main.rs\0",
            "src/\nmain.rs",
        ] {
            let err = ide
                .open_file(
                    &shell,
                    IdeOpenFileRequest {
                        project_id: None,
                        path: bad.to_owned(),
                        line: Some(1),
                        column: None,
                        switch_to_ide: None,
                    },
                )
                .unwrap_err();
            assert!(
                matches!(err, CoreError::Invalid(_)),
                "expected invalid for {bad:?}"
            );
        }

        // Rejects 0-based line or column and oversized or control-char project_id.
        for bad_req in [
            IdeOpenFileRequest {
                project_id: None,
                path: "src/lib.rs".into(),
                line: Some(0),
                column: None,
                switch_to_ide: None,
            },
            IdeOpenFileRequest {
                project_id: None,
                path: "src/lib.rs".into(),
                line: Some(1),
                column: Some(0),
                switch_to_ide: None,
            },
            IdeOpenFileRequest {
                project_id: Some("p".repeat(MAX_ID_CHARS + 1)),
                path: "src/lib.rs".into(),
                line: Some(1),
                column: None,
                switch_to_ide: None,
            },
            IdeOpenFileRequest {
                project_id: Some("proj\n1".into()),
                path: "src/lib.rs".into(),
                line: Some(1),
                column: None,
                switch_to_ide: None,
            },
        ] {
            assert!(matches!(
                ide.open_file(&shell, bad_req),
                Err(CoreError::Invalid(_))
            ));
        }

        let too_long = "a".repeat(MAX_PATH_CHARS + 1);
        assert!(matches!(
            ide.open_file(
                &shell,
                IdeOpenFileRequest {
                    project_id: None,
                    path: too_long,
                    line: None,
                    column: None,
                    switch_to_ide: None,
                }
            ),
            Err(CoreError::Invalid(_))
        ));

        // Valid open switches to IDE by default and emits both events.
        let req = IdeOpenFileRequest {
            project_id: Some("proj-1".into()),
            path: "src/lib.rs".into(),
            line: Some(42),
            column: Some(7),
            switch_to_ide: None,
        };
        let status = ide.open_file(&shell, req.clone()).unwrap();
        assert_eq!(status.mode, IdeMode::Ide);
        assert_eq!(status.project_id.as_deref(), Some("proj-1"));
        assert_eq!(
            status.active_file,
            Some(IdeFileLocation {
                path: "src/lib.rs".into(),
                line: Some(42),
                column: Some(7),
            })
        );
        assert_eq!(
            watch.events.try_recv().unwrap(),
            ShellEvent::IdeOpenFile { request: req }
        );
        assert_eq!(
            watch.events.try_recv().unwrap(),
            ShellEvent::IdeModeChanged { status }
        );
    }

    #[test]
    fn open_file_refuses_when_unavailable() {
        let ide = IdeState::new(false, None);
        let shell = ShellBridge::default();
        let err = ide
            .open_file(
                &shell,
                IdeOpenFileRequest {
                    project_id: None,
                    path: "src/lib.rs".into(),
                    line: Some(1),
                    column: None,
                    switch_to_ide: Some(false),
                },
            )
            .unwrap_err();
        assert!(matches!(err, CoreError::Invalid(msg) if msg == IDE_UNAVAILABLE_REASON));
    }

    #[test]
    fn handoff_validates_bounds_and_publishes_event() {
        let ide = IdeState::new(true, None);
        let shell = ShellBridge::default();
        let mut watch = shell.watch();

        // line == 0 rejected
        let err = ide
            .handoff_selection(
                &shell,
                IdeSelectionHandoff {
                    thread_id: None,
                    project_id: None,
                    path: "src/main.rs".into(),
                    line: 0,
                    end_line: None,
                    excerpt: None,
                    language: None,
                    diagnostic: None,
                    prompt: None,
                },
            )
            .unwrap_err();
        assert!(matches!(err, CoreError::Invalid(_)));

        // Oversized excerpt rejected
        let err = ide
            .handoff_selection(
                &shell,
                IdeSelectionHandoff {
                    thread_id: None,
                    project_id: None,
                    path: "src/main.rs".into(),
                    line: 10,
                    end_line: Some(12),
                    excerpt: Some("x".repeat(MAX_EXCERPT_CHARS + 1)),
                    language: Some("rust".into()),
                    diagnostic: None,
                    prompt: None,
                },
            )
            .unwrap_err();
        assert!(matches!(err, CoreError::Invalid(_)));

        // Oversized diagnostic and prompt rejected
        let err = ide
            .handoff_selection(
                &shell,
                IdeSelectionHandoff {
                    thread_id: None,
                    project_id: None,
                    path: "src/main.rs".into(),
                    line: 10,
                    end_line: None,
                    excerpt: None,
                    language: None,
                    diagnostic: Some("d".repeat(MAX_NOTE_CHARS + 1)),
                    prompt: None,
                },
            )
            .unwrap_err();
        assert!(matches!(err, CoreError::Invalid(_)));

        let err = ide
            .handoff_selection(
                &shell,
                IdeSelectionHandoff {
                    thread_id: None,
                    project_id: None,
                    path: "src/main.rs".into(),
                    line: 10,
                    end_line: None,
                    excerpt: None,
                    language: None,
                    diagnostic: None,
                    prompt: Some("p".repeat(MAX_NOTE_CHARS + 1)),
                },
            )
            .unwrap_err();
        assert!(matches!(err, CoreError::Invalid(_)));

        // Oversized or control-char project_id, thread_id and language rejected
        for bad_handoff in [
            IdeSelectionHandoff {
                thread_id: Some("t".repeat(MAX_ID_CHARS + 1)),
                project_id: None,
                path: "src/main.rs".into(),
                line: 10,
                end_line: None,
                excerpt: None,
                language: None,
                diagnostic: None,
                prompt: None,
            },
            IdeSelectionHandoff {
                thread_id: Some("thread\x00-1".into()),
                project_id: None,
                path: "src/main.rs".into(),
                line: 10,
                end_line: None,
                excerpt: None,
                language: None,
                diagnostic: None,
                prompt: None,
            },
            IdeSelectionHandoff {
                thread_id: None,
                project_id: Some("p".repeat(MAX_ID_CHARS + 1)),
                path: "src/main.rs".into(),
                line: 10,
                end_line: None,
                excerpt: None,
                language: None,
                diagnostic: None,
                prompt: None,
            },
            IdeSelectionHandoff {
                thread_id: None,
                project_id: Some("proj\r1".into()),
                path: "src/main.rs".into(),
                line: 10,
                end_line: None,
                excerpt: None,
                language: None,
                diagnostic: None,
                prompt: None,
            },
            IdeSelectionHandoff {
                thread_id: None,
                project_id: None,
                path: "src/main.rs".into(),
                line: 10,
                end_line: None,
                excerpt: None,
                language: Some("l".repeat(MAX_LANGUAGE_CHARS + 1)),
                diagnostic: None,
                prompt: None,
            },
            IdeSelectionHandoff {
                thread_id: None,
                project_id: None,
                path: "src/main.rs".into(),
                line: 10,
                end_line: None,
                excerpt: None,
                language: Some("rust\n".into()),
                diagnostic: None,
                prompt: None,
            },
        ] {
            assert!(matches!(
                ide.handoff_selection(&shell, bad_handoff),
                Err(CoreError::Invalid(_))
            ));
        }

        // Valid handoff publishes event
        let handoff = IdeSelectionHandoff {
            thread_id: Some("thread-1".into()),
            project_id: Some("proj-1".into()),
            path: "src/main.rs".into(),
            line: 12,
            end_line: Some(18),
            excerpt: Some("fn main() {}".into()),
            language: Some("rust".into()),
            diagnostic: Some("unused variable".into()),
            prompt: Some("Explain this warning".into()),
        };
        ide.handoff_selection(&shell, handoff.clone()).unwrap();
        assert_eq!(
            watch.events.try_recv().unwrap(),
            ShellEvent::IdeSelectionHandoff { handoff }
        );
    }

    #[test]
    fn handoff_refuses_when_unavailable() {
        let ide = IdeState::new(false, None);
        let shell = ShellBridge::default();
        let err = ide
            .handoff_selection(
                &shell,
                IdeSelectionHandoff {
                    thread_id: None,
                    project_id: None,
                    path: "src/main.rs".into(),
                    line: 1,
                    end_line: None,
                    excerpt: None,
                    language: None,
                    diagnostic: None,
                    prompt: None,
                },
            )
            .unwrap_err();
        assert!(matches!(err, CoreError::Invalid(msg) if msg == IDE_UNAVAILABLE_REASON));
    }
}
