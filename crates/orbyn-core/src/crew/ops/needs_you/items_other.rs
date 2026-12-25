use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use orbyn_contracts as wire;

use super::reader::{NeedsYouReader, check_cancelled};
use super::{
    CAP, QUESTION_MAX, REASON_MAX, Scope, WORKER_STOPPED_TWICE, dismissible, fixed_reason, line,
    self_stop, stop_words,
};
use crate::crew::flow::scrub::Scrub;
use crate::crew::{valid_id, wire_name};
use crate::error::Result;
use crate::plugins::kernel::CallCancel;
use crate::redaction::Redactor;
use crate::store::NeedsYouTask;
use crate::util::format_unix;

impl NeedsYouReader<'_> {
    pub(super) fn collect_other_needs_you(
        &self,
        (scope, cancel): (Scope<'_>, Option<CallCancel<'_>>),
        person: &Arc<Redactor>,
        scrubs: &mut BTreeMap<String, Scrub>,
        seen: &mut BTreeSet<String>,
        items: &mut Vec<wire::NeedsYouItem>,
        stopped: &[NeedsYouTask],
    ) -> Result<()> {
        check_cancelled(cancel)?;
        // A merge the queue holds for the person before it lands (`waiting`), which is not a merge that already landed and
        // waits for review: the person's release is what moves it, and it is the queue's own row.
        let gate = self
            .store
            .crew_waiting_merge_entries(scope.crew(), scope.project())?;
        if !gate.is_empty() {
            let task_ids: Vec<String> = gate.iter().map(|entry| entry.task_id.clone()).collect();
            let projects = self.store.crew_projects_of_tasks(&task_ids)?;
            let kept_gate: Vec<_> = gate
                .into_iter()
                .filter(|e| {
                    scope.keeps(projects.get(&e.task_id).map(String::as_str), &e.crew_id)
                        && seen.insert(e.task_id.clone())
                })
                .collect();
            let gate_ids: Vec<String> = kept_gate.iter().map(|e| e.task_id.clone()).collect();
            let gate_briefs = self.store.crew_briefs_by_tasks(&gate_ids)?;
            for entry in kept_gate {
                let project = projects.get(&entry.task_id).cloned();
                let name =
                    self.title_from_brief(scrubs, gate_briefs.get(&entry.task_id), &entry.crew_id)?;
                items.push(wire::NeedsYouItem {
                    kind: wire::NeedsYouKind::MergeGateWaiting,
                    id: entry.task_id,
                    project_id: project,
                    crew_id: Some(entry.crew_id),
                    since: format_unix(entry.queued_unix),
                    dismissible: dismissible(wire::NeedsYouKind::MergeGateWaiting),
                    reason: fixed_reason(wire::NeedsYouKind::MergeGateWaiting).map(str::to_owned),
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

        // A crew worker's open `crew_ask` (or bus) question addressed to the lead/person, read directly from `crew_messages`
        // where no `answer` message replies to it yet and its task is not final. Surfacing this after task-level blockers
        // (`CouldNotStop`, `AskUserQuestion`, `CouldNotStart`, `ManualCheck`, `UNDECIDED_CHECKS`, merge waits) ensures an older
        // unanswered `crew_ask` never masks a task's blocking wait or Board card, while still surfacing every open question on
        // active non-blocking tasks so the person can reply inline and wake any paused `crew_ask` call.
        check_cancelled(cancel)?;
        let mut bus_question_tasks = BTreeSet::new();
        let mut seen_questions = BTreeSet::new();
        let bus_waits: Vec<_> = self
            .store
            .crew_bus_questions(scope.crew(), scope.project())?
            .into_iter()
            .filter(|w| {
                scope.keeps(w.project_id.as_deref(), &w.task.crew_id)
                    && !seen.contains(&w.task.id)
                    && seen_questions.insert(w.message.id.as_str().to_owned())
            })
            .collect();
        let bus_ids: Vec<String> = bus_waits.iter().map(|w| w.task.id.clone()).collect();
        let bus_briefs = self.store.crew_briefs_by_tasks(&bus_ids)?;
        for wait in bus_waits {
            bus_question_tasks.insert(wait.task.id.clone());
            let kind = wire::NeedsYouKind::TaskNeedsPerson;
            let asked = wait.message.body.as_str();
            let name =
                self.title_from_brief(scrubs, bus_briefs.get(&wait.task.id), &wait.task.crew_id)?;
            let scrub = self.scrub_for(scrubs, &wait.task.crew_id)?;
            // The scan decides for the whole text: when it hides a secret neither the question nor the reason is given.
            let (question, hidden) = scrub.marked(asked, QUESTION_MAX);
            let (reason, question) = if hidden {
                (None, None)
            } else {
                (line(scrub.text(asked, REASON_MAX)), line(question))
            };
            let raw_role = wait
                .member
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.starts_with("sha256:"))
                .or_else(|| {
                    wait.message
                        .author
                        .member
                        .as_ref()
                        .map(|m| m.as_str().trim())
                        .filter(|s| !s.is_empty() && !s.starts_with("sha256:"))
                })
                .or_else(|| {
                    wait.brief_kind
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                })
                .map(str::to_owned)
                .unwrap_or_else(|| wire_name(&wait.message.author.role));
            let worker_role = line(scrub.text(&raw_role, 60));
            let thread_id = wait
                .lead_thread_id
                .filter(|id| !id.trim().is_empty())
                .or_else(|| wait.worker_thread_id.filter(|id| !id.trim().is_empty()));
            items.push(wire::NeedsYouItem {
                id: wait.task.id.clone(),
                kind,
                project_id: wait.project_id,
                crew_id: Some(wait.task.crew_id),
                since: wait.message.created_at.as_str().to_owned(),
                dismissible: dismissible(kind),
                reason,
                name,
                engine: None,
                model: None,
                task_kind: None,
                question,
                question_hidden: hidden,
                checks_undecided: None,
                thread_id,
                question_id: Some(wait.message.id.as_str().to_owned()),
                worker_role,
                code: None,
                free_bytes: None,
                floor_gb: None,
                version: None,
            });
        }
        seen.extend(bus_question_tasks);

        check_cancelled(cancel)?;
        for review in self
            .store
            .background_reviews(scope.crew(), scope.project())?
        {
            if !review.run.review_waiting
                || !scope.keeps(Some(&review.project_id), &review.run.background_id)
                || !seen.insert(review.run.id.clone())
            {
                continue;
            }
            let since = review
                .run
                .ended_at
                .clone()
                .unwrap_or_else(|| review.run.updated_at.clone());
            items.push(wire::NeedsYouItem {
                id: review.run.id,
                kind: wire::NeedsYouKind::BackgroundReview,
                project_id: Some(review.project_id),
                crew_id: Some(review.run.background_id),
                since,
                dismissible: false,
                reason: fixed_reason(wire::NeedsYouKind::BackgroundReview).map(str::to_owned),
                name: None,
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

        // A watch beside them: one that turned failing and asked for the person, and one whose last three checks in a row could
        // not run. Both resolve themselves on a check that runs again, so neither is dismissible.
        check_cancelled(cancel)?;
        for watch in self.store.watch_raised(scope.crew(), scope.project())? {
            if !scope.keeps(Some(&watch.project_id), &watch.crew_id)
                || !seen.insert(watch.crew_id.clone())
            {
                continue;
            }
            // The could-not-run kind is the raised one only once the streak reaches three; before that a kept failing row is
            // still the failing kind.
            let could_not_run = watch.last_state == "could_not_run" && watch.error_streak >= 3;
            let kind = if could_not_run {
                wire::NeedsYouKind::WatchCouldNotRun
            } else {
                wire::NeedsYouKind::WatchFailing
            };
            let reason = if could_not_run {
                let why = watch
                    .last_reason
                    .as_deref()
                    .and_then(crate::crew::watch::CouldNotRun::of_word)
                    .map_or("could not run", crate::crew::watch::CouldNotRun::sentence);
                line(format!(
                    "{} checks in a row could not run: {why}.",
                    watch.error_streak
                ))
            } else {
                fixed_reason(kind).map(str::to_owned)
            };
            // A could-not-run row began with its latest check; a failing row began with the change that raised it.
            let at = if could_not_run {
                watch.last_checked_unix.or(watch.change_at)
            } else {
                watch.change_at.or(watch.last_checked_unix)
            }
            .unwrap_or_default();
            items.push(wire::NeedsYouItem {
                id: watch.crew_id.clone(),
                kind,
                project_id: Some(watch.project_id),
                crew_id: Some(watch.crew_id),
                since: format_unix(at),
                dismissible: false,
                reason,
                name: None,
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

        check_cancelled(cancel)?;
        let tripwire = self.store.crew_tasks_with_autopilot_event(
            "tripwire",
            scope.crew(),
            scope.project(),
        )?;
        let now = self.now();
        let stop_tripwire: Vec<_> = stopped
            .iter()
            .filter(|p| {
                (tripwire.contains(&p.task.id) || self_stop(&p.task, now))
                    && seen.insert(p.task.id.clone())
            })
            .collect();
        let stop_twice: Vec<_> = stopped
            .iter()
            .filter(|p| {
                // A second death keeps `stop_reason = 'engine_error'` for every old reader; the typed detail names it.
                p.task.stop_reason.as_deref() == Some("engine_error")
                    && p.task.stop_detail.as_deref() == Some(WORKER_STOPPED_TWICE)
                    && seen.insert(p.task.id.clone())
            })
            .collect();
        let mut stop_ids: Vec<String> = stop_tripwire.iter().map(|p| p.task.id.clone()).collect();
        stop_ids.extend(stop_twice.iter().map(|p| p.task.id.clone()));
        let stop_briefs = self.store.crew_briefs_by_tasks(&stop_ids)?;
        for place in stop_tripwire {
            let name = self.title_from_brief(
                scrubs,
                stop_briefs.get(&place.task.id),
                &place.task.crew_id,
            )?;
            items.push(wire::NeedsYouItem {
                id: place.task.id.clone(),
                kind: wire::NeedsYouKind::TripwireStop,
                project_id: place.project_id.clone(),
                crew_id: Some(place.task.crew_id.clone()),
                since: place.task.updated_at.clone(),
                dismissible: true,
                reason: stop_words(place.task.stop_reason.as_deref()).map(str::to_owned),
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
        for place in stop_twice {
            let name = self.title_from_brief(
                scrubs,
                stop_briefs.get(&place.task.id),
                &place.task.crew_id,
            )?;
            items.push(wire::NeedsYouItem {
                id: place.task.id.clone(),
                kind: wire::NeedsYouKind::WorkerStoppedTwice,
                project_id: place.project_id.clone(),
                crew_id: Some(place.task.crew_id.clone()),
                since: place.task.updated_at.clone(),
                dismissible: true,
                reason: fixed_reason(wire::NeedsYouKind::WorkerStoppedTwice).map(str::to_owned),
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

        // An escalated Counterexamples finding whose repair went to a channel-delegated task
        // (not a formal Crew task row) needs the person. It is a decision row: not dismissible, and
        // its Open thread action returns to the finding's Chief thread. Re-assigning or dismissing
        // the finding clears the item; a linked Crew task row is already shown by its own rule.
        check_cancelled(cancel)?;
        if scope.crew().is_none() {
            let escalated: Vec<_> = self
                .store
                .counterexample_escalated_findings()?
                .into_iter()
                .filter_map(|finding| {
                    if !scope.keeps(Some(&finding.project_id), "") {
                        return None;
                    }
                    let task_id = finding.assignment.as_ref()?.task_id.clone()?;
                    Some((finding, task_id))
                })
                .collect();
            let esc_ids: Vec<String> = escalated.iter().map(|(_, id)| id.clone()).collect();
            let existing = self.store.crew_tasks_by_ids(&esc_ids)?;
            for (finding, task_id) in escalated {
                if existing.contains_key(&task_id) || !seen.insert(task_id.clone()) {
                    continue;
                }
                let safe_title = crate::crew::guard::redact(&finding.title);
                let name = line(crate::redaction::cut_safely(
                    &person.dotted(&safe_title),
                    REASON_MAX,
                ));
                let sentence = format!(
                    "Counterexample '{}' still failed verification after {} repairs. Automatic work stopped; a person decides next.",
                    safe_title, finding.attempts
                );
                let reason = line(crate::redaction::cut_safely(
                    &person.dotted(&sentence),
                    REASON_MAX,
                ));
                items.push(wire::NeedsYouItem {
                    id: task_id,
                    kind: wire::NeedsYouKind::TaskNeedsPerson,
                    project_id: Some(finding.project_id.clone()),
                    crew_id: None,
                    since: finding.updated_at.clone(),
                    dismissible: false,
                    reason,
                    name,
                    engine: None,
                    model: None,
                    task_kind: None,
                    question: None,
                    question_hidden: false,
                    checks_undecided: Some(true),
                    thread_id: finding.thread_id.clone(),
                    question_id: None,
                    worker_role: None,
                    code: None,
                    free_bytes: None,
                    floor_gb: None,
                    version: None,
                });
            }
        }

        // Live low-disk pause: surface any scoped project whose volume is below crew_min_free_gb
        // so the Inbox and Dashboard warn immediately even before a start fails. Not dismissible:
        // it clears once disk space meets the floor.
        check_cancelled(cancel)?;
        if scope.crew().is_none() {
            let floor_gb = self.crew_min_free_gb();
            for project in self
                .projects()?
                .into_iter()
                .filter(|project| !project.library && !project.scratch)
                .filter(|project| scope.project().is_none_or(|id| id == project.id))
                .take(CAP)
            {
                let path = std::path::Path::new(&project.path);
                if let Some((free, reason)) = crate::crew::start::low_disk_check(path, floor_gb) {
                    let id = format!("disk-low:{}", project.id);
                    if valid_id(&id).is_ok() && seen.insert(id.clone()) {
                        let since = if project.created_at.is_empty() {
                            format_unix(now)
                        } else {
                            project.created_at
                        };
                        let safe = crate::crew::guard::redact(&project.name);
                        let name = line(crate::redaction::cut_safely(
                            &person.labelled(safe.trim()),
                            REASON_MAX,
                        ));
                        items.push(wire::NeedsYouItem {
                            id,
                            kind: wire::NeedsYouKind::CouldNotStart,
                            project_id: Some(project.id),
                            crew_id: None,
                            since,
                            dismissible: false,
                            reason: Some(reason),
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
                            code: Some("disk_low".to_owned()),
                            free_bytes: Some(free),
                            floor_gb: Some(floor_gb),
                            version: None,
                        });
                    }
                }
            }
        }

        // Open bounded maintenance repair proposals are durable Inbox waits. They are
        // project-scoped (no crew), so a crew-scoped board read skips them.
        check_cancelled(cancel)?;
        if !matches!(scope, Scope::Crew(_)) {
            let project = scope.project();
            for proposal in self.store.open_crew_feature_repair_proposals(project)? {
                if !seen.insert(proposal.id.clone()) {
                    continue;
                }
                items.push(wire::NeedsYouItem {
                    id: proposal.id,
                    kind: wire::NeedsYouKind::RepairProposal,
                    project_id: Some(proposal.project_id),
                    crew_id: None,
                    since: proposal.created_at,
                    dismissible: false,
                    reason: fixed_reason(wire::NeedsYouKind::RepairProposal).map(str::to_owned),
                    name: line(person.labelled(proposal.title.trim())),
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
