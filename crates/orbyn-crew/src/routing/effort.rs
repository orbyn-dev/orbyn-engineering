use orbyn_contracts::BotEffort;

/// Maps a [`BotEffort`] to the engine wire override string, omitting overrides for `Default`.
pub fn bot_effort_wire(effort: BotEffort) -> Option<&'static str> {
    match effort {
        BotEffort::Default => None,
        BotEffort::Low => Some("low"),
        BotEffort::Medium => Some("medium"),
        BotEffort::High => Some("high"),
        BotEffort::ExtraHigh => Some("xhigh"),
        BotEffort::Max => Some("max"),
    }
}

/// Parses an engine effort wire value (or accepted alias) into a [`BotEffort`].
pub fn bot_effort_from_wire(id: &str) -> Option<BotEffort> {
    match id.trim().to_ascii_lowercase().as_str() {
        "" | "default" => Some(BotEffort::Default),
        "low" => Some(BotEffort::Low),
        "medium" => Some(BotEffort::Medium),
        "high" => Some(BotEffort::High),
        "xhigh" | "extra_high" | "extra high" => Some(BotEffort::ExtraHigh),
        "max" => Some(BotEffort::Max),
        _ => None,
    }
}
