//! A lead can split disjoint work across temporary copies of an approved Builder.
//! The slot is a thread-local execution identity, never a saved roster entry.
//! Pending jobs carry the preset's exact selection in the existing durable FIFO.

use orbyn_contracts::{
    BotQueueItem, CrewBotConfig, CrewBotRole, CrewWorkMode, DelegationOrigin, ProjectCrewProfile,
};

use super::is_chief_bot;
use crate::crew::bot_drain::BotDrainScheduler;

const SLOT_TASK: &str = "task-auto-builder-";
const PRIMARY_TASK: &str = "task-parallel-";

pub(in crate::crew) fn temporary(task_id: &str) -> bool {
    task_id.starts_with(SLOT_TASK)
}

pub(in crate::crew) fn requires_isolation(task_id: &str) -> bool {
    temporary(task_id) || task_id.starts_with(PRIMARY_TASK)
}

pub(super) fn task_id(allocated: bool) -> String {
    let prefix = if allocated { SLOT_TASK } else { PRIMARY_TASK };
    format!("{prefix}{}", crate::util::new_id())
}

pub(super) fn eligible(bot: &CrewBotConfig) -> bool {
    bot.enabled && !is_chief_bot(bot) && bot.role == CrewBotRole::Builder && bot.worktree_isolated
}

// Bind a slot to its source so a removed or reconfigured preset cannot
// silently redirect pending work. Scope the digest to the parent thread.
fn slot_id(thread: &str, preset: &CrewBotConfig, index: u32) -> String {
    let key = serde_json::json!([
        thread,
        preset.id,
        preset.provider,
        preset.model,
        preset.effort
    ]);
    let digest = crate::util::sha256_hex(key.to_string().as_bytes());
    format!("auto-builder-{}-{index}", &digest[..16])
}

fn slot(
    profile: &ProjectCrewProfile,
    thread: &str,
    preset: &CrewBotConfig,
    index: u32,
) -> Option<CrewBotConfig> {
    let id = slot_id(thread, preset, index);
    if profile
        .roster
        .iter()
        .any(|b| b.id.eq_ignore_ascii_case(&id))
    {
        return None;
    }
    Some(CrewBotConfig {
        id,
        name: format!("{} · {index}", preset.name),
        ..preset.clone()
    })
}

/// Caller holds the dispatch guard through goal claim and enqueue. Busy slots
/// include queued work even before the asynchronous drain starts.
pub(super) fn allocate(
    scheduler: &BotDrainScheduler,
    profile: &ProjectCrewProfile,
    thread: &str,
    preset: &CrewBotConfig,
    paths: &[String],
) -> Option<CrewBotConfig> {
    if !eligible(preset) || profile.work_mode != CrewWorkMode::Parallel {
        return None;
    }
    let busy = scheduler.parallel_occupancy(
        &profile.project_id,
        thread,
        &preset.id,
        paths,
        profile.max_parallel_bots,
    )?;
    if !busy.contains(&preset.id) {
        return None;
    }
    (2..=profile.max_parallel_bots)
        .filter_map(|index| slot(profile, thread, preset, index))
        .find(|bot| !busy.contains(&bot.id))
}

/// Both startup summaries and actual acquisition must resolve the same identity.
/// A synthetic ID alone never authorizes a job or selects a different preset.
#[cfg(test)]
pub(in crate::crew) fn queued_config(
    profile: &ProjectCrewProfile,
    item: &BotQueueItem,
) -> Option<CrewBotConfig> {
    queued_config_with_global(profile, &[], item)
}

/// As [`queued_config`], also finding an inherited global default-roster bot when the project
/// profile does not list it. Parallel slot identity still resolves from the project roster only,
/// because temporary slots are copies of that roster's approved Builder presets.
pub(in crate::crew) fn queued_config_with_global(
    profile: &ProjectCrewProfile,
    global_roster: &[CrewBotConfig],
    item: &BotQueueItem,
) -> Option<CrewBotConfig> {
    let configured = || {
        profile
            .roster
            .iter()
            .find(|b| b.id == item.bot_id && b.enabled && !is_chief_bot(b))
            .or_else(|| {
                global_roster
                    .iter()
                    .find(|b| b.id == item.bot_id && b.enabled && !is_chief_bot(b))
            })
    };
    if !requires_isolation(&item.task_id) {
        return configured().cloned();
    }
    if item.project_id != profile.project_id
        || profile.work_mode != CrewWorkMode::Parallel
        || item.depth != 0
        || !matches!(item.origin, DelegationOrigin::ChiefOfStaff)
        || !item.is_writer
        || BotDrainScheduler::is_unscoped_write_lease(&item.owned_paths)
        || item
            .owned_paths
            .iter()
            .any(|path| crate::crew::autopilot::validate_channel_owned_path(path).is_err())
    {
        return None;
    }
    let matches = |bot: &CrewBotConfig| {
        eligible(bot)
            && item.provider.as_ref() == Some(&bot.provider)
            && item.model.as_ref() == Some(&bot.model)
            && item.effort == Some(bot.effort)
    };
    if !temporary(&item.task_id) {
        return configured().filter(|b| matches(b)).cloned();
    }
    let index = item.bot_id.rsplit_once('-')?.1.parse::<u32>().ok()?;
    if !(2..=profile.max_parallel_bots).contains(&index) {
        return None;
    }
    profile
        .roster
        .iter()
        .filter(|b| matches(b))
        .filter_map(|preset| slot(profile, &item.thread_id, preset, index))
        .find(|bot| bot.id == item.bot_id)
}
