use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use orbyn_contracts as wire;

use super::reader::{NeedsYouReader, check_cancelled};
use super::{
    QUESTION_MAX, REASON_MAX, Scope, dismissible, fixed_reason, line, worker_question_text,
};
use crate::crew::flow::scrub::Scrub;
use crate::crew::wire_name;
use crate::error::Result;
use crate::plugins::kernel::CallCancel;
use crate::redaction::Redactor;
use crate::store::{ManualCheckState, NeedsYouTask};
use crate::util::format_unix;

impl NeedsYouReader<'_> {
    pub(super) fn collect_task_needs_you(
        &self,
        (scope, cancel): (Scope<'_>, Option<CallCancel<'_>>),
        _person: &Arc<Redactor>,
        scrubs: &mut BTreeMap<String, Scrub>,
        seen: &mut BTreeSet<String>,
        items: &mut Vec<wire::NeedsYouItem>,
        stopped: &mut Vec<NeedsYouTask>,
    ) -> Result<()> {
        check_cancelled(cancel)?;
        let could_not_stop: Vec<_> = self
            .store
            .crew_could_not_stop(scope.crew(), scope.project())?
            .into_iter()
            .filter(|w| {
                scope.keeps(w.project_id.as_deref(), &w.task.crew_id)
                    && seen.insert(w.task.id.clone())
            })
            .collect();
        let cns_ids: Vec<String> = could_not_stop.iter().map(|w| w.task.id.clone()).collect();
        let cns_briefs = self.store.crew_briefs_by_tasks(&cns_ids)?;
        let mut cns_routes = self.store.crew_route_decisions_by_tasks(&cns_ids)?;
        for waiting in could_not_stop {
            let kind = wire::NeedsYouKind::CouldNotStop;
            let brief = cns_briefs.get(&waiting.task.id);
            let route = cns_routes.get_mut(&waiting.task.id).and_then(Vec::pop);
            let scrub = self.scrub_for(scrubs, &waiting.task.crew_id)?;
            let name = brief.and_then(|b| line(scrub.text(&b.outcome, REASON_MAX)));
            let engine = route.as_ref().map(|r| r.engine.as_str().to_owned());
            let model = route.as_ref().map(|r| scrub.text(r.model.as_str(), 80));
            let task_kind = brief.map(|b| wire_name(&b.kind));
            items.push(wire::NeedsYouItem {
                id: waiting.task.id.clone(),
                kind,
                project_id: waiting.project_id,
                crew_id: Some(waiting.task.crew_id),
                since: waiting.since,
                dismissible: dismissible(kind),
                reason: fixed_reason(kind).map(str::to_owned),
                name,
                engine,
                model,
                task_kind,
                question: None,
                question_hidden: false,
                checks_undecided: None,
                thread_id: None,
                question_id: None,
                worker_role: None,
                code: None,
                free_bytes: None,
                floor_gb: None,
                version: None,
            });
        }

        // A crew WORKER's engine question that waits for the person (`AskUserQuestion` in its run). The item is read from the live
        // pending question joined to the worker's own thread, so it is the question's own wait: answered, dismissed, timed out or
        // ended with its run, the question leaves `pending` and the item is gone with it; nothing is stored here that could
        // outlive it. It reads as the task's question (`TaskNeedsPerson`), so every reader draws it as the one question row, and
        // it comes before the task's other rules so one question is one item. The person answers it where every engine question
        // is answered, in the worker's thread.
        check_cancelled(cancel)?;
        let worker_waits: Vec<_> = self
            .store
            .crew_worker_questions(scope.crew(), scope.project())?
            .into_iter()
            .filter(|w| {
                scope.keeps(w.project_id.as_deref(), &w.task.crew_id)
                    && seen.insert(w.task.id.clone())
            })
            .collect();
        let wq_ids: Vec<String> = worker_waits.iter().map(|w| w.task.id.clone()).collect();
        let wq_briefs = self.store.crew_briefs_by_tasks(&wq_ids)?;
        for wait in worker_waits {
            let kind = wire::NeedsYouKind::TaskNeedsPerson;
            let asked = worker_question_text(&wait.questions);
            let (reason, question, hidden) = {
                let scrub = self.scrub_for(scrubs, &wait.task.crew_id)?;
                // The scan decides for the whole text: when it hides a secret neither the question nor the reason is given.
                let (question, hidden) = scrub.marked(&asked, QUESTION_MAX);
                if hidden {
                    (None, None, true)
                } else {
                    (line(scrub.text(&asked, REASON_MAX)), line(question), false)
                }
            };
            let name =
                self.title_from_brief(scrubs, wq_briefs.get(&wait.task.id), &wait.task.crew_id)?;
            items.push(wire::NeedsYouItem {
                id: wait.task.id.clone(),
                kind,
                project_id: wait.project_id,
                crew_id: Some(wait.task.crew_id),
                since: wait.since,
                dismissible: dismissible(kind),
                reason,
                name,
                engine: None,
                model: None,
                task_kind: None,
                question,
                question_hidden: hidden,
                checks_undecided: None,
                thread_id: Some(wait.worker_thread_id),
                question_id: None,
                worker_role: None,
                code: None,
                free_bytes: None,
                floor_gb: None,
                version: None,
            });
        }

        check_cancelled(cancel)?;
        let mut np_tasks = Vec::new();
        for place in self.store.crew_tasks_in_states(
            &["needs_person", "stopped"],
            scope.crew(),
            scope.project(),
        )? {
            if !scope.keeps(place.project_id.as_deref(), &place.task.crew_id) {
                continue;
            }
            if place.task.state == "stopped" {
                stopped.push(place);
            } else {
                np_tasks.push(place);
            }
        }
        let np_ids: Vec<String> = np_tasks.iter().map(|p| p.task.id.clone()).collect();
        let np_runs = self.store.crew_runs_by_tasks(&np_ids)?;
        let np_fixes = self.store.crew_fixes_by_tasks(&np_ids)?;
        let np_ev = self.store.crew_evidence_by_tasks(&np_ids)?;
        let np_gates = self.store.crew_gates_by_tasks(&np_ids)?;
        let np_checks = self.store.crew_manual_checks_by_tasks(&np_ids)?;
        let np_results = self.store.crew_results_by_tasks(&np_ids)?;
        let np_briefs = self.store.crew_briefs_by_tasks(&np_ids)?;
        for place in np_tasks {
            let tid = &place.task.id;
            let awaiting_manual = np_checks
                .get(tid)
                .is_some_and(|cs| cs.iter().any(|c| c.state == ManualCheckState::Awaiting));
            let kind = if Self::task_could_not_start_from_batch(
                &place.task,
                np_runs.get(tid),
                np_fixes.get(tid).map_or(&[], Vec::as_slice),
                np_ev.get(tid).map_or(&[], Vec::as_slice),
                np_gates.get(tid).map_or(&[], Vec::as_slice),
            ) {
                wire::NeedsYouKind::CouldNotStart
            } else if awaiting_manual {
                wire::NeedsYouKind::ManualCheck
            } else {
                wire::NeedsYouKind::TaskNeedsPerson
            };
            // The task's own scrubbed result first: for a task that could not start, that result is the refusal the person
            // acts on, and taking a kind's fixed words instead was hiding it from the Board card and the Inbox row.
            let (reason, question, question_hidden, undecided) = {
                let scrub = self.scrub_for(scrubs, &place.task.crew_id)?;
                let (reason, question, hidden, undecided) = Self::reason_from_results(
                    np_results.get(tid).map_or(&[], Vec::as_slice),
                    scrub,
                );
                let reason = reason.or_else(|| fixed_reason(kind).map(str::to_owned));
                let asked = (kind == wire::NeedsYouKind::TaskNeedsPerson).then_some(question);
                (
                    reason,
                    asked.flatten(),
                    hidden && kind == wire::NeedsYouKind::TaskNeedsPerson,
                    undecided && kind == wire::NeedsYouKind::TaskNeedsPerson,
                )
            };
            if seen.insert(place.task.id.clone()) {
                let name =
                    self.title_from_brief(scrubs, np_briefs.get(tid), &place.task.crew_id)?;
                items.push(wire::NeedsYouItem {
                    id: place.task.id.clone(),
                    kind,
                    project_id: place.project_id,
                    crew_id: Some(place.task.crew_id),
                    since: place.task.updated_at,
                    dismissible: dismissible(kind),
                    reason,
                    name,
                    engine: None,
                    model: None,
                    task_kind: None,
                    question,
                    question_hidden,
                    checks_undecided: undecided.then_some(true),
                    thread_id: place
                        .lead_thread_id
                        .filter(|_| kind == wire::NeedsYouKind::TaskNeedsPerson),
                    question_id: None,
                    worker_role: None,
                    code: None,
                    free_bytes: None,
                    floor_gb: None,
                    version: None,
                });
            }
        }

        check_cancelled(cancel)?;
        let merges = self
            .store
            .crew_waiting_merges(scope.crew(), scope.project())?;
        let task_ids: Vec<String> = merges.iter().map(|merge| merge.task_id.clone()).collect();
        let projects = self.store.crew_projects_of_tasks(&task_ids)?;
        let kept_merges: Vec<_> = merges
            .into_iter()
            .filter(|m| {
                scope.keeps(projects.get(&m.task_id).map(String::as_str), &m.crew_id)
                    && seen.insert(m.task_id.clone())
            })
            .collect();
        let merge_ids: Vec<String> = kept_merges.iter().map(|m| m.task_id.clone()).collect();
        let merge_briefs = self.store.crew_briefs_by_tasks(&merge_ids)?;
        for merge in kept_merges {
            // The merge record keeps no pull request title (the forge intent holds only its number), so the task's title names it.
            let name =
                self.title_from_brief(scrubs, merge_briefs.get(&merge.task_id), &merge.crew_id)?;
            items.push(wire::NeedsYouItem {
                id: merge.task_id.clone(),
                kind: wire::NeedsYouKind::MergeWaiting,
                project_id: projects.get(&merge.task_id).cloned(),
                crew_id: Some(merge.crew_id),
                since: format_unix(merge.merged_unix),
                dismissible: false,
                reason: fixed_reason(wire::NeedsYouKind::MergeWaiting).map(str::to_owned),
                name,
                engine: None,
                model: None,
                task_kind: None,
                question: None,
                question_hidden: false,
                checks_undecided: None,
                thread_id: None,
                question_id: None,
                worker_role: None,
                code: None,
                free_bytes: None,
                floor_gb: None,
                version: None,
            });
        }

        // A command Autopilot held for the person. The holds live in memory until decided, so this is a snapshot of that
        // book and not a store read; a command held for a worker's task is a wait of its own (the task may keep working
        // beside it, so it is not a task wait and does not take the task's place in the list).
        check_cancelled(cancel)?;
        let holds = self.held_waiting(self.now());
        if !holds.is_empty() {
            let task_ids: Vec<String> = holds.iter().map(|hold| hold.task_id.clone()).collect();
            let projects = self.store.crew_projects_of_tasks(&task_ids)?;
            let kept_holds: Vec<_> = holds
                .into_iter()
                .filter(|h| {
                    scope.keeps(projects.get(&h.task_id).map(String::as_str), &h.crew_id)
                        && seen.insert(h.id.clone())
                })
                .collect();
            let hold_ids: Vec<String> = kept_holds.iter().map(|h| h.task_id.clone()).collect();
            let hold_briefs = self.store.crew_briefs_by_tasks(&hold_ids)?;
            for hold in kept_holds {
                let project = projects.get(&hold.task_id).cloned();
                let name =
                    self.title_from_brief(scrubs, hold_briefs.get(&hold.task_id), &hold.crew_id)?;
                items.push(wire::NeedsYouItem {
                    kind: wire::NeedsYouKind::CommandApproval,
                    id: hold.id,
                    project_id: project,
                    crew_id: Some(hold.crew_id),
                    since: format_unix(hold.held_at),
                    dismissible: dismissible(wire::NeedsYouKind::CommandApproval),
                    reason: fixed_reason(wire::NeedsYouKind::CommandApproval).map(str::to_owned),
                    name,
                    engine: None,
                    model: None,
                    task_kind: None,
                    question: None,
                    question_hidden: false,
                    checks_undecided: None,
                    thread_id: None,
                    question_id: None,
                    worker_role: None,
                    code: None,
                    free_bytes: None,
                    floor_gb: None,
                    version: None,
                });
            }
        }

        Ok(())
    }
}
