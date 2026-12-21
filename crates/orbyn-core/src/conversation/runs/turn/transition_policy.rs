//! Unified provider session transition policy, delta handoffs, and driver replay rendering.

mod extract;
mod handoff;

pub use extract::build_delta_handoff_items;
use extract::build_delta_handoff_with_omissions;
pub(super) use handoff::{record_completed_watermark, record_session_watermark};

use orbyn_contracts::{
    ContextHandoffStrategy, HistoricalItem, HistoricalItemKind, ProviderThreadSessionWatermark,
};

use crate::agents::driver::{
    EngineDriver, StructuredHistoricalMessage, StructuredHistoricalMetadata,
};
use crate::agents::selection;

/// Default character budget for structured handoff extraction (matches `HANDOFF_BUDGET_CHARS`).
pub const DEFAULT_HANDOFF_BUDGET_CHARS: usize = 16_000;
/// Default token budget metadata recorded on persisted `ContextHandoff` ledger rows.
pub const DEFAULT_HANDOFF_TOKEN_BUDGET: u64 = 4_000;

/// Per-driver session transition capabilities.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProviderTransitionCapabilities {
    pub supports_in_session_model_switch: bool,
    pub supports_resume: bool,
    pub supports_native_history_replay: bool,
}

impl ProviderTransitionCapabilities {
    /// Returns transition capabilities for a driver family (`codex`, `claude`, `deepseek`,
    /// `gemini`, `opencode`, `acp`, or custom families).
    pub fn for_family(family: &str) -> Self {
        match family {
            "codex" => Self {
                supports_in_session_model_switch: false,
                supports_resume: true,
                supports_native_history_replay: true,
            },
            "claude" | "deepseek" | "gemini" | "opencode" | "acp" => Self {
                supports_in_session_model_switch: true,
                supports_resume: true,
                supports_native_history_replay: false,
            },
            "terminal" => Self {
                supports_in_session_model_switch: false,
                supports_resume: false,
                supports_native_history_replay: false,
            },
            _ => Self {
                supports_in_session_model_switch: true,
                supports_resume: true,
                supports_native_history_replay: false,
            },
        }
    }

    /// Resolves capabilities from a live [`EngineDriver`], intersecting `supports_resume` with
    /// the driver descriptor's declared resume capability.
    pub fn for_driver(driver: &dyn EngineDriver) -> Self {
        let mut caps = Self::for_family(&driver.family());
        caps.supports_resume &= driver.descriptor().capabilities.resume;
        caps
    }
}

/// Unified decision returned by [`decide_session_transition`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProviderSessionTransition {
    Reuse,
    SwitchModelInSession {
        target_model: Option<String>,
    },
    RestartAndResume {
        engine_session: String,
    },
    CreateWithHandoff {
        strategy: ContextHandoffStrategy,
        delta_after_seq: Option<i64>,
    },
    Reject {
        reason: String,
    },
}

/// Inputs evaluated by [`decide_session_transition`].
#[derive(Clone, Debug, PartialEq)]
pub struct TransitionInput {
    pub thread_id: String,
    pub source_engine: Option<String>,
    pub target_engine: String,
    pub target_family: String,
    pub current_session: Option<String>,
    pub has_warm_process: bool,
    /// Outer `Option` tracks whether a prior session model was recorded; inner `Option` is the model id.
    pub previous_model: Option<Option<String>>,
    pub target_model: Option<String>,
    pub pending_handoff: Option<String>,
    pub target_watermark: Option<ProviderThreadSessionWatermark>,
    pub current_through_seq: i64,
    pub is_retry: bool,
    pub session_lost: bool,
    pub is_compact: bool,
    pub require_resume: bool,
    pub capabilities: ProviderTransitionCapabilities,
}

/// Driver-specific rendered handoff payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HandoffPayload {
    NativeMessages(Vec<StructuredHistoricalMessage>),
    AttributedText(String),
}

/// Decides how the next turn establishes, reuses, resumes, or hands off a provider session.
pub fn decide_session_transition(input: &TransitionInput) -> ProviderSessionTransition {
    if input.thread_id.trim().is_empty()
        || input.target_engine.trim().is_empty()
        || input.target_family.trim().is_empty()
    {
        return ProviderSessionTransition::Reject {
            reason: "Thread id, target engine, and target family must not be empty.".into(),
        };
    }
    if input.current_through_seq < 0 {
        return ProviderSessionTransition::Reject {
            reason: "Current thread sequence must be non-negative.".into(),
        };
    }
    if let Some(wm) = &input.target_watermark
        && (wm.thread_id != input.thread_id || wm.engine != input.target_engine)
    {
        return ProviderSessionTransition::Reject {
            reason: "Target watermark does not belong to the thread or target engine.".into(),
        };
    }

    let engine_changed = input
        .source_engine
        .as_deref()
        .is_some_and(|src| src != input.target_engine);
    if input.is_retry && engine_changed {
        return ProviderSessionTransition::Reject {
            reason: "Cannot switch provider engine during a session-loss retry.".into(),
        };
    }
    if input.require_resume && (!input.capabilities.supports_resume || input.session_lost) {
        return ProviderSessionTransition::Reject {
            reason: "Target provider cannot resume a session for this transition.".into(),
        };
    }
    if input.session_lost {
        return ProviderSessionTransition::CreateWithHandoff {
            strategy: ContextHandoffStrategy::FullThreadSummary,
            delta_after_seq: None,
        };
    }

    let model_changed = input.previous_model.as_ref().is_some_and(|prev| {
        selection::explicit_model(prev.as_deref())
            != selection::explicit_model(input.target_model.as_deref())
    });

    if !engine_changed && let Some(session) = input.current_session.as_deref() {
        if model_changed {
            if input.capabilities.supports_in_session_model_switch {
                return ProviderSessionTransition::SwitchModelInSession {
                    target_model: input.target_model.clone(),
                };
            }
            if !input.is_retry && !input.is_compact {
                return ProviderSessionTransition::CreateWithHandoff {
                    strategy: ContextHandoffStrategy::FullThreadSummary,
                    delta_after_seq: None,
                };
            }
        }
        if input.has_warm_process {
            return ProviderSessionTransition::Reuse;
        }
        if input.capabilities.supports_resume {
            return ProviderSessionTransition::RestartAndResume {
                engine_session: session.to_owned(),
            };
        }
        return ProviderSessionTransition::CreateWithHandoff {
            strategy: ContextHandoffStrategy::FullThreadSummary,
            delta_after_seq: None,
        };
    }

    if !input.is_retry
        && let Some(wm) = &input.target_watermark
        && wm.last_seen_seq > 0
        && wm.engine_session.is_some()
        && input.capabilities.supports_resume
    {
        if wm.last_seen_seq < input.current_through_seq {
            return ProviderSessionTransition::CreateWithHandoff {
                strategy: ContextHandoffStrategy::DeltaSinceTargetLastSeen,
                delta_after_seq: Some(wm.last_seen_seq),
            };
        }
        if let Some(session) = wm.engine_session.as_deref()
            && (!model_changed || input.capabilities.supports_in_session_model_switch)
        {
            if input.has_warm_process {
                return ProviderSessionTransition::Reuse;
            }
            return ProviderSessionTransition::RestartAndResume {
                engine_session: session.to_owned(),
            };
        }
    }

    ProviderSessionTransition::CreateWithHandoff {
        strategy: ContextHandoffStrategy::FullThreadSummary,
        delta_after_seq: None,
    }
}

fn default_role_for_kind(kind: HistoricalItemKind) -> &'static str {
    match kind {
        HistoricalItemKind::UserMessage => "user",
        HistoricalItemKind::AssistantMessage | HistoricalItemKind::ProposedPlan => "assistant",
        HistoricalItemKind::CommandExecution | HistoricalItemKind::FileChange => "tool",
        HistoricalItemKind::Error
        | HistoricalItemKind::RunInterruptResult
        | HistoricalItemKind::PinnedConstraint
        | HistoricalItemKind::ActivePlan => "system",
    }
}

fn kind_wire_name(kind: HistoricalItemKind) -> &'static str {
    match kind {
        HistoricalItemKind::UserMessage => "user_message",
        HistoricalItemKind::AssistantMessage => "assistant_message",
        HistoricalItemKind::CommandExecution => "command_execution",
        HistoricalItemKind::FileChange => "file_change",
        HistoricalItemKind::Error => "error",
        HistoricalItemKind::ProposedPlan => "proposed_plan",
        HistoricalItemKind::RunInterruptResult => "run_interrupt_result",
        HistoricalItemKind::PinnedConstraint => "pinned_constraint",
        HistoricalItemKind::ActivePlan => "active_plan",
    }
}

/// Formats one historical item as an attributed `[Historical ...]` block for non-Codex drivers.
pub fn format_attributed_historical_block(item: &HistoricalItem) -> String {
    let role = item
        .role
        .as_deref()
        .filter(|r| !r.trim().is_empty())
        .unwrap_or_else(|| default_role_for_kind(item.kind));
    let kind = kind_wire_name(item.kind);
    let run = item.run_id.as_deref().unwrap_or("none");
    format!(
        "[Historical {role}; {kind}; thread={}; run={run}; item={}]\n{}",
        item.thread_id,
        item.id,
        item.text.trim_end()
    )
}

/// Renders historical items into either native structured replay messages (`codex`) or
/// attributed `[Historical ...]` text blocks (`claude`, `deepseek`, `gemini`, `opencode`, `acp`).
pub fn render_handoff_for_driver(
    capabilities: &ProviderTransitionCapabilities,
    items: &[HistoricalItem],
) -> HandoffPayload {
    if capabilities.supports_native_history_replay {
        let messages = items
            .iter()
            .map(|item| StructuredHistoricalMessage {
                role: item
                    .role
                    .as_deref()
                    .filter(|r| !r.trim().is_empty())
                    .unwrap_or_else(|| default_role_for_kind(item.kind))
                    .to_owned(),
                kind: item.kind,
                content: item.text.clone(),
                metadata: StructuredHistoricalMetadata {
                    thread_id: item.thread_id.clone(),
                    run_id: item.run_id.clone(),
                    item_id: item.id.clone(),
                    seq: item.seq,
                    ts: item.ts.clone(),
                    status: item.status.clone(),
                    truncated: item.truncated,
                },
            })
            .collect();
        HandoffPayload::NativeMessages(messages)
    } else {
        let blocks: Vec<String> = items
            .iter()
            .map(format_attributed_historical_block)
            .collect();
        HandoffPayload::AttributedText(blocks.join("\n\n"))
    }
}

fn render_summary_text(items: &[HistoricalItem]) -> String {
    items
        .iter()
        .map(|item| {
            let role = item
                .role
                .as_deref()
                .filter(|r| !r.trim().is_empty())
                .unwrap_or_else(|| default_role_for_kind(item.kind));
            format!("{role}: {}", item.text.trim_end())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod ping_pong_tests;
#[cfg(test)]
mod tests;
