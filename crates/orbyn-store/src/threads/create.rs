//! Thread creation and parent-run linkage.

use orbyn_contracts::{PermissionMode, Thread};
use rusqlite::params;

use crate::error::Result;
use crate::util::{new_id, now};
use crate::{AuditRecord, NewSetup, NewThread, Store, insert_audit, setup, wire_name};

impl Store {
    pub fn create_thread(&self, new: NewThread) -> Result<Thread> {
        let id = new_id();
        self.create_registered_thread(&id, new, None)
    }

    /// Creates a thread, optionally links its `parent_run_id`, and writes `audit`
    /// in the same SQLite transaction so a failure in either leaves neither behind.
    pub fn create_thread_audited(
        &self,
        new: NewThread,
        parent_run_id: Option<&str>,
        audit: &AuditRecord,
    ) -> Result<Thread> {
        let id = new_id();
        self.insert_thread_in(
            &id,
            new,
            None,
            PermissionMode::Supervised,
            parent_run_id,
            Some(audit),
        )
    }

    pub fn create_registered_thread(
        &self,
        id: &str,
        new: NewThread,
        setup: Option<&NewSetup>,
    ) -> Result<Thread> {
        self.create_registered_thread_with_mode(id, new, setup, PermissionMode::Supervised)
    }

    pub fn create_registered_thread_with_mode(
        &self,
        id: &str,
        new: NewThread,
        setup: Option<&NewSetup>,
        permission_mode: PermissionMode,
    ) -> Result<Thread> {
        self.insert_thread_in(id, new, setup, permission_mode, None, None)
    }

    fn insert_thread_in(
        &self,
        id: &str,
        new: NewThread,
        setup: Option<&NewSetup>,
        permission_mode: PermissionMode,
        parent_run_id: Option<&str>,
        audit: Option<&AuditRecord>,
    ) -> Result<Thread> {
        let stamp = now();
        let mode_wire = wire_name(permission_mode)?;
        let worktree = new.worktree.as_ref();
        self.commit(|tx, _| {
            // New threads open at the top of the active list.
            tx.execute(
                "INSERT INTO threads (id, project_id, title, engine, model, cwd,
                    worktree_path, worktree_branch, worktree_base, skill_profile,
                    created_at, updated_at, position, parent_thread_id, relation, scratch, permission_mode, parent_run_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11,
                    (SELECT COALESCE(MIN(position), 0) - 1 FROM threads), ?12, ?13, ?14, ?15, ?16)",
                params![
                    id,
                    new.project_id,
                    new.title,
                    new.engine,
                    new.model,
                    new.cwd,
                    worktree.map(|w| &w.path),
                    worktree.map(|w| &w.branch),
                    worktree.map(|w| &w.base),
                    new.skill_profile,
                    stamp,
                    new.parent_thread_id,
                    new.relation,
                    new.scratch,
                    mode_wire,
                    parent_run_id,
                ],
            )?;
            if let Some(setup) = setup {
                setup::insert(tx, id, &self.epoch, setup)?;
            }
            if let Some(audit) = audit {
                insert_audit(tx, audit)?;
            }
            Ok(())
        })?;
        self.thread(id)
    }

    pub fn set_thread_parent_run(&self, thread_id: &str, parent_run_id: &str) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "UPDATE threads SET parent_run_id = ?2 WHERE id = ?1",
                params![thread_id, parent_run_id],
            )?;
            Ok(())
        })
    }
}
