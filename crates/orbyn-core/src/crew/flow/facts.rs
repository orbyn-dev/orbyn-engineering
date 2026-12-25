//! Everything the Flow screens know about one work task, read once. Reads only: the store's read connection, never a
//! write, a process or a file. The answer key is not read into it; only its text, to withhold it from what is shown.

use orbyn_contracts::{Brief, Evidence, Gate, RouteDecision};
use serde_json::Value;

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::store::{
    CrewFix, CrewFlowBatch, CrewRead, CrewRun, CrewTask, MergeEntry, MergeRecord, Store,
};

pub(in crate::crew) struct Facts {
    pub task: CrewTask,
    pub run: Option<CrewRun>,
    pub background: bool,
    pub refusal: Option<String>,
    pub brief: Option<Brief>,
    /// The build's routing: the latest decision of the task.
    pub route: Option<RouteDecision>,
    /// The fixes that answered findings, oldest first, each with its task's state.
    pub fixes: Vec<(CrewFix, String)>,
    /// Evidence of the build now under way: the latest fix when it has any, else the task's own.
    pub evidence: Vec<Evidence>,
    /// The evidence of the task that is building now (the latest fix, else the task itself), and no other.
    pub build_evidence: Vec<Evidence>,
    /// That task's checks gates about its own brief, oldest first. A lead's repro gate on a finding is not one.
    pub build_gates: Vec<Gate>,
    pub gates: Vec<Gate>,
    /// `Core::review_status`, or an empty review when no lane ran.
    pub review: Value,
    pub entry: Option<MergeEntry>,
    pub record: Option<MergeRecord>,
}

impl Facts {
    /// The worker never ran: the task waits for a person (`needs_person`), no report of its worker was ever taken and nothing
    /// was checked. Only a start can end that way: the router refused, a worker that cannot be restricted was refused, or a
    /// setting blocked the launch. A task the checks could not decide has a report, so it is never this. It reads stored data
    /// only (`crew_runs.last_report_run`, which `begin_crew_verification` sets on the first report or missed report, the
    /// evidence and the fixes), so a task stored before this was written derives the same way, with no migration.
    pub(crate) fn could_not_start(&self) -> bool {
        self.task.state == "needs_person"
            && self
                .run
                .as_ref()
                .is_some_and(|run| run.last_report_run.is_none() && run.attempts == 0)
            && self.evidence.is_empty()
            && self.gates.is_empty()
            && self.fixes.is_empty()
    }
    pub(super) fn from_store(store: &Store, task: CrewTask, review: Value) -> Result<Self> {
        let batch = store.crew_flow_batch([task.id.as_str()], CrewRead::Board)?;
        Self::from_batch(&batch, task, review)
    }

    pub(super) fn from_batch(batch: &CrewFlowBatch, task: CrewTask, review: Value) -> Result<Self> {
        let data = batch.get(&task.id)?;
        let fixes = data
            .fixes
            .iter()
            .map(|(f, s)| (f.clone(), s.clone().unwrap_or_default()))
            .collect();
        let build = match data.fixes.last() {
            Some((fix, _)) => batch.get(&fix.fix_task_id)?,
            None => data,
        };
        let build_evidence = build.evidence.clone();
        let evidence = if build_evidence.is_empty() {
            data.evidence.clone()
        } else {
            build_evidence.clone()
        };
        let build_brief = build.brief.as_ref().map(|b| b.id.clone());
        let build_gates = build
            .gates
            .iter()
            .filter(|g| {
                g.stage == orbyn_contracts::GateStage::Checks
                    && build_brief
                        .as_ref()
                        .is_some_and(|brief| *brief == g.subject)
            })
            .cloned()
            .collect();
        Ok(Facts {
            background: data.background,
            refusal: data
                .results
                .iter()
                .rfind(|r| r.state == orbyn_contracts::ResultState::NeedsPerson)
                .map(|r| r.summary.clone()),
            run: data.run.clone(),
            brief: data.brief.clone(),
            route: data.routes.last().cloned(),
            fixes,
            evidence,
            build_evidence,
            build_gates,
            gates: data.gates.clone(),
            review,
            entry: data.entry.clone(),
            record: data.record.clone(),
            task,
        })
    }
}

impl Core {
    pub(super) fn flow_facts_batch(
        &self,
        tasks: Vec<CrewTask>,
    ) -> Result<impl Iterator<Item = Result<Facts>>> {
        let batch = self
            .store
            .crew_flow_batch(tasks.iter().map(|t| t.id.as_str()), CrewRead::List)?;
        Ok(tasks
            .into_iter()
            .map(move |task| Self::reviewed_facts(&batch, task)))
    }

    pub(in crate::crew) fn flow_facts(&self, task: CrewTask) -> Result<Facts> {
        let batch = self
            .store
            .crew_flow_batch([task.id.as_str()], CrewRead::List)?;
        Self::reviewed_facts(&batch, task)
    }

    fn reviewed_facts(batch: &CrewFlowBatch, task: CrewTask) -> Result<Facts> {
        let review = Self::review_from_batch(batch, &task.id)
            .map_err(|_| CoreError::Internal("the review could not be read".into()))?;
        Facts::from_batch(batch, task, review)
    }
}
