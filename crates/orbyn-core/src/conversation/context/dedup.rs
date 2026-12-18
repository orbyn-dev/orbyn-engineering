//! Provider-native context loading policy to prevent duplicate injection.

use orbyn_contracts::SkillDelivery;

use crate::project::instructions::{self, InstructionDelivery};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnMode {
    Normal,
    Compact,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkillSummaryMode {
    NativeRootBounded,
    BoundedInventorySummary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContextDeliveryPolicy {
    pub inject_instructions: bool,
    pub instructions_skip_reason: Option<&'static str>,
    pub skill_summary: SkillSummaryMode,
}

pub fn policy_for(
    engine_family: &str,
    skill_delivery: &[SkillDelivery],
    mode: TurnMode,
) -> ContextDeliveryPolicy {
    let skill_summary =
        if engine_family == "claude" && skill_delivery.contains(&SkillDelivery::NativeSkillRoot) {
            SkillSummaryMode::NativeRootBounded
        } else {
            SkillSummaryMode::BoundedInventorySummary
        };
    let (inject_instructions, instructions_skip_reason) = if mode == TurnMode::Compact {
        (false, Some("compact_turn"))
    } else if instructions::delivery_for(engine_family) == InstructionDelivery::NativeProviderOwned
    {
        (false, Some("native_provider_owned"))
    } else {
        (true, None)
    };
    ContextDeliveryPolicy {
        inject_instructions,
        instructions_skip_reason,
        skill_summary,
    }
}
