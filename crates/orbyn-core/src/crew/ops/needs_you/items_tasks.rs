use std::collections::btree_map::Entry;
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
use crate::store::NeedsYouTask;
use crate::util::format_unix;

impl NeedsYouReader<'_> {
    pub(super) fn collect_task_needs_you(
        &self,
        (scope, cancel): (Scope<'_>, Option<CallCancel<'_>>),
        person: &Arc<Redactor>,
        scrubs: &mut BTreeMap<String, Scrub>,
        seen: &mut BTreeSet<String>,
        items: &mut Vec<wire::NeedsYouItem>,
        stopped: &mut Vec<NeedsYouTask>,
    ) -> Result<()> {
        check_cancelled(cancel)?;
        for waiting in self
            .store
            .crew_could_not_stop(scope.crew(), scope.project())?
        {
            if !scope.keeps(waiting.project_id.as_deref(), &waiting.task.crew_id) {
                continue;
            }
            if !seen.insert(waiting.task.id.clone()) {
                continue;
            }
            let kind = wire::NeedsYouKind::CouldNotStop;
            let brief = self.store.crew_brief(&waiting.task.id)?;
            let route = self.store.crew_route_decisions(&waiting.task.id)?.pop();
            let scrub = match scrubs.entry(waiting.task.crew_id.clone()) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => entry.insert(self.scrub(&waiting.task.crew_id)?),
            };
            let name = brief
                .as_ref()
                .and_then(|brief| line(scrub.text(&brief.outcome, REASON_MAX)));
            let engine = route.as_ref().map(|route| route.engine.as_str().to_owned());
            let model = route
                .as_ref()
                .map(|route| scrub.text(route.model.as_str(), 80));
            let task_kind = brief.as_ref().map(|brief| wire_name(&brief.kind));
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
        for wait in self
            .store
            .crew_worker_questions(scope.crew(), scope.project())?
        {
            if !scope.keeps(wait.project_id.as_deref(), &wait.task.crew_id)
                || !seen.insert(wait.task.id.clone())
            {
                continue;
            }
            let kind = wire::NeedsYouKind::TaskNeedsPerson;
            let asked = worker_question_text(&wait.questions);
            let scrub = match scrubs.entry(wait.task.crew_id.clone()) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => entry.insert(self.scrub(&wait.task.crew_id)?),
            };
            // The scan decides for the whole text: when it hides a secret neither the question nor the reason is given.
            let (question, hidden) = scrub.marked(&asked, QUESTION_MAX);
            let (reason, question) = if hidden {
                (None, None)
            } else {
                (line(scrub.text(&asked, REASON_MAX)), line(question))
            };
            let name = self.needs_you_title(person, scrubs, &wait.task.id, &wait.task.crew_id)?;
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
                continue;
            }
            let kind = if self.task_could_not_start(&place.task)? {
                wire::NeedsYouKind::CouldNotStart
            } else if !self
                .store
                .crew_manual_checks_waiting(&place.task.id)?
                .is_empty()
            {
                wire::NeedsYouKind::ManualCheck
            } else {
                wire::NeedsYouKind::TaskNeedsPerson
            };
            // The task's own scrubbed result first: for a task that could not start, that result is the refusal the person
            // acts on, and taking a kind's fixed words instead was hiding it from the Board card and the Inbox row.
            let (reason, question, question_hidden, undecided) = {
                let scrub = match scrubs.entry(place.task.crew_id.clone()) {
                    Entry::Occupied(entry) => entry.into_mut(),
                    Entry::Vacant(entry) => entry.insert(self.scrub(&place.task.crew_id)?),
                };
                let (reason, question, hidden, undecided) =
                    self.needs_you_reason(&place.task.id, scrub)?;
                let reason = match reason {
                    Some(reason) => Some(reason),
                    None => fixed_reason(kind).map(str::to_owned),
                };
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
                    self.needs_you_title(person, scrubs, &place.task.id, &place.task.crew_id)?;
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
        for merge in merges {
            if !scope.keeps(
                projects.get(&merge.task_id).map(String::as_str),
                &merge.crew_id,
            ) || !seen.insert(merge.task_id.clone())
            {
                continue;
            }
            // The merge record keeps no pull request title (the forge intent holds only its number), so the task's title names it.
            let name = self.needs_you_title(person, scrubs, &merge.task_id, &merge.crew_id)?;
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
            for hold in holds {
                let project = projects.get(&hold.task_id).cloned();
                if !scope.keeps(project.as_deref(), &hold.crew_id) || !seen.insert(hold.id.clone())
                {
                    continue;
                }
                let name = self.needs_you_title(person, scrubs, &hold.task_id, &hold.crew_id)?;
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
