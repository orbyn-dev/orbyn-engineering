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

/// Appends active channel-bot write scopes, merging channel-owned paths and worker thread
/// fallback into any existing live-attempt scope for the same task so deduplication never drops
/// channel-delegated write scopes or suppresses cross-bot `write_overlap` notices.
pub(super) fn append_bot_write_scopes<'a>(
    core: &Core,
    bots: &'a [orbyn_contracts::DelegatedBotSummary],
    scopes: &mut Vec<WriteScope<'a>>,
) {
    for bot in bots {
        if !matches!(
            bot.state,
            orbyn_contracts::BotSessionState::Executing
                | orbyn_contracts::BotSessionState::Acquiring
                | orbyn_contracts::BotSessionState::Compacting
        ) {
            continue;
        }
        let worker = bot.worker_thread_id.as_deref();
        if let Some(active_task_id) = bot.active_task_id.as_deref()
            && let Some(existing) = scopes.iter_mut().find(|s| s.task_id == active_task_id)
        {
            for path in &bot.owned_paths {
                if !existing.declared.contains(path) {
                    existing.declared.push(path.clone());
                }
            }
            if existing.worker_thread_id.is_none()
                && let Some(worker) = worker
            {
                existing.worker_thread_id = Some(worker);
                existing.observed = observed_changes(core, Some(worker));
            }
            continue;
        }
        if bot.owned_paths.is_empty() {
            continue;
        }
        let task_id = bot.active_task_id.as_deref().unwrap_or(bot.bot_id.as_str());
        scopes.push(WriteScope {
            owner: &bot.bot_name,
            step_id: None,
            task_id,
            bot_id: &bot.bot_id,
            worker_thread_id: worker,
            declared: bot.owned_paths.clone(),
            observed: observed_changes(core, worker),
        });
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use orbyn_contracts::{CrewGoal, DelegatedBotSummary};
    use serde_json::json;

    use super::super::notices::f3_f4_f5_notices;
    use crate::app::{Core, CoreConfig};

    #[test]
    fn f3_f4_f5_notices_deduplicates_channel_bot_already_in_live_attempts() {
        let dir = crate::testing::TempDir::new();
        let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
        cfg.crew_preview = true;
        let core = Core::open(cfg).unwrap();

        let project = core
            .store
            .add_project(crate::store::NewProject {
                path: &dir.path().to_string_lossy(),
                name: "p",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "test").unwrap();
        let worker = core
            .store
            .create_thread(crate::store::NewThread {
                project_id: project.id,
                title: "worker".into(),
                engine: "codex".into(),
                model: Some("gpt-5".into()),
                cwd: dir.path().to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let run = core
            .store
            .admit_run(crate::store::Admission {
                thread_id: &worker.id,
                prompt: "work",
                actor: "crew",
            })
            .unwrap();
        rusqlite::Connection::open(dir.path().join("orbyn.sqlite3"))
            .unwrap()
            .execute(
                "INSERT INTO run_file_changes (run_id, path, before_state, after_state, before_bytes, after_bytes, recorded_at)
                 VALUES (?1, 'src/api.rs', 'missing', 'present', NULL, X'61', '2026-01-01T00:00:00Z')",
                rusqlite::params![run.id],
            )
            .unwrap();

        let goal: CrewGoal = serde_json::from_value(json!({
            "id": "goal-1",
            "plan": {
                "objective": "Ship api",
                "acceptance": "Tests pass",
                "delivery": "patch",
                "steps": [
                    { "id": "work-1", "title": "Edit api", "kind": "work", "depends_on": [] }
                ]
            },
            "state": "active",
            "attempts": [
                {
                    "task_id": "task-same",
                    "step_id": "work-1",
                    "bot_id": "backend",
                    "bot_name": "Backend",
                    "reason": "owns api",
                    "state": "running",
                    "queued_at": "2026-01-01T00:00:00Z"
                }
            ],
            "created_at": "2026-01-01T00:00:00Z",
            "updated_at": "2026-01-01T00:00:00Z"
        }))
        .unwrap();
        let bot = DelegatedBotSummary {
            thread_id: "lead-1".into(),
            bot_id: "backend".into(),
            bot_name: "Backend".into(),
            role: orbyn_contracts::CrewBotRole::Builder,
            face_shape: orbyn_contracts::BotFaceShape::Circle,
            face_style: orbyn_contracts::BotFaceStyle::default(),
            face_color: "#000000".into(),
            state: orbyn_contracts::BotSessionState::Executing,
            status_label: "Working".into(),
            active_task_id: Some("task-same".into()),
            queue_depth: 0,
            worker_thread_id: Some(worker.id.clone()),
            worktree: None,
            owned_paths: vec!["src/api.rs".into()],
            context_percent: None,
            active_tool_calls: Vec::new(),
            last_error: None,
            last_summary: None,
            subagents: None,
            helpers: Vec::new(),
            attempt_id: Some("task-same".into()),
            attempt_number: Some(1),
            started_at: None,
            ended_at: None,
            workspace: None,
        };
        let mut task_workers = BTreeMap::new();
        task_workers.insert("task-same".into(), worker.id.clone());

        let notices = f3_f4_f5_notices(
            &core,
            Some(&goal),
            None,
            &[bot],
            &task_workers,
            &BTreeMap::new(),
        );
        assert!(
            notices.iter().all(|n| n.code != "write_overlap"),
            "same task in live_attempts and channel bots must not produce self write_overlap: {notices:?}"
        );
    }

    #[test]
    fn f3_f4_f5_notices_merges_channel_bot_scope_into_live_attempt_for_cross_bot_overlap() {
        let dir = crate::testing::TempDir::new();
        let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
        cfg.crew_preview = true;
        let core = Core::open(cfg).unwrap();

        let project = core
            .store
            .add_project(crate::store::NewProject {
                path: &dir.path().to_string_lossy(),
                name: "p",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "test").unwrap();
        let worker_a = core
            .store
            .create_thread(crate::store::NewThread {
                project_id: project.id.clone(),
                title: "worker-a".into(),
                engine: "codex".into(),
                model: Some("gpt-5".into()),
                cwd: dir.path().to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let run_a = core
            .store
            .admit_run(crate::store::Admission {
                thread_id: &worker_a.id,
                prompt: "work-a",
                actor: "crew",
            })
            .unwrap();
        rusqlite::Connection::open(dir.path().join("orbyn.sqlite3"))
            .unwrap()
            .execute(
                "INSERT INTO run_file_changes (run_id, path, before_state, after_state, before_bytes, after_bytes, recorded_at)
                 VALUES (?1, 'src/observed.rs', 'missing', 'present', NULL, X'61', '2026-01-01T00:00:00Z')",
                rusqlite::params![run_a.id],
            )
            .unwrap();

        // Channel-delegated goal attempt has NO crew_brief, NO crew_leases, and NO task_workers entry.
        let goal: CrewGoal = serde_json::from_value(json!({
            "id": "goal-1",
            "plan": {
                "objective": "Ship api",
                "acceptance": "Tests pass",
                "delivery": "patch",
                "steps": [
                    { "id": "work-1", "title": "Edit api", "kind": "work", "depends_on": [] }
                ]
            },
            "state": "active",
            "attempts": [
                {
                    "task_id": "task-a",
                    "step_id": "work-1",
                    "bot_id": "backend",
                    "bot_name": "Backend",
                    "reason": "owns api",
                    "state": "running",
                    "queued_at": "2026-01-01T00:00:00Z"
                }
            ],
            "created_at": "2026-01-01T00:00:00Z",
            "updated_at": "2026-01-01T00:00:00Z"
        }))
        .unwrap();
        let make_bot = |bot_id: &str,
                        bot_name: &str,
                        task_id: &str,
                        worker_id: Option<String>,
                        owned_paths: Vec<String>| DelegatedBotSummary {
            thread_id: "lead-1".into(),
            bot_id: bot_id.into(),
            bot_name: bot_name.into(),
            role: orbyn_contracts::CrewBotRole::Builder,
            face_shape: orbyn_contracts::BotFaceShape::Circle,
            face_style: orbyn_contracts::BotFaceStyle::default(),
            face_color: "#000000".into(),
            state: orbyn_contracts::BotSessionState::Executing,
            status_label: "Working".into(),
            active_task_id: Some(task_id.into()),
            queue_depth: 0,
            worker_thread_id: worker_id,
            worktree: None,
            owned_paths,
            context_percent: None,
            active_tool_calls: Vec::new(),
            last_error: None,
            last_summary: None,
            subagents: None,
            helpers: Vec::new(),
            attempt_id: Some(task_id.into()),
            attempt_number: Some(1),
            started_at: None,
            ended_at: None,
            workspace: None,
        };

        // Case 1: Cross-bot overlap on channel-owned path `src/api.rs` must be detected, with zero self-overlap.
        let bot_a = make_bot(
            "backend",
            "Backend",
            "task-a",
            Some(worker_a.id.clone()),
            vec!["src/api.rs".into()],
        );
        let bot_b = make_bot(
            "frontend",
            "Frontend",
            "task-b",
            None,
            vec!["src/api.rs".into()],
        );
        let notices = f3_f4_f5_notices(
            &core,
            Some(&goal),
            None,
            &[bot_a.clone(), bot_b],
            &BTreeMap::new(),
            &BTreeMap::new(),
        );
        let overlaps: Vec<_> = notices
            .iter()
            .filter(|n| n.code == "write_overlap")
            .collect();
        assert_eq!(
            overlaps.len(),
            1,
            "expected 1 cross-bot overlap: {overlaps:?}"
        );
        assert!(
            overlaps[0].reason.contains("Backend")
                && overlaps[0].reason.contains("Frontend")
                && overlaps[0].reason.contains("src/api.rs"),
            "{:?}",
            overlaps[0]
        );

        // Case 2: Cross-bot overlap via worker_thread_id fallback (`observed_changes` on `src/observed.rs`).
        let bot_c = make_bot(
            "frontend",
            "Frontend",
            "task-c",
            None,
            vec!["src/observed.rs".into()],
        );
        let notices2 = f3_f4_f5_notices(
            &core,
            Some(&goal),
            None,
            &[bot_a, bot_c],
            &BTreeMap::new(),
            &BTreeMap::new(),
        );
        let overlaps2: Vec<_> = notices2
            .iter()
            .filter(|n| n.code == "write_overlap")
            .collect();
        assert_eq!(
            overlaps2.len(),
            1,
            "expected 1 cross-bot overlap from fallback worker_thread_id: {overlaps2:?}"
        );
        assert!(
            overlaps2[0].reason.contains("Backend")
                && overlaps2[0].reason.contains("Frontend")
                && overlaps2[0].reason.contains("src/observed.rs"),
            "{:?}",
            overlaps2[0]
        );
    }
}
