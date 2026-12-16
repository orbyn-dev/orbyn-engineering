//! F3 overlap detection: compare declared write scopes and observed changed files across live
//! attempts. Only writers compete; a reviewer's read of a write path is intentional review, not
//! a conflicting write.

use crate::app::Core;
use crate::crew::bot_drain::paths_overlap;

/// One live attempt's write evidence. Declared paths come from the brief/lease/owned paths;
/// observed paths come from the files the worker's run actually changed.
#[derive(Clone, Debug)]
pub(crate) struct WriteScope<'a> {
    /// Owner label shown to a person (the bot name).
    pub owner: &'a str,
    /// The goal step when the attempt belongs to the shared board.
    pub step_id: Option<&'a str>,
    /// The attempt/task id that owns the work.
    pub task_id: &'a str,
    pub bot_id: &'a str,
    pub worker_thread_id: Option<&'a str>,
    pub declared: Vec<String>,
    pub observed: Vec<String>,
}

impl WriteScope<'_> {
    /// A writer declares a write scope or has already changed a file. A read-only reviewer with
    /// neither is not a competing writer.
    pub fn writes(&self) -> bool {
        !self.declared.is_empty() || !self.observed.is_empty()
    }
}

/// A competing write between two live writers, naming the overlapping path or pair.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WriteConflict {
    pub first: usize,
    pub second: usize,
    pub path: String,
}

fn overlap_path(a: &WriteScope<'_>, b: &WriteScope<'_>) -> Option<String> {
    for left in &a.declared {
        for right in &b.declared {
            if paths_overlap(left, right) {
                return Some(if left == right {
                    left.clone()
                } else {
                    format!("{left} and {right}")
                });
            }
        }
    }
    for left in &a.observed {
        for right in &b.observed {
            if paths_overlap(left, right) {
                return Some(if left == right {
                    left.clone()
                } else {
                    format!("{left} and {right}")
                });
            }
        }
    }
    for observed in &a.observed {
        for declared in &b.declared {
            if paths_overlap(observed, declared) {
                return Some(observed.clone());
            }
        }
    }
    for observed in &b.observed {
        for declared in &a.declared {
            if paths_overlap(observed, declared) {
                return Some(observed.clone());
            }
        }
    }
    None
}

/// Every pair of live writers whose write scope or observed files overlap. Reviewers and
/// read-only research are skipped: they do not declare or change writes.
pub(crate) fn overlapping_writes(scopes: &[WriteScope<'_>]) -> Vec<WriteConflict> {
    let mut conflicts = Vec::new();
    for first in 0..scopes.len() {
        if !scopes[first].writes() {
            continue;
        }
        for second in (first + 1)..scopes.len() {
            if !scopes[second].writes() {
                continue;
            }
            if let Some(path) = overlap_path(&scopes[first], &scopes[second]) {
                conflicts.push(WriteConflict {
                    first,
                    second,
                    path,
                });
            }
        }
    }
    conflicts
}

/// Whether a kept file change actually changed the file (unknown or one-sided snapshots count).
pub(super) fn kept_changed(change: &crate::store::KeptChange) -> bool {
    use crate::store::Snapshot::{Absent, Stored};
    match (&change.before, &change.after) {
        (Absent, Absent) => false,
        (Stored(before), Stored(after)) => before != after,
        _ => true,
    }
}

/// Files the worker's current or latest run actually changed, scoped to that worker thread.
pub(super) fn observed_changes(core: &Core, worker: Option<&str>) -> Vec<String> {
    let Some(worker) = worker else {
        return Vec::new();
    };
    let Ok(thread) = core.store.thread(worker) else {
        return Vec::new();
    };
    let run_id = thread.active_run.map(|run| run.id).or_else(|| {
        core.store
            .latest_run(worker)
            .ok()
            .flatten()
            .map(|run| run.id)
    });
    let Some(run_id) = run_id else {
        return Vec::new();
    };
    core.store
        .kept_changes(&run_id)
        .map(|changes| {
            changes
                .into_iter()
                .filter(kept_changed)
                .map(|change| change.path)
                .collect()
        })
        .unwrap_or_default()
}
