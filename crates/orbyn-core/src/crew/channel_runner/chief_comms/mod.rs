//! Chief of Staff tool-call-only communication mode resolution, synchronous MCP gating,
//! active run state, and `crew_tell_user` tool execution (`#4668` / `#4669` / `#4671`).

mod prompt;
mod scratchpad;
mod settle;
mod state;
mod tool;

pub(crate) use prompt::{
    CHIEF_EMPTY_NUDGE_PROMPT, CHIEF_TOOL_ONLY_AUTO_WAKE_LINE, CHIEF_TOOL_ONLY_COMMS_BLOCK,
    delegate_next_step, goal_held_next_step, goal_outcome_next_step, is_chief_nudge_prompt,
};
pub(crate) use scratchpad::{ChiefScratchpad, ScratchpadIntercept};
pub(crate) use state::ChiefCommsRegistry;
#[allow(
    unused_imports,
    reason = "re-exported for Slice 3/4 runtime consumers and tests"
)]
pub(crate) use state::{ChiefCommsRunState, CommittedChiefMessage, MAX_TELL_USER_CALLS_PER_RUN};
pub(crate) use tool::tell_user_tool_spec;

use orbyn_contracts::{
    ChiefCommsDowngradeReason, ChiefCommsMode, EngineTier, Thread, ThreadBotsResponse,
};

use crate::app::Core;
use crate::crew::profile::ProjectCrewStore;
use crate::error::{CoreError, Result};

/// Resolved Chief communication mode for a thread's next turn (or admitted run).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolvedChiefComms {
    pub requested: ChiefCommsMode,
    pub effective: ChiefCommsMode,
    pub downgrade_reason: Option<ChiefCommsDowngradeReason>,
}

impl Core {
    /// True when `thread` is a parent Team-mode Chief of Staff thread backed by a `Ready`
    /// project Crew profile (never Solo, non-Ready, subagent, formal worker, or channel bot).
    pub(crate) fn is_team_chief_thread(&self, thread: &Thread) -> bool {
        if !self.crew_enabled() {
            return false;
        }
        if crate::conversation::runs::check_person_thread(thread).is_err()
            || self.is_crew_worker_thread(&thread.id)
        {
            return false;
        }
        self.ready_team_profile_for_thread(thread).is_some()
    }

    /// Resolves the requested Chief communication mode before engine/eligibility checks:
    /// `thread override -> ProjectCrewProfile.chief_comms_mode -> CrewGlobalSettings.chief_comms_mode -> Standard`.
    pub fn requested_chief_comms_mode(&self, thread: &Thread) -> ChiefCommsMode {
        if let Ok(Some(mode)) = self.store.crew_thread_chief_comms_mode(&thread.id) {
            return mode;
        }
        let crew_store = ProjectCrewStore::new(self.store.clone());
        if let Ok(profile) = crew_store.profile(&thread.project_id)
            && let Some(mode) = profile.chief_comms_mode
        {
            return mode;
        }
        if let Ok(global) = crew_store.global_settings()
            && let Some(mode) = global.chief_comms_mode
        {
            return mode;
        }
        ChiefCommsMode::Standard
    }

    /// Synchronously resolves the effective Chief communication mode for `thread`, downgrading
    /// `ToolOnly` to `Standard` with an explicit reason when the thread is ineligible, the
    /// engine lacks MCP support, or an ACP engine needs the stdio bridge and it is absent.
    pub fn resolve_chief_comms_mode(&self, thread: &Thread) -> ResolvedChiefComms {
        self.resolve_chief_comms_mode_with(thread, || {
            crate::agents::acp_mcp_bridge::bridge_program().is_some()
        })
    }

    pub(crate) fn resolve_chief_comms_mode_with(
        &self,
        thread: &Thread,
        bridge_available: impl FnOnce() -> bool,
    ) -> ResolvedChiefComms {
        let requested = self.requested_chief_comms_mode(thread);
        if requested == ChiefCommsMode::Standard {
            return ResolvedChiefComms {
                requested,
                effective: ChiefCommsMode::Standard,
                downgrade_reason: None,
            };
        }
        if !self.is_team_chief_thread(thread) {
            return ResolvedChiefComms {
                requested,
                effective: ChiefCommsMode::Standard,
                downgrade_reason: Some(ChiefCommsDowngradeReason::NotTeamChiefThread),
            };
        }
        let Ok(driver) = self.engines.driver(&thread.engine) else {
            return ResolvedChiefComms {
                requested,
                effective: ChiefCommsMode::Standard,
                downgrade_reason: Some(ChiefCommsDowngradeReason::EngineWithoutMcp),
            };
        };
        let descriptor = driver.descriptor();
        if !descriptor.capabilities.mcp {
            return ResolvedChiefComms {
                requested,
                effective: ChiefCommsMode::Standard,
                downgrade_reason: Some(ChiefCommsDowngradeReason::EngineWithoutMcp),
            };
        }
        if descriptor.tier == EngineTier::Acp {
            let family = self
                .engines
                .engine_tier_and_family(&thread.engine)
                .map(|(_, f)| f)
                .unwrap_or_else(|| driver.family());
            let direct_http_or_host = family == "antigravity" || driver.uses_direct_host_mcp();
            if !direct_http_or_host && !bridge_available() {
                return ResolvedChiefComms {
                    requested,
                    effective: ChiefCommsMode::Standard,
                    downgrade_reason: Some(ChiefCommsDowngradeReason::McpBridgeUnavailable),
                };
            }
        }
        ResolvedChiefComms {
            requested,
            effective: ChiefCommsMode::ToolOnly,
            downgrade_reason: None,
        }
    }

    /// Sets or clears (`None`) the per-thread Chief communication mode override and returns the
    /// updated thread channel snapshot. Applies to future turns; active and past runs keep
    /// their immutable recorded mode.
    pub fn set_thread_chief_comms_mode(
        &self,
        thread_id: &str,
        mode: Option<ChiefCommsMode>,
    ) -> Result<ThreadBotsResponse> {
        self.crew_preview_only()?;
        if thread_id.trim().is_empty() {
            return Err(CoreError::Invalid("thread_id must not be empty".into()));
        }
        let thread = self.store.thread(thread_id)?;
        crate::conversation::runs::check_person_thread(&thread)?;
        if self.is_crew_worker_thread(&thread.id) {
            return Err(CoreError::Invalid(
                "Worker threads cannot set Chief communication mode.".into(),
            ));
        }
        self.store
            .set_crew_thread_chief_comms_mode(thread_id, mode, "person")?;
        self.crew_thread_bots(thread_id)
    }
}

#[cfg(test)]
mod e2e_harness;
#[cfg(test)]
mod e2e_tests;
#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod runtime_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tool_tests;
