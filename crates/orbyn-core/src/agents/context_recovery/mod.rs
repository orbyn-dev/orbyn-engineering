//! Context continuity: compaction route declarations and Core-only recovery observations.
//!
//! Order 3 Slice 1 declares who owns compaction on each provider route and records what Orbyn
//! already observes (`owner_selected`, native terminal compactions, manual requests, static
//! refusals and stale observations). It neither triggers nor retries compaction, changes no
//! provider default, and adds no scheduler, ledger, table or compactor.

mod code;
mod reconcile;
mod record;
mod route;
mod trigger;

pub use reconcile::{
    PRIVATE_HISTORY_NOTE, RESTART_INTERRUPTED_REASON, RecoveryExtras, RecoverySummary,
    drops_compaction_capability, generation_owner, is_paused_recovery, latest_episode,
    latest_injection_task, latest_recovery, read_records, read_summary, record_handoff_saved,
    record_native_reconciliation, record_worker_checkpoint_saved, required_sources_unavailable,
    write_recovery,
};
pub use record::{
    EVENT, Observation, OwnerLabel, RecoveryCode, RecoveryRecord, RecoveryTracker, SCHEMA,
    TerminalOutcome, current_generation, ensure_owner_selected, failure_code, generation_for,
    observe_session, observe_start, observe_terminal, parse_record, payload, record_manual,
    record_unsupported,
};
pub use route::{
    CompactionOwner, CompactionRoute, OpenCodeHandshake, acp_route, claude_route, codex_route,
    default_route, host_route,
};
pub use trigger::{
    ContextRejection, HOST_TRIGGER_RESERVE_CAP_TOKENS, HOST_TRIGGER_RESERVE_PERCENT,
    HostTriggerDecision, HostTriggerInputs, RetryDecision, classify_context_rejection,
    decide_host_trigger, decide_retry, effective_capacity, event_acted, event_native_reduction,
    fallback_order_rank, host_attempt_spent, is_channel_bot_child, occupancy_from_latest,
    pick_model_window, read_occupancy, reserve_for, retry_used, run_had_native_reduction,
    run_turn_acted, threshold_for,
};
pub(crate) use trigger::{
    HostTriggerRun, PendingRetry, read_occupancy_from_store, run_recovery_facts,
};

use crate::agents::driver::{EngineDriver, RunKind};
use crate::error::{CoreError, Result};
use crate::store::Store;

/// The refusal both admission and the ACP driver report before any `/compact` prompt is sent.
pub const UNSUPPORTED_COMPACT_MESSAGE: &str =
    "This provider does not support /compact. Start a new thread to continue with a fresh context.";

/// Kiro's old-version refusal text; the same text the engine host reports, mapped to
/// `unsupported_route` because the route cannot compact until Kiro's extension is present.
pub const UNSUPPORTED_KIRO_COMPACT_MESSAGE: &str = "This version of Kiro does not support /compact. Start a new thread to continue with a fresh context.";

/// Resolve the effective route for one engine: the adapter declaration plus any `compact` command
/// the engine already advertised (stored from ACP `available_commands` or host engine commands).
pub fn route_for(store: &Store, engine: &str, driver: &dyn EngineDriver) -> CompactionRoute {
    let advertised = store
        .engine_commands(engine)
        .is_ok_and(|commands| commands.iter().any(|(name, _)| name == "compact"));
    driver.compaction_route().resolve(advertised)
}

/// Refuse a statically unsupported `/compact` before dispatch, using the shared admission text.
pub fn refuse_static_compact(route: &CompactionRoute, kind: &RunKind) -> Result<()> {
    if matches!(kind, RunKind::Compact) && route.refuses_compact() {
        return Err(CoreError::Unsupported(UNSUPPORTED_COMPACT_MESSAGE.into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_unsupported_compaction_is_refused_before_dispatch() {
        let unsupported = CompactionRoute::unsupported();
        let err = refuse_static_compact(&unsupported, &RunKind::Compact).unwrap_err();
        assert!(
            matches!(err, CoreError::Unsupported(message) if message == UNSUPPORTED_COMPACT_MESSAGE)
        );
        assert!(refuse_static_compact(&unsupported, &RunKind::Turn).is_ok());
        let native = CompactionRoute::native_auto("claude-cli");
        assert!(refuse_static_compact(&native, &RunKind::Compact).is_ok());
        // A negotiated route is not refused statically: the driver reports unsupported before the prompt.
        let negotiated = CompactionRoute::opencode(None);
        assert!(refuse_static_compact(&negotiated, &RunKind::Compact).is_ok());
    }
}
