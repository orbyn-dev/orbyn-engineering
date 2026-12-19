//! Four-version comparison: replay one known check against base, A, B and A + B through the
//! approved runner, classify the four results, select at most four relevant overlapping pairs,
//! and ask the person only when two valid fixes differ observably.
//!
//! A comparison never promotes itself. Only a person's choice of fix 1 or fix 2 records a
//! project decision, in the same transaction as the answer; accept both, decide later and
//! dismiss record no policy. A runner that does not advertise variant support can never start a
//! comparison, and an incomplete four-version observation is inconclusive, never a pass.

mod decide;
mod observed;
mod run;
mod support;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::Arc;

use orbyn_contracts::{
    ComparisonClassification, ComparisonStart, ComparisonState, CounterexampleComparison,
    CounterexampleComparisonView, CounterexampleFixture, CounterexampleScenario, FindingState,
    RunnerIdentity, ScenarioStatus,
};
use orbyn_crew::counterexamples::{
    Budget as EngineBudget, CandidateChange, MAX_PAIR_SELECTIONS, ScenarioSpec as EngineSpec,
    generate_schedules, select_pairs,
};

use self::run::ComparisonPlan;
use super::runtime::convert::{engine_spec, wire_schedule};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::util::{new_id, now};

/// The plan's bounds: at most eight schedules, three fresh repeats and a two-minute replay budget.
pub(super) const MAX_SCHEDULES: u32 = 8;
const REPEATS: u32 = 3;
const MIN_BUDGET_MS: u64 = 10_000;
const MAX_BUDGET_MS: u64 = 120_000;
/// A comparison runs four frozen versions, each with the runner's per-version replay budget; the
/// whole comparison is bounded to four times that budget so a real runner can finish all repeats.
const MAX_COMPARISON_BUDGET_MS: u64 = 4 * MAX_BUDGET_MS;
/// The known mismatch schedule: the target reply lands first and the earlier reply lands last.
const REVERSED_REPLIES_LABEL: &str = "reversed replies";

impl Core {
    /// Whether the bound scenario or checkout revision still matches the comparison. A stale
    /// comparison keeps its recorded replay readable but blocks choosing a behavior.
    pub(super) async fn comparison_stale_reason(
        &self,
        record: &CounterexampleComparison,
        cached_revision: Option<&std::result::Result<String, String>>,
    ) -> Option<String> {
        let scenario_current = self
            .store
            .counterexample_scenario(&record.project_id, &record.scenario_id, None)
            .is_ok_and(|current| {
                current.version == record.scenario_version
                    && current.digest == record.scenario_digest
                    && current.status != ScenarioStatus::Retired
            });
        if !scenario_current {
            return Some(
                "The scenario changed or was retired after this comparison. Replay it before choosing.".into(),
            );
        }
        let revision = match cached_revision {
            Some(cached) => cached.clone(),
            None => self
                .scenario_revision(&record.project_id, record.thread_id.as_deref())
                .await
                .map_err(|error| error.to_string()),
        };
        match revision {
            Ok(current) if current == record.revision => None,
            Ok(_) => Some(
                "The checkout revision changed after this comparison. Replay it before choosing."
                    .into(),
            ),
            Err(_) => Some(
                "The comparison's checkout or thread changed. Replay it before choosing.".into(),
            ),
        }
    }

    /// Builds the read view with current freshness and eligibility.
    pub(super) async fn comparison_view(
        &self,
        record: CounterexampleComparison,
    ) -> CounterexampleComparisonView {
        let stale = self.comparison_stale_reason(&record, None).await;
        support::view(record, stale)
    }

    /// Builds read views for a project, reusing one revision lookup per thread.
    pub(super) async fn comparison_views(
        &self,
        records: Vec<CounterexampleComparison>,
    ) -> Vec<CounterexampleComparisonView> {
        let mut revisions: HashMap<Option<String>, std::result::Result<String, String>> =
            HashMap::new();
        let mut out = Vec::with_capacity(records.len());
        for record in records {
            let key = record.thread_id.clone();
            if !revisions.contains_key(&key) {
                let revision = self
                    .scenario_revision(&record.project_id, key.as_deref())
                    .await
                    .map_err(|error| error.to_string());
                revisions.insert(key.clone(), revision);
            }
            let cached = revisions.get(&key).cloned();
            let stale = self.comparison_stale_reason(&record, cached.as_ref()).await;
            out.push(support::view(record, stale));
        }
        out
    }

    /// Admits one four-version comparison for the current scenario version and returns it while
    /// the four versions are being observed. A person starts it; no model or background path does.
    pub async fn crew_counterexample_compare_start(
        self: &Arc<Self>,
        project: &str,
        body: ComparisonStart,
    ) -> Result<CounterexampleComparisonView> {
        self.counterexample_access(project)?;
        let scenario: CounterexampleScenario =
            self.store
                .counterexample_scenario(project, &body.scenario_id, None)?;
        if scenario.digest != body.digest {
            return Err(CoreError::Stale(
                "The scenario changed. Reopen it before comparing fixes.".into(),
            ));
        }
        if scenario.status == ScenarioStatus::Retired {
            return Err(CoreError::Invalid(
                "A retired scenario cannot be compared. Revise it or create another.".into(),
            ));
        }
        if scenario.status != ScenarioStatus::Active {
            return Err(CoreError::Invalid(
                "Accept the draft before comparing fixes.".into(),
            ));
        }
        if scenario.spec.fixture == CounterexampleFixture::ReviewsSwitchIdentityFixture {
            return Err(CoreError::Invalid(
                "The calibration fixture is test scaffolding and cannot be compared across variants.".into(),
            ));
        }
        let candidates = support::clean_candidates(self, &body.candidates)?;
        let engine_candidates: Vec<CandidateChange> = candidates
            .iter()
            .map(|candidate| CandidateChange {
                id: candidate.id.clone(),
                paths: candidate.paths.clone(),
                behaviors: candidate.behaviors.clone(),
            })
            .collect();
        let selection = select_pairs(&engine_candidates, MAX_PAIR_SELECTIONS);
        let Some(executed) = selection.pairs.first().cloned() else {
            return Err(CoreError::Invalid(
                "No relevant overlapping pair of changes was found, so no comparison was started."
                    .into(),
            ));
        };
        let a = candidates
            .iter()
            .find(|candidate| candidate.id == executed.a)
            .cloned()
            .ok_or_else(|| {
                CoreError::Internal("selected pair names an unknown candidate".into())
            })?;
        let b = candidates
            .iter()
            .find(|candidate| candidate.id == executed.b)
            .cloned()
            .ok_or_else(|| {
                CoreError::Internal("selected pair names an unknown candidate".into())
            })?;
        let question = match body.question.as_deref() {
            Some(text) => Some(support::clean_text(self, text, 160, "the question", false)?),
            None => None,
        };
        let finding = match body.finding_id.as_deref() {
            Some(id) => {
                let finding = self.store.counterexample_finding(project, id.trim())?;
                if finding.scenario_id != scenario.id
                    || finding.scenario_version != scenario.version
                    || finding.scenario_digest != scenario.digest
                {
                    return Err(CoreError::Invalid(
                        "That finding belongs to another scenario version.".into(),
                    ));
                }
                if matches!(finding.state, FindingState::Dismissed | FindingState::Stale) {
                    return Err(CoreError::Invalid(
                        "That finding was dismissed or needs replay; no question can be attached to it."
                            .into(),
                    ));
                }
                Some(finding)
            }
            None => None,
        };
        let thread_id = match body
            .thread_id
            .clone()
            .or_else(|| finding.as_ref().and_then(|one| one.thread_id.clone()))
        {
            Some(thread_id) => {
                let thread = self.store.thread(&thread_id)?;
                if thread.project_id != project {
                    return Err(CoreError::NotFound("thread".into()));
                }
                if thread
                    .lifecycle
                    .as_ref()
                    .and_then(|life| life.archived_at.as_ref())
                    .is_some()
                {
                    return Err(CoreError::ThreadArchived);
                }
                Some(thread_id)
            }
            None => None,
        };
        let status = self.counterexample_runner_status().await;
        let Some(capabilities) = status.capabilities else {
            return Err(CoreError::Invalid(status.reason.unwrap_or_else(|| {
                "No Counterexamples runner is available on this device.".into()
            })));
        };
        if !capabilities.supports_variants {
            return Err(CoreError::Invalid(
                "The configured Counterexamples runner cannot build the base, A, B and combined variants, so no comparison was started."
                    .into(),
            ));
        }
        let Some(fixture) = capabilities
            .fixtures
            .iter()
            .find(|one| one.fixture == scenario.spec.fixture)
        else {
            return Err(CoreError::Invalid(
                "The Counterexamples runner cannot observe this scenario's fixture.".into(),
            ));
        };
        if fixture.digest != scenario.fixture_digest {
            return Err(CoreError::Invalid(
                "The Counterexamples runner reports a different fixture version.".into(),
            ));
        }
        let Some(runner) = self.crew.counterexamples.runner() else {
            return Err(CoreError::Invalid(
                "No Counterexamples runner is available on this device.".into(),
            ));
        };
        let budget = EngineBudget {
            max_schedules: capabilities.max_schedules.clamp(1, MAX_SCHEDULES),
            repeats: REPEATS,
            budget_ms: capabilities.budget_ms.clamp(MIN_BUDGET_MS, MAX_BUDGET_MS),
        };
        let comparison_budget_ms = budget
            .budget_ms
            .min(MAX_COMPARISON_BUDGET_MS / 4)
            .saturating_mul(4);
        let spec: EngineSpec = engine_spec(&scenario, budget);
        let plans = generate_schedules(&spec, &budget);
        if plans.is_empty() {
            return Err(CoreError::Invalid(
                "The scenario could not be scheduled.".into(),
            ));
        }
        let schedule = match body.schedule_id {
            Some(id) => plans
                .iter()
                .find(|plan| plan.id == id)
                .cloned()
                .ok_or_else(|| {
                    CoreError::Invalid("That schedule does not exist for this scenario.".into())
                })?,
            None => plans
                .iter()
                .find(|plan| plan.label == REVERSED_REPLIES_LABEL)
                .cloned()
                .unwrap_or_else(|| plans[0].clone()),
        };
        let revision = self
            .scenario_revision(project, thread_id.as_deref())
            .await?;
        let a_revision = a.revision.as_deref();
        let b_revision = b.revision.as_deref();
        if a_revision == b_revision {
            return Err(CoreError::Invalid(
                "The two compared candidates need distinct frozen revisions.".into(),
            ));
        }
        if a_revision == Some(revision.as_str()) || b_revision == Some(revision.as_str()) {
            return Err(CoreError::Invalid(
                "Each compared candidate must revise the frozen base revision.".into(),
            ));
        }
        let created = now();
        let run_id = new_id();
        let expected = RunnerIdentity {
            name: capabilities.name.clone(),
            version: capabilities.version.clone(),
            digest: capabilities.digest.clone(),
        };
        let record = CounterexampleComparison {
            id: run_id.clone(),
            project_id: project.to_owned(),
            scenario_id: scenario.id.clone(),
            scenario_version: scenario.version,
            scenario_digest: scenario.digest.clone(),
            fixture: scenario.spec.fixture,
            fixture_digest: scenario.fixture_digest.clone(),
            title: scenario.title.clone(),
            items: scenario.spec.items.clone(),
            revision: revision.clone(),
            runner: Some(expected.clone()),
            question: None,
            schedule: wire_schedule(&schedule),
            elapsed_ms: 0,
            candidates: candidates.clone(),
            pair_selection: support::wire_pair_selection(&selection, &executed),
            versions: Vec::new(),
            classification: None,
            classification_reason: None,
            interaction_claim: false,
            decision: None,
            state: ComparisonState::Running,
            answer: None,
            digest: String::new(),
            error: None,
            finding_id: finding.as_ref().map(|one| one.id.clone()),
            thread_id: thread_id.clone(),
            created_at: created.clone(),
            updated_at: created,
        };
        let cancel = self.crew.counterexamples.register_cancel(&record.id);
        if let Err(error) = self.store.counterexample_insert_comparison(&record) {
            self.crew.counterexamples.finish_cancel(&record.id);
            return Err(error);
        }
        let plan = ComparisonPlan {
            scenario,
            spec,
            schedule,
            a,
            b,
            runner,
            expected,
            budget_ms: comparison_budget_ms,
            question,
        };
        let admitted = record.clone();
        let core = self.clone();
        tokio::spawn(async move {
            if let Err(error) = core.comparison_finish(record, plan, cancel).await {
                tracing::warn!(%error, "a Counterexamples comparison could not finish");
            }
        });
        Ok(self.comparison_view(admitted).await)
    }

    /// Cancels one live comparison and signals its runner process tree. The comparison becomes
    /// inconclusive, never a pass or a question, and a late result cannot overwrite it.
    pub async fn crew_counterexample_cancel_comparison(
        &self,
        project: &str,
        id: &str,
    ) -> Result<CounterexampleComparisonView> {
        self.counterexample_access(project)?;
        let record = self.store.counterexample_comparison(project, id)?;
        let record = match record.state {
            ComparisonState::Running => {
                let cancelled = self.store.counterexample_transition_comparison(
                    project,
                    id,
                    "comparison.cancel",
                    |row| {
                        if row.state == ComparisonState::Running {
                            row.state = ComparisonState::Inconclusive;
                            row.error = Some("The comparison was cancelled.".into());
                            row.classification = Some(ComparisonClassification::Inconclusive);
                            row.classification_reason =
                                Some("The comparison was cancelled.".into());
                        }
                        Ok(())
                    },
                )?;
                self.crew.counterexamples.cancel(id);
                if cancelled.error.as_deref() != Some("The comparison was cancelled.") {
                    return Err(CoreError::Invalid(
                        "The comparison already finished.".into(),
                    ));
                }
                cancelled
            }
            ComparisonState::Inconclusive
                if record.error.as_deref() == Some("The comparison was cancelled.") =>
            {
                record
            }
            _ => {
                return Err(CoreError::Invalid(
                    "The comparison already finished.".into(),
                ));
            }
        };
        Ok(self.comparison_view(record).await)
    }

    /// Reads one comparison with its current freshness and what the person may do now.
    pub async fn crew_counterexample_comparison(
        &self,
        project: &str,
        id: &str,
    ) -> Result<CounterexampleComparisonView> {
        self.counterexample_access(project)?;
        let record = self.store.counterexample_comparison(project, id)?;
        Ok(self.comparison_view(record).await)
    }

    /// A person removes one settled comparison that is not bound to a Reality run.
    pub fn crew_counterexample_delete_comparison(&self, project: &str, id: &str) -> Result<()> {
        self.counterexample_access(project)?;
        self.store.counterexample_delete_comparison(project, id)
    }
}
