//! Active-session overlap fencing shared by explorer writes, Code writes, and worktree listings.

use std::path::{Path, PathBuf};

use orbyn_contracts::{ExplorerReadOnlyReason, Thread};

use super::super::{CoreError, Result, plain};

impl crate::app::Core {
    /// Include live consoles outside the project so shared checkout locks remain visible.
    pub(in crate::project::explorer) fn explorer_session_candidates(
        &self,
        project_id: &str,
    ) -> Result<Vec<Thread>> {
        let consoles = self
            .terminals
            .live_owners_named(crate::agents::console::CONSOLE_TERMINAL);
        self.store.explorer_threads(project_id, &consoles)
    }
}

/// Whether a thread currently holds an active run or an open engine console.
pub(in crate::project::explorer) fn is_session_active(
    terminals: &crate::host::terminal::TerminalManager,
    thread: &Thread,
) -> bool {
    thread.active_run.is_some() || crate::agents::console::console_alive(terminals, &thread.id)
}

/// Finds the first active session whose actual checkout overlaps `roots`, without
/// false cross-project locks when unrelated repositories happen to be nested on disk.
pub(in crate::project::explorer) fn active_blocker_from<'a>(
    store: &crate::store::Store,
    terminals: &crate::host::terminal::TerminalManager,
    threads: &'a [Thread],
    project_id: &str,
    roots: &[PathBuf],
    managed_owner: Option<&str>,
) -> Result<Option<&'a Thread>> {
    for thread in threads {
        if !is_session_active(terminals, thread) {
            continue;
        }
        if managed_owner == Some(thread.id.as_str()) {
            return Ok(Some(thread));
        }
        let cwd = plain(Path::new(&thread.cwd));
        let real = crate::util::canonicalize(&cwd).unwrap_or_else(|_| cwd.clone());
        if roots.iter().any(|root| *root == cwd || *root == real) {
            return Ok(Some(thread));
        }
        if store.thread_repos(&thread.id)?.iter().any(|record| {
            let wt = plain(Path::new(&record.worktree_path));
            let wt_real = crate::util::canonicalize(&wt).unwrap_or_else(|_| wt.clone());
            roots.iter().any(|root| *root == wt || *root == wt_real)
        }) {
            return Ok(Some(thread));
        }
        if thread.project_id == project_id {
            let distinct_worktree = thread.worktree.as_ref().is_some_and(|wt| {
                let wt_path = plain(Path::new(&wt.path));
                let wt_real =
                    crate::util::canonicalize(&wt_path).unwrap_or_else(|_| wt_path.clone());
                !roots
                    .iter()
                    .any(|root| *root == wt_path || *root == wt_real)
            });
            if !distinct_worktree
                && roots
                    .iter()
                    .any(|root| cwd.starts_with(root) || real.starts_with(root))
            {
                return Ok(Some(thread));
            }
        }
    }
    Ok(None)
}

/// Resolves the active session blocking writes in a listed worktree and whether it makes
/// the row read-only for `for_thread`, preferring threads already associated with the worktree.
#[allow(clippy::too_many_arguments)]
pub(in crate::project::explorer) fn worktree_lock<'a>(
    store: &crate::store::Store,
    terminals: &crate::host::terminal::TerminalManager,
    here: &[&'a Thread],
    all_threads: &'a [Thread],
    project_id: &str,
    roots: &[PathBuf],
    managed_owner: Option<&str>,
    for_thread: Option<&str>,
) -> Result<(Option<&'a Thread>, Option<ExplorerReadOnlyReason>)> {
    let blocker = if let Some(active) = here
        .iter()
        .copied()
        .find(|thread| is_session_active(terminals, thread))
    {
        Some(active)
    } else {
        active_blocker_from(
            store,
            terminals,
            all_threads,
            project_id,
            roots,
            managed_owner,
        )?
    };
    let reason = blocker
        .filter(|thread| {
            thread.project_id != project_id || for_thread.is_some_and(|id| id != thread.id)
        })
        .map(|_| ExplorerReadOnlyReason::OtherSession);
    Ok((blocker, reason))
}

/// Refuses when a run is going or an engine console is open in a checkout overlapping
/// `roots`. No thread id exempts a run; a person's own terminal does not count.
pub(in crate::project::explorer) fn refuse_active_sessions(
    store: &crate::store::Store,
    terminals: &crate::host::terminal::TerminalManager,
    project_id: &str,
    roots: &[PathBuf],
    managed_owner: Option<&str>,
) -> Result<()> {
    let threads = store.list_threads(None, false)?;
    if active_blocker_from(store, terminals, &threads, project_id, roots, managed_owner)?.is_some()
    {
        return Err(CoreError::PolicyDenied(
            "This worktree has an active session.".into(),
        ));
    }
    Ok(())
}
