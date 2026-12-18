//! K8-a start-of-run instruction scope hints.
//!
//! The hint list is what `project::instructions::discover` scopes nested instruction
//! files to. It combines Crew task write scopes (brief write files, effective owned
//! paths and live write leases) with observed changed paths from the thread's recent
//! runs, so an ordinary follow-up whose earlier attempt touched `src/` also resolves
//! `src/AGENTS.md`. Hints are bounded, deduplicated by their validated scope directory
//! and never carry content. A running attempt keeps the list it started with; a new
//! attempt resolves it again.

use std::collections::HashSet;
use std::path::Path;

use orbyn_contracts::{ChangeStatus, LeaseMode, Thread};

use crate::app::Core;
use crate::project::instructions::{MAX_SCOPE_DIRS, scope_dir_for};
use crate::store::{CrewTask, Store};

/// Most observed changed paths read from recent runs for one attempt.
pub(crate) const MAX_CHANGED_PATHS: usize = 32;
/// Most recent runs walked for observed changed paths.
const MAX_OBSERVED_RUNS: usize = 4;

/// Start-of-run hints for a Core that may own Crew state: Crew brief write scopes,
/// effective owned paths and live write leases, plus observed changed paths for any run.
/// `checkout` is the trusted tree; every candidate is validated through `scope_dir_for`.
impl Core {
    pub(crate) fn scope_hints_for_run(
        &self,
        thread: &Thread,
        crew_task: Option<&CrewTask>,
        checkout: &Path,
    ) -> Vec<String> {
        let owned_paths = self
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .last_owned_paths_by_child
            .get(&thread.id)
            .cloned()
            .unwrap_or_default();
        let live_write_leases: Vec<String> = match crew_task {
            Some(task) => self
                .live_crew_leases(&task.crew_id, crate::util::unix_now())
                .map(|live| {
                    live.into_iter()
                        .filter(|(task_id, lease)| {
                            task_id == &task.id && lease.mode == LeaseMode::Write
                        })
                        .flat_map(|(_, lease)| {
                            lease
                                .paths
                                .into_iter()
                                .map(|path| path.as_str().to_owned())
                                .collect::<Vec<_>>()
                        })
                        .collect()
                })
                .unwrap_or_default(),
            None => Vec::new(),
        };
        collect_scope_hints(
            &self.store,
            thread,
            crew_task,
            &owned_paths,
            &live_write_leases,
            checkout,
        )
    }
}

/// The ordinary-run path when no Crew group is bound (for example a Core opened
/// without the Crew host): observed changed paths still resolve nested instructions.
pub(crate) fn scope_hints_without_crew(
    store: &Store,
    thread: &Thread,
    checkout: &Path,
) -> Vec<String> {
    collect_scope_hints(store, thread, None, &[], &[], checkout)
}

/// Build the bounded hint list. Order is Crew brief write files, effective owned paths,
/// live write leases, then observed changed paths; each candidate becomes its validated
/// scope directory and duplicates keep the first position. Invalid paths are dropped by
/// `scope_dir_for` (absolute, parent segments, drive/colon, control characters), never
/// rewritten here.
pub(crate) fn collect_scope_hints(
    store: &Store,
    thread: &Thread,
    crew_task: Option<&CrewTask>,
    owned_paths: &[String],
    live_write_lease_paths: &[String],
    checkout: &Path,
) -> Vec<String> {
    let mut raw: Vec<String> = Vec::new();
    if let Some(task) = crew_task
        && let Ok(Some(brief)) = store.crew_brief(&task.id)
    {
        raw.extend(brief.write_paths().map(|path| path.as_str().to_owned()));
    }
    raw.extend(owned_paths.iter().cloned());
    raw.extend(live_write_lease_paths.iter().cloned());
    raw.extend(observed_changed_paths(store, thread));

    let mut seen: HashSet<String> = HashSet::new();
    let mut hints: Vec<String> = Vec::new();
    for candidate in raw {
        let Some(scope) = scope_dir_for(checkout, &candidate) else {
            continue;
        };
        if seen.insert(scope.clone()) {
            hints.push(scope);
            if hints.len() >= MAX_SCOPE_DIRS {
                break;
            }
        }
    }
    hints
}

/// Changed paths of the runs before the active attempt, newest first, bounded. The
/// active run has not observed changes yet; it is never its own hint source. A path
/// with `Unchanged` status is not a change; a partial/unknown change still counts.
pub(crate) fn observed_changed_paths(store: &Store, thread: &Thread) -> Vec<String> {
    // The attempt being started is the thread's newest run. The `Thread` snapshot the
    // start path holds may predate admission and have no `active_run`, so ask the store
    // first; then walk the runs before it.
    let Some(mut cursor) = store
        .latest_run(&thread.id)
        .ok()
        .flatten()
        .map(|run| run.id)
        .or_else(|| thread.active_run.as_ref().map(|run| run.id.clone()))
    else {
        return Vec::new();
    };
    let mut paths: Vec<String> = Vec::new();
    for _ in 0..MAX_OBSERVED_RUNS {
        let Some(previous) = store.previous_run(&thread.id, &cursor).ok().flatten() else {
            break;
        };
        if let Ok(files) = store.changed_files(&previous) {
            for file in files {
                if matches!(file.status, ChangeStatus::Unchanged) || paths.contains(&file.path) {
                    continue;
                }
                paths.push(file.path);
                if paths.len() >= MAX_CHANGED_PATHS {
                    return paths;
                }
            }
        }
        cursor = previous;
    }
    paths
}
