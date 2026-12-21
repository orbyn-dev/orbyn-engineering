//! Persistent memory entries: project-scoped and personal lessons remembered across sessions,
//! pending agent suggestions ("Needs you") and 10-second Undo soft-deletes.

use orbyn_contracts::{
    CreateMemoryInput, MemoryEntry, MemoryList, MemoryScope, MemoryStatus, UpdateMemoryInput,
};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::profiles::clean;
use crate::redaction::Redactor;
pub use crate::store::MemoryFilter;
use crate::store::{NewMemory, RULE_PROPOSAL_SAVED_BY};

pub const TITLE_MAX: usize = 200;
pub const LESSON_MAX: usize = 2000;
pub const WHY_MAX: usize = 2000;
pub const SAVED_BY_MAX: usize = 80;

pub const SECRET_REFUSAL: &str =
    "Not saved: this looks like it holds a secret. Edit it and save again.";

fn refuse_if_secret(text: &str) -> Result<()> {
    if Redactor::locked().class_of(text).is_some() {
        return Err(CoreError::Refused {
            status: 400,
            code: "secret_refused",
            message: SECRET_REFUSAL.to_owned(),
            detail: serde_json::Value::Null,
        });
    }
    Ok(())
}

fn clean_title(title: &str) -> Result<String> {
    let cleaned = clean("title", title, TITLE_MAX, 1, false)?;
    refuse_if_secret(&cleaned)?;
    Ok(cleaned)
}

fn clean_lesson(lesson: &str) -> Result<String> {
    let cleaned = clean("lesson", lesson, LESSON_MAX, 1, true)?;
    refuse_if_secret(&cleaned)?;
    Ok(cleaned)
}

fn clean_why(why: &str) -> Result<String> {
    let cleaned = clean("why", why, WHY_MAX, 0, true)?;
    refuse_if_secret(&cleaned)?;
    Ok(cleaned)
}

fn clean_saved_by(saved_by: Option<&str>) -> Result<(String, MemoryStatus)> {
    let Some(raw) = saved_by.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(("user".to_owned(), MemoryStatus::Approved));
    };
    let cleaned = clean("saved_by", raw, SAVED_BY_MAX, 1, false)?;
    refuse_if_secret(&cleaned)?;
    if cleaned.eq_ignore_ascii_case(RULE_PROPOSAL_SAVED_BY) {
        return Err(CoreError::Invalid(format!(
            "saved_by: `{RULE_PROPOSAL_SAVED_BY}` is reserved."
        )));
    }
    let status = if cleaned.eq_ignore_ascii_case("user") || cleaned.eq_ignore_ascii_case("you") {
        MemoryStatus::Approved
    } else {
        MemoryStatus::Pending
    };
    Ok((cleaned, status))
}

impl Core {
    /// Lists live memory entries matching `filter`, with overall pending/total counts.
    pub fn list_memories(&self, filter: MemoryFilter) -> Result<MemoryList> {
        let (entries, pending_count, total_count) = self.store.list_memories(&filter)?;
        Ok(MemoryList {
            entries,
            pending_count,
            total_count,
            mcp_running: true,
        })
    }

    /// Reads one live memory entry by id.
    pub fn get_memory(&self, id: &str) -> Result<MemoryEntry> {
        self.store.get_memory(id)
    }

    /// Validates and saves a new memory entry. When `saved_by` is omitted or `"user"`,
    /// the entry starts `approved`; otherwise it starts `pending` for person review.
    pub fn create_memory(&self, input: &CreateMemoryInput) -> Result<MemoryEntry> {
        let title = clean_title(&input.title)?;
        let lesson = clean_lesson(&input.lesson)?;
        let why = match input.why.as_deref() {
            Some(text) => clean_why(text)?,
            None => String::new(),
        };
        let (saved_by, status) = clean_saved_by(input.saved_by.as_deref())?;

        let project_id = match input.scope {
            MemoryScope::Project => {
                let id = input
                    .project_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                    .ok_or_else(|| {
                        CoreError::Invalid("project_id: required for a project memory.".into())
                    })?;
                self.store.project(id)?;
                Some(id.to_owned())
            }
            MemoryScope::Personal => {
                if input
                    .project_id
                    .as_deref()
                    .is_some_and(|id| !id.trim().is_empty())
                {
                    return Err(CoreError::Invalid(
                        "project_id: must be empty for a personal memory.".into(),
                    ));
                }
                None
            }
        };

        self.store.create_memory(NewMemory {
            title,
            lesson,
            why,
            scope: input.scope,
            project_id,
            saved_by,
            status,
        })
    }

    /// Updates editable text fields of a live memory entry.
    pub fn update_memory(&self, id: &str, input: &UpdateMemoryInput) -> Result<MemoryEntry> {
        let title = input.title.as_deref().map(clean_title).transpose()?;
        let lesson = input.lesson.as_deref().map(clean_lesson).transpose()?;
        let why = input.why.as_deref().map(clean_why).transpose()?;
        self.store
            .update_memory(id, title.as_deref(), lesson.as_deref(), why.as_deref())
    }

    /// Approves a pending memory suggestion, moving `pending` -> `approved`.
    pub fn approve_memory(&self, id: &str) -> Result<MemoryEntry> {
        self.store.approve_memory(id)
    }

    /// Soft-deletes a memory entry so it can be restored within the 10-second Undo window.
    pub fn forget_memory(&self, id: &str) -> Result<MemoryEntry> {
        self.store.forget_memory(id)
    }

    /// Restores a soft-deleted memory entry within its 10-second Undo window.
    pub fn restore_memory(&self, id: &str) -> Result<MemoryEntry> {
        self.store.restore_memory(id)
    }

    /// Discards a pending memory suggestion (hard-delete), or soft-deletes if already saved.
    pub fn discard_memory(&self, id: &str) -> Result<()> {
        self.store.discard_memory(id)
    }
}

#[cfg(test)]
mod tests {
    use orbyn_contracts::{CreateMemoryInput, MemoryScope, MemoryStatus, UpdateMemoryInput};

    use super::*;
    use crate::app::CoreConfig;
    use crate::store::NewProject;
    use crate::testing::TempDir;

    struct Fixture {
        core: Core,
        project_id: String,
        other_project_id: String,
        _dir: TempDir,
    }

    fn fixture() -> Fixture {
        let dir = TempDir::new();
        let config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        let core = Core::open(config).unwrap();
        let p1 = dir.path().join("p1");
        let p2 = dir.path().join("p2");
        std::fs::create_dir_all(&p1).unwrap();
        std::fs::create_dir_all(&p2).unwrap();
        let project = core
            .store
            .add_project(NewProject {
                path: &p1.to_string_lossy(),
                name: "alpha",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let other = core
            .store
            .add_project(NewProject {
                path: &p2.to_string_lossy(),
                name: "beta",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        Fixture {
            core,
            project_id: project.id,
            other_project_id: other.id,
            _dir: dir,
        }
    }

    #[test]
    fn create_list_filter_and_project_scoping() {
        let f = fixture();
        let proj = f
            .core
            .create_memory(&CreateMemoryInput {
                title: "  Run cargo-remote on Mac  ".into(),
                lesson: "Use output/cargo-remote.sh for Linux suites.".into(),
                why: Some("Mac has no Linux target".into()),
                scope: MemoryScope::Project,
                project_id: Some(f.project_id.clone()),
                saved_by: None,
            })
            .unwrap();
        assert_eq!(proj.title, "Run cargo-remote on Mac");
        assert_eq!(proj.status, MemoryStatus::Approved);
        assert_eq!(proj.saved_by, "user");
        assert_eq!(proj.project_id.as_deref(), Some(f.project_id.as_str()));

        let personal = f
            .core
            .create_memory(&CreateMemoryInput {
                title: "Prefer concise diffs".into(),
                lesson: "Keep unrelated lines untouched.".into(),
                why: None,
                scope: MemoryScope::Personal,
                project_id: None,
                saved_by: Some("claude".into()),
            })
            .unwrap();
        assert_eq!(personal.status, MemoryStatus::Pending);
        assert_eq!(personal.saved_by, "claude");
        assert_eq!(personal.project_id, None);

        let all = f.core.list_memories(MemoryFilter::default()).unwrap();
        assert_eq!(all.total_count, 2);
        assert_eq!(all.pending_count, 1);
        assert!(all.mcp_running);
        assert_eq!(all.entries.len(), 2);

        let by_project = f
            .core
            .list_memories(MemoryFilter {
                scope: Some(MemoryScope::Project),
                project_id: Some(f.project_id.clone()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(by_project.entries.len(), 1);
        assert_eq!(by_project.entries[0].id, proj.id);

        let other_project = f
            .core
            .list_memories(MemoryFilter {
                scope: Some(MemoryScope::Project),
                project_id: Some(f.other_project_id.clone()),
                ..Default::default()
            })
            .unwrap();
        assert!(other_project.entries.is_empty());
        assert_eq!(other_project.total_count, 2);

        let by_query = f
            .core
            .list_memories(MemoryFilter {
                q: Some("cargo-remote".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(by_query.entries.len(), 1);
        assert_eq!(by_query.entries[0].id, proj.id);

        let by_agent = f
            .core
            .list_memories(MemoryFilter {
                saved_by: Some("claude".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(by_agent.entries.len(), 1);
        assert_eq!(by_agent.entries[0].id, personal.id);
    }

    #[test]
    fn approve_update_forget_restore_and_discard() {
        let f = fixture();
        let pending = f
            .core
            .create_memory(&CreateMemoryInput {
                title: "Use tokens only".into(),
                lesson: "Never hardcode hex colors in feature CSS.".into(),
                why: Some("Fails tokens.test.ts".into()),
                scope: MemoryScope::Project,
                project_id: Some(f.project_id.clone()),
                saved_by: Some("codex".into()),
            })
            .unwrap();
        assert_eq!(pending.status, MemoryStatus::Pending);

        let approved = f.core.approve_memory(&pending.id).unwrap();
        assert_eq!(approved.status, MemoryStatus::Approved);

        let updated = f
            .core
            .update_memory(
                &pending.id,
                &UpdateMemoryInput {
                    title: Some("Use CSS tokens only".into()),
                    lesson: None,
                    why: Some("Fails tokens.test.ts and contrast checks".into()),
                },
            )
            .unwrap();
        assert_eq!(updated.title, "Use CSS tokens only");
        assert_eq!(updated.lesson, "Never hardcode hex colors in feature CSS.");
        assert_eq!(updated.why, "Fails tokens.test.ts and contrast checks");

        // Forget + restore works within the 10-second Undo window.
        f.core.forget_memory(&pending.id).unwrap();
        assert!(matches!(
            f.core.get_memory(&pending.id),
            Err(CoreError::NotFound(_))
        ));
        let restored = f.core.restore_memory(&pending.id).unwrap();
        assert_eq!(restored.id, pending.id);
        assert_eq!(
            f.core.get_memory(&pending.id).unwrap().title,
            "Use CSS tokens only"
        );

        // Restoring a live (non-deleted) memory returns Gone.
        assert!(matches!(
            f.core.restore_memory(&pending.id),
            Err(CoreError::Gone(_))
        ));

        // Discarding a pending memory removes it cleanly.
        let suggestion = f
            .core
            .create_memory(&CreateMemoryInput {
                title: "Suggestion".into(),
                lesson: "Discard me".into(),
                why: None,
                scope: MemoryScope::Personal,
                project_id: None,
                saved_by: Some("claude".into()),
            })
            .unwrap();
        f.core.discard_memory(&suggestion.id).unwrap();
        assert!(matches!(
            f.core.get_memory(&suggestion.id),
            Err(CoreError::NotFound(_))
        ));
        assert!(matches!(
            f.core.restore_memory(&suggestion.id),
            Err(CoreError::NotFound(_))
        ));
    }

    #[test]
    fn validation_and_secret_refusal() {
        let f = fixture();
        // Empty title.
        assert!(matches!(
            f.core.create_memory(&CreateMemoryInput {
                title: "   ".into(),
                lesson: "valid lesson".into(),
                why: None,
                scope: MemoryScope::Personal,
                project_id: None,
                saved_by: None,
            }),
            Err(CoreError::Invalid(_))
        ));
        // Over-long title (> 200).
        assert!(matches!(
            f.core.create_memory(&CreateMemoryInput {
                title: "a".repeat(TITLE_MAX + 1),
                lesson: "valid lesson".into(),
                why: None,
                scope: MemoryScope::Personal,
                project_id: None,
                saved_by: None,
            }),
            Err(CoreError::Invalid(_))
        ));
        // Missing project_id for project scope.
        assert!(matches!(
            f.core.create_memory(&CreateMemoryInput {
                title: "valid".into(),
                lesson: "valid lesson".into(),
                why: None,
                scope: MemoryScope::Project,
                project_id: None,
                saved_by: None,
            }),
            Err(CoreError::Invalid(_))
        ));
        // Unknown project_id for project scope.
        assert!(matches!(
            f.core.create_memory(&CreateMemoryInput {
                title: "valid".into(),
                lesson: "valid lesson".into(),
                why: None,
                scope: MemoryScope::Project,
                project_id: Some("missing-project".into()),
                saved_by: None,
            }),
            Err(CoreError::NotFound(_))
        ));
        // Personal scope rejects project_id.
        assert!(matches!(
            f.core.create_memory(&CreateMemoryInput {
                title: "valid".into(),
                lesson: "valid lesson".into(),
                why: None,
                scope: MemoryScope::Personal,
                project_id: Some(f.project_id.clone()),
                saved_by: None,
            }),
            Err(CoreError::Invalid(_))
        ));
        // Secret text is refused.
        let secret = format!("sk-{}", "a1b2c3d4e5f6g7h8i9j0k1l2m3n4o5p6q7r8s9t0");
        assert!(matches!(
            f.core.create_memory(&CreateMemoryInput {
                title: "API key".into(),
                lesson: format!("Use token {secret}"),
                why: None,
                scope: MemoryScope::Personal,
                project_id: None,
                saved_by: None,
            }),
            Err(CoreError::Refused {
                status: 400,
                code: "secret_refused",
                ..
            })
        ));
    }
}
