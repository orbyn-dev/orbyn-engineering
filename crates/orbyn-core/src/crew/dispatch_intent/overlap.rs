use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts::{BotQueueItem, BotSessionState, CrewBotConfig};

use super::canonical_target_repo;
use crate::app::Core;
use crate::crew::bot_drain::{normalize_lease_path, paths_overlap};
use crate::crew::channel_runner::parallel;

/// Candidate work used for advisory overlap warnings.
pub(crate) struct CandidateWork {
    pub thread_id: String,
    pub bot_id: String,
    pub prompt: String,
    pub owned_paths: Vec<String>,
    pub target_repo: Option<String>,
    pub is_writer: bool,
    pub parallel: bool,
    pub worktree_isolated: bool,
}

impl CandidateWork {
    pub(crate) fn new(
        thread_id: &str,
        bot: &CrewBotConfig,
        prompt: &str,
        owned_paths: &[String],
        target_repo: Option<&str>,
        parallel: bool,
    ) -> Self {
        Self {
            thread_id: thread_id.to_owned(),
            bot_id: bot.id.clone(),
            prompt: prompt.to_owned(),
            owned_paths: owned_paths.to_vec(),
            target_repo: canonical_target_repo(target_repo),
            is_writer: bot.worktree_isolated || !owned_paths.is_empty(),
            parallel,
            worktree_isolated: bot.worktree_isolated,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExistingPhase {
    Active,
    Queued,
    Paused,
}

#[derive(Clone, Debug)]
pub(crate) struct ExistingWork {
    pub task_id: String,
    pub thread_id: String,
    pub bot_id: String,
    pub prompt: String,
    pub owned_paths: Vec<String>,
    pub worktree_path: Option<String>,
    pub target_repo: Option<String>,
    pub is_writer: bool,
    pub parallel: bool,
    pub phase: ExistingPhase,
}

fn is_unscoped_write_lease(owned_paths: &[String]) -> bool {
    owned_paths.is_empty()
        || owned_paths.iter().any(|path| {
            let normalized = normalize_lease_path(path);
            matches!(normalized.as_str(), "." | "/" | "**")
        })
}

fn prompt_tokens(prompt: &str) -> BTreeSet<String> {
    prompt
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|token| token.len() >= 4)
        .map(str::to_ascii_lowercase)
        .collect()
}

fn fuzzy_prompt_similar(a: &str, b: &str) -> bool {
    let left = prompt_tokens(a);
    let right = prompt_tokens(b);
    if left.len() < 4 || right.len() < 4 {
        return false;
    }
    let common = left.intersection(&right).count();
    let union = left.union(&right).count();
    common >= 4 && common * 5 >= union * 3
}

/// Computes advisory overlap warnings; never blocks and never returns paths or prompts.
pub(crate) fn overlap_warnings(
    candidate: &CandidateWork,
    existing: &[ExistingWork],
) -> Vec<&'static str> {
    let mut warnings: Vec<&'static str> = Vec::new();
    let same_bot_paused = existing.iter().any(|e| {
        e.phase == ExistingPhase::Paused
            && e.thread_id == candidate.thread_id
            && e.bot_id == candidate.bot_id
    });
    let same_bot_active = existing.iter().any(|e| {
        e.phase == ExistingPhase::Active
            && e.thread_id == candidate.thread_id
            && e.bot_id == candidate.bot_id
    });
    let same_bot_queued = existing.iter().any(|e| {
        e.phase == ExistingPhase::Queued
            && e.thread_id == candidate.thread_id
            && e.bot_id == candidate.bot_id
    });
    if same_bot_paused {
        warnings.push("same_bot_paused");
    }
    if same_bot_active {
        warnings.push("same_bot_active");
    }
    if same_bot_queued {
        warnings.push("same_bot_queued");
    }

    let candidate_unscoped = candidate.is_writer && is_unscoped_write_lease(&candidate.owned_paths);
    let mut project_lease = false;
    let mut overlap_paths = false;
    let mut same_worktree = false;
    for other in existing {
        if !candidate.is_writer || !other.is_writer {
            continue;
        }
        let same_target = other.target_repo == candidate.target_repo;
        let other_unscoped = is_unscoped_write_lease(&other.owned_paths);
        if candidate_unscoped || other_unscoped {
            project_lease = true;
        } else if same_target
            && candidate.owned_paths.iter().any(|left| {
                other
                    .owned_paths
                    .iter()
                    .any(|right| paths_overlap(left, right))
            })
        {
            overlap_paths = true;
        }
        if !candidate.parallel {
            if candidate.worktree_isolated {
                // One persistent bot worktree per (thread, bot, target); a new dispatch for the
                // same bot reuses it, so an existing worktree path is the same worktree.
                if other.thread_id == candidate.thread_id
                    && other.bot_id == candidate.bot_id
                    && other.worktree_path.is_some()
                {
                    same_worktree = true;
                }
            } else if other.worktree_path.is_none() && !other.parallel && same_target {
                // Both writers target the shared project (or nested repo) checkout.
                same_worktree = true;
            }
        }
    }
    if project_lease {
        warnings.push("project_write_lease");
    } else if overlap_paths {
        warnings.push("overlapping_owned_paths");
    } else if same_worktree {
        warnings.push("same_worktree");
    }
    if warnings.is_empty()
        && existing.iter().any(|other| {
            other.thread_id == candidate.thread_id
                && fuzzy_prompt_similar(&candidate.prompt, &other.prompt)
        })
    {
        warnings.push("fuzzy_similar");
    }
    warnings
}

fn existing_from_item(
    item: &BotQueueItem,
    phase: ExistingPhase,
    target_repo: Option<String>,
) -> ExistingWork {
    ExistingWork {
        task_id: item.task_id.clone(),
        thread_id: item.thread_id.clone(),
        bot_id: item.bot_id.clone(),
        prompt: item.prompt.clone(),
        owned_paths: item.owned_paths.clone(),
        worktree_path: item.worktree_path.clone(),
        target_repo: canonical_target_repo(target_repo.as_deref()),
        is_writer: item.is_writer,
        parallel: parallel::requires_isolation(&item.task_id),
        phase,
    }
}

/// Collects live/queued/paused channel work for one project and computes advisory warnings.
/// `exclude_task_id` skips the prior task on retransmission; no state is changed.
pub(crate) fn dispatch_overlap_warnings(
    core: &Core,
    project_id: &str,
    candidate: &CandidateWork,
    exclude_task_id: Option<&str>,
) -> Vec<&'static str> {
    let targets = core
        .crew
        .channel_runs
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .task_target_repo
        .clone();
    let mut seen: BTreeMap<String, ExistingWork> = BTreeMap::new();
    for snap in core.crew.bot_drain.project_snapshots(project_id) {
        if let Some(item) = core
            .crew
            .bot_drain
            .peek_active_item(&snap.thread_id, &snap.bot_id)
        {
            let phase = if snap.state == BotSessionState::Paused {
                ExistingPhase::Paused
            } else {
                ExistingPhase::Active
            };
            let target = targets.get(&item.task_id).cloned();
            seen.insert(
                item.task_id.clone(),
                existing_from_item(&item, phase, target),
            );
        }
    }
    for item in core.crew.bot_drain.all_queued_items() {
        if item.project_id != project_id || seen.contains_key(&item.task_id) {
            continue;
        }
        let target = targets.get(&item.task_id).cloned();
        seen.insert(
            item.task_id.clone(),
            existing_from_item(&item, ExistingPhase::Queued, target),
        );
    }
    let existing: Vec<ExistingWork> = seen
        .into_values()
        .filter(|work| Some(work.task_id.as_str()) != exclude_task_id)
        .collect();
    overlap_warnings(candidate, &existing)
}
