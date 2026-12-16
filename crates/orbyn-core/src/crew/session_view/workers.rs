//! Worker grouping, role, permission mode and ordering helpers for the session view.

use orbyn_contracts::{BotSessionState, CrewBotConfig, CrewBotRole};

pub(super) fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

pub(super) fn bot_role(roster: &[CrewBotConfig], bot_id: &str) -> Option<CrewBotRole> {
    roster
        .iter()
        .find(|b| b.id.eq_ignore_ascii_case(bot_id))
        .map(|b| b.role)
}

pub(super) fn mode_of(thread: &orbyn_contracts::Thread) -> Option<String> {
    thread
        .lifecycle
        .as_ref()
        .map(|l| l.permission_mode)
        .and_then(|mode| serde_json::to_value(mode).ok())
        .and_then(|value| value.as_str().map(str::to_owned))
}

pub(super) fn channel_group(state: BotSessionState) -> &'static str {
    match state {
        BotSessionState::Paused => "attention",
        BotSessionState::Executing | BotSessionState::Acquiring | BotSessionState::Compacting => {
            "running"
        }
        BotSessionState::Queued => "waiting",
        BotSessionState::Dormant | BotSessionState::Retired => "settled",
    }
}

pub(super) fn attempt_group(state: &str) -> (&'static str, &'static str) {
    match state {
        "running" => ("running", "Working"),
        "queued" => ("waiting", "Queued"),
        "failed" => ("attention", "Failed"),
        "interrupted" => ("attention", "Interrupted"),
        "succeeded" => ("settled", "Done"),
        "cancelled" => ("settled", "Stopped"),
        _ => ("settled", "Idle"),
    }
}

pub(super) fn group_rank(group: &str) -> u8 {
    match group {
        "attention" => 0,
        "running" => 1,
        "waiting" => 2,
        _ => 3,
    }
}
