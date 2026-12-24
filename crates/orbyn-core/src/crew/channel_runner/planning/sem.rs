//! Sem impact enrichment for Team turn context and its live feature drift producer.
use orbyn_contracts::{ChiefCommsMode, Thread};

use crate::app::Core;

impl Core {
    /// Async turn-context builder that enriches deterministic decision resolution with
    /// `sem_impact` affected symbols when `sem` is available on the checkout (0 LLM calls,
    /// graceful fallback when `sem` is unavailable).
    #[allow(
        dead_code,
        reason = "used by unit/phase1b tests with default mode resolution"
    )]
    pub(crate) async fn crew_turn_context_with_sem(
        &self,
        thread: &Thread,
        prompt: &str,
        selected: &[String],
    ) -> Option<String> {
        let mode = self.resolve_chief_comms_mode(thread).effective;
        self.crew_turn_context_with_sem_for_mode(thread, prompt, selected, mode)
            .await
    }

    pub(crate) async fn crew_turn_context_with_sem_for_mode(
        &self,
        thread: &Thread,
        prompt: &str,
        selected: &[String],
        chief_comms_mode: ChiefCommsMode,
    ) -> Option<String> {
        let is_team_or_worker = self
            .chief_of_staff_context_for_mode(thread, chief_comms_mode)
            .is_some()
            || self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .active_by_child
                .contains_key(&thread.id);
        let impacted_symbols = if is_team_or_worker
            && self.crew_enabled()
            && !prompt.trim_start().starts_with("<crew-")
            && self
                .store
                .project(&thread.project_id)
                .is_ok_and(|p| p.trusted)
        {
            match self
                .sem_impact(
                    &thread.project_id,
                    Some(&thread.id),
                    None,
                    None,
                    None,
                    false,
                )
                .await
            {
                Ok(resp) if resp.available => {
                    if let Err(error) =
                        self.record_semantic_impact_drift(&thread.project_id, &resp.affected_files)
                    {
                        tracing::debug!(%error, "semantic impact feature drift was not recorded");
                    }
                    resp.affected_entities
                        .into_iter()
                        .map(|e| e.name)
                        .filter(|n| !n.trim().is_empty())
                        .take(64)
                        .collect::<Vec<_>>()
                }
                _ => Vec::new(),
            }
        } else {
            Vec::new()
        };
        let current_revision = super::super::planning_context::revision(self, thread, prompt).await;
        let stack = super::super::planning_context::detect_stack(&thread.cwd).await;
        self.crew_turn_context_inner(
            thread,
            prompt,
            selected,
            &impacted_symbols,
            current_revision.as_deref(),
            stack.as_ref(),
            chief_comms_mode,
        )
    }
}
