//! Everything the Flow screens know about one work task, read once. Reads only: the store's read connection, never a
//! write, a process or a file. The answer key is not read into it; only its text, to withhold it from what is shown.

use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts::{Brief, Evidence, Gate, RouteDecision};
use serde_json::Value;

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::store::{CrewFix, CrewRun, CrewTask, MergeEntry, MergeRecord, Store};

pub(in crate::crew) struct Facts {
    pub task: CrewTask,
    pub run: Option<CrewRun>,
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
    /// Bulk-hydrates `Facts` for `tasks` in `O(1)` chunked store queries.
    pub(super) fn from_store_batch(
        store: &Store,
        tasks: Vec<CrewTask>,
        reviews: &mut BTreeMap<String, Value>,
    ) -> Result<Vec<Self>> {
        if tasks.is_empty() {
            return Ok(Vec::new());
        }
        let task_ids: Vec<String> = tasks.iter().map(|t| t.id.clone()).collect();
        let mut fixes_map = store.crew_fixes_by_tasks(&task_ids)?;
        let fix_task_ids: Vec<String> = fixes_map
            .values()
            .flatten()
            .map(|f| f.fix_task_id.clone())
            .collect();
        let fix_tasks = store.crew_tasks_by_ids(&fix_task_ids)?;

        let mut all_ids_set: BTreeSet<String> = task_ids.iter().cloned().collect();
        for tid in &task_ids {
            if let Some(fix) = fixes_map.get(tid).and_then(|v| v.last()) {
                all_ids_set.insert(fix.fix_task_id.clone());
            }
        }
        let all_ids: Vec<String> = all_ids_set.into_iter().collect();

        let ev_map = store.crew_evidence_by_tasks(&all_ids)?;
        let briefs_map = store.crew_briefs_by_tasks(&all_ids)?;
        let gates_map = store.crew_gates_by_tasks(&all_ids)?;
        let mut runs_map = store.crew_runs_by_tasks(&task_ids)?;
        let mut routes_map = store.crew_route_decisions_by_tasks(&task_ids)?;
        let mut entries_map = store.crew_merge_entries_by_tasks(&task_ids)?;
        let mut merges_map = store.crew_merges_by_tasks(&task_ids)?;

        let mut out = Vec::with_capacity(tasks.len());
        for task in tasks {
            let id = task.id.clone();
            let fixes: Vec<(CrewFix, String)> = fixes_map
                .remove(&id)
                .unwrap_or_default()
                .into_iter()
                .map(|fix| {
                    let st = fix_tasks
                        .get(&fix.fix_task_id)
                        .map_or_else(String::new, |t| t.state.clone());
                    (fix, st)
                })
                .collect();
            let mut evidence = ev_map.get(&id).cloned().unwrap_or_default();
            if let Some((fix, _)) = fixes.last()
                && let Some(latest) = ev_map.get(&fix.fix_task_id)
                && !latest.is_empty()
            {
                evidence = latest.clone();
            }
            let building = fixes
                .last()
                .map_or_else(|| id.clone(), |(fix, _)| fix.fix_task_id.clone());
            let build_evidence = ev_map.get(&building).cloned().unwrap_or_default();
            let build_brief = briefs_map.get(&building).map(|b| b.id.clone());
            let build_gates = gates_map
                .get(&building)
                .map(Vec::as_slice)
                .unwrap_or(&[])
                .iter()
                .filter(|g| {
                    g.stage == orbyn_contracts::GateStage::Checks
                        && build_brief.as_ref().is_some_and(|b| *b == g.subject)
                })
                .cloned()
                .collect();
            out.push(Facts {
                run: runs_map.remove(&id),
                brief: briefs_map.get(&id).cloned(),
                route: routes_map.get_mut(&id).and_then(Vec::pop),
                fixes,
                evidence,
                build_evidence,
                build_gates,
                gates: gates_map.get(&id).cloned().unwrap_or_default(),
                review: reviews.remove(&id).unwrap_or(Value::Null),
                entry: entries_map.remove(&id),
                record: merges_map.remove(&id),
                task,
            });
        }
        Ok(out)
    }

    pub(super) fn from_store(store: &Store, task: CrewTask, review: Value) -> Result<Self> {
        let id = task.id.clone();
        let mut fixes = Vec::new();
        for fix in store.crew_fixes_of(&id)? {
            let state = store
                .crew_task(&fix.fix_task_id)?
                .map_or_else(String::new, |t| t.state);
            fixes.push((fix, state));
        }
        let mut evidence = store.crew_evidence(&id)?;
        if let Some((fix, _)) = fixes.last() {
            let latest = store.crew_evidence(&fix.fix_task_id)?;
            if !latest.is_empty() {
                evidence = latest;
            }
        }
        let building = fixes
            .last()
            .map_or_else(|| id.clone(), |(fix, _)| fix.fix_task_id.clone());
        let build_evidence = store.crew_evidence(&building)?;
        let build_brief = store.crew_brief(&building)?.map(|b| b.id);
        let build_gates = store
            .crew_gates(&building)?
            .into_iter()
            .filter(|g| {
                g.stage == orbyn_contracts::GateStage::Checks
                    && build_brief
                        .as_ref()
                        .is_some_and(|brief| *brief == g.subject)
            })
            .collect();
        Ok(Facts {
            run: store.crew_run(&id)?,
            brief: store.crew_brief(&id)?,
            route: store.crew_route_decisions(&id)?.pop(),
            fixes,
            evidence,
            build_evidence,
            build_gates,
            gates: store.crew_gates(&id)?,
            review,
            entry: store.merge_entry(&id)?,
            record: store.crew_merge(&id)?,
            task,
        })
    }
}

impl Core {
    pub(in crate::crew) fn flow_facts_batch(&self, tasks: Vec<CrewTask>) -> Result<Vec<Facts>> {
        let task_ids: Vec<String> = tasks.iter().map(|t| t.id.clone()).collect();
        let mut reviews = self
            .review_statuses_by_subjects(&task_ids)
            .map_err(|_| CoreError::Internal("the review could not be read".into()))?;
        Facts::from_store_batch(&self.store, tasks, &mut reviews)
    }

    pub(in crate::crew) fn flow_facts(&self, task: CrewTask) -> Result<Facts> {
        let review = self
            .review_status(&task.id)
            .map_err(|_| CoreError::Internal("the review could not be read".into()))?;
        Facts::from_store(&self.store, task, review)
    }
}
