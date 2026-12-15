use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use orbyn_contracts as wire;

use super::scrub::{ActivePromotions, Scrub, Scrubs, certain_run_of};
use super::{
    Answering, COMMENT_MAX, LATER_MAX, MODES_MAX, Page, REVERT_REASON_MAX, cap, mode_wire,
    risk_wire, slice, strings, to_u32, valid_commit,
};
use crate::app::Core;
use crate::crew::autopilot::merge::queue::MergeTarget;
use crate::crew::autopilot::merge::review_queue::ReviewAnswer;
use crate::crew::autopilot::{Mode, PROMOTE_WINDOW_DAYS, event_record};
use crate::crew::background::parse_wire;
use crate::crew::{redact, valid_id, withhold};
use crate::error::{CoreError, Result};
use crate::redaction::cut_safely;

impl Core {
    /// Why a task's merge has its risk. Reads the queue row, else the merge that reached the branch.
    pub fn autopilot_risk(&self, task_id: &str) -> Result<wire::AutopilotRiskReport> {
        self.autopilot_risk_at(task_id, crate::util::unix_now())
    }

    /// [`Self::autopilot_risk`] with the clock the area records are counted against.
    pub fn autopilot_risk_at(&self, task_id: &str, now: i64) -> Result<wire::AutopilotRiskReport> {
        self.crew_preview_only()?;
        valid_id(task_id)?;
        let mut scrubs = Scrubs::new(self)?;
        let scrub = scrubs.of(task_id);
        let not_measured = vec!["test coverage of the touched code".to_owned()];
        if let Some(entry) = self.store.merge_entry(task_id)? {
            let ceiling = Mode::parse(&entry.mode).unwrap_or_default();
            let area_modes = self
                .area_modes_of(task_id, &entry.areas, ceiling, now)
                .iter()
                .map(|l| wire::AutopilotAreaMode {
                    area: scrub.text(&l.area),
                    mode: mode_wire(l.mode),
                    line: scrub.text(&l.line),
                })
                .collect();
            return Ok(wire::AutopilotRiskReport {
                task_id: entry.task_id.clone(),
                state: entry.state.clone(),
                risk: risk_wire(&entry.risk),
                reasons: scrub.texts(&strings(&entry.reasons)),
                samples: scrub.texts(&entry.samples),
                areas: scrub.texts(&entry.areas),
                engine: scrub.text(&entry.engine),
                files: entry.files,
                lines: entry.lines,
                mode: entry.mode.clone(),
                note: entry.note.as_deref().map(|n| scrub.text(n)),
                not_measured,
                area_modes,
            });
        }
        let record = self
            .store
            .crew_merge(task_id)?
            .ok_or_else(|| CoreError::NotFound("merge".into()))?;
        let ceiling = Mode::parse(&record.mode).unwrap_or_default();
        let area_modes = self
            .area_modes_of(task_id, &record.areas, ceiling, now)
            .iter()
            .map(|l| wire::AutopilotAreaMode {
                area: scrub.text(&l.area),
                mode: mode_wire(l.mode),
                line: scrub.text(&l.line),
            })
            .collect();
        Ok(wire::AutopilotRiskReport {
            task_id: record.task_id.clone(),
            state: "merged".to_owned(),
            risk: risk_wire(&record.risk),
            reasons: scrub.texts(&strings(&record.reasons)),
            samples: scrub.texts(&strings(&record.proof["risk_samples"])),
            areas: scrub.texts(&record.areas),
            engine: scrub.text(&record.engine),
            files: record.files,
            lines: record.lines,
            mode: record.mode.clone(),
            note: None,
            not_measured,
            area_modes,
        })
    }

    /// The after-merge Review queue and the background runs waiting with it: the merges most urgent first, one page, and
    /// every background run that stopped without a merge, oldest first.
    pub fn autopilot_review_queue(
        &self,
        now: i64,
        page: Page,
    ) -> Result<wire::AutopilotReviewQueue> {
        self.crew_preview_only()?;
        let all = self.crew_review_queue(now)?;
        let mut scrubs = Scrubs::new(self)?;
        let promotions = self.active_promoted_areas(now, &scrubs.display());
        let mut areas = crate::crew::autopilot::AreaCache::new();
        let total = all.merges.len();
        let background_total = all.background.len();
        // One window for both lists: the page continues while either one has more.
        let next_offset = page.next(total.max(background_total));
        // The person's own patterns mask the crew's name and the run's reason, as they mask every other field here.
        let background_runs = slice(&all.background, page)
            .into_iter()
            .map(|item| {
                let scrub = scrubs.of(&item.run_id);
                Ok(wire::AutopilotBackgroundReviewItem {
                    run_id: item.run_id,
                    crew_id: item.crew_id,
                    project_id: item.project_id,
                    crew_name: scrub.text(&item.crew_name),
                    template: parse_wire(&item.template)?,
                    state: parse_wire(&item.state)?,
                    stop_reason: item
                        .stop_reason
                        .as_deref()
                        .map(parse_wire::<wire::BackgroundStopReason>)
                        .transpose()?,
                    review_reason: item.review_reason.as_deref().map(|why| scrub.text(why)),
                    turns_spent: item.turns_spent,
                    minutes_spent: item.minutes_spent,
                    budget: wire::BackgroundBudget {
                        turns: item.budget_turns,
                        minutes: item.budget_minutes,
                    },
                    started_at: item.started_at,
                    ended_at: item.ended_at,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let merges = slice(&all.merges, page);
        let task_ids: Vec<String> = merges.iter().map(|item| item.task_id.clone()).collect();
        // Every break of the page's merges in one read; the last one is the newest outcome.
        let breaks = self
            .store
            .crew_autopilot_events_of_tasks(&task_ids, &["main_broken"])?;
        // Who reverted a merge: the watch tells the person after it reverts by itself, and a person's own revert writes no
        // such row (the same rule the dashboard reads).
        let told = self
            .store
            .crew_autopilot_events_of_tasks(&task_ids, &["person_told"])?;
        let items = merges
            .into_iter()
            .map(|item| {
                let scrub = scrubs.of(&item.task_id);
                let record = self.store.crew_merge(&item.task_id).ok().flatten();
                let watch = record
                    .as_ref()
                    .map_or_else(|| "unknown".to_owned(), |m| m.watch.clone());
                // A certain break names the run that made it certain. Any other outcome, or a merge whose break is
                // no longer the latest word, carries none.
                let certain_run = if watch == "broken" {
                    breaks
                        .get(&item.task_id)
                        .and_then(|events| events.last())
                        .and_then(|event| certain_run_of(&event.body))
                } else {
                    None
                };
                // The areas of this merge the breaker has lowered (or a person set to Off) now, each with its record.
                let area_modes = record
                    .as_ref()
                    .map(|m| {
                        let ceiling = Mode::parse(&m.mode).unwrap_or_default();
                        self.area_modes_cached(&mut areas, &m.task_id, &m.areas, ceiling, now)
                            .iter()
                            .filter(|l| l.marked())
                            .map(|l| wire::AutopilotAreaMode {
                                area: scrub.text(&l.area),
                                mode: mode_wire(l.mode),
                                line: scrub.text(&l.line),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let promoted_areas = if promotions.keys.is_empty() {
                    Vec::new()
                } else if let Some(m) = record.as_ref() {
                    match self.project_of_task(&item.task_id) {
                        Ok(Some(project_id)) => {
                            let mut seen_areas = BTreeSet::new();
                            let mut out = Vec::new();
                            for area_key in &m.areas {
                                if promotions
                                    .keys
                                    .contains(&(project_id.clone(), area_key.clone()))
                                    && seen_areas.insert(area_key.as_str())
                                {
                                    out.push(scrub.text(area_key));
                                }
                            }
                            out
                        }
                        Ok(None) => Vec::new(),
                        Err(error) => {
                            tracing::warn!(%error, task_id = %item.task_id, "could not read project for promoted areas");
                            Vec::new()
                        }
                    }
                } else {
                    Vec::new()
                };
                // The route that built the task, read before its id moves. A store error is no route: the rest of the row
                // still reads.
                let route = self
                    .store
                    .crew_route_decisions(&item.task_id)
                    .ok()
                    .and_then(|mut decisions| decisions.pop());
                let engine = route.as_ref().map(|route| route.engine.as_str().to_owned());
                let model = route
                    .as_ref()
                    .map(|route| cut_safely(&scrub.text(route.model.as_str()), 80));
                let reverted = item.review_state == "reverted";
                let reverted_by = reverted.then(|| {
                    let by_crew = told.get(&item.task_id).is_some_and(|events| {
                        events.iter().any(|event| {
                            event.body.get("about").and_then(|about| about.as_str())
                                == Some("reverted")
                        })
                    });
                    (if by_crew { "crew" } else { "person" }).to_owned()
                });
                // A forge revert goes through a corrective task; a local revert has the commit alone.
                let revert_task_id = if reverted {
                    self.store
                        .crew_forge_correction(&item.task_id)
                        .ok()
                        .flatten()
                        .map(|correction| correction.task_id)
                } else {
                    None
                };
                wire::AutopilotReviewItem {
                    review_state: if reverted { "reverted" } else { "pending" }.to_owned(),
                    reverted_by,
                    reverted_reason: item.reverted_reason.as_deref().map(|r| scrub.text(r)),
                    revert_commit: item.reverted_commit,
                    revert_task_id,
                    risk: risk_wire(item.risk.name()),
                    reasons: scrub.texts(&item.reasons),
                    merge_commit: item.merge_commit,
                    before_commit: item.before_commit,
                    candidate: item.candidate,
                    files: item.files,
                    lines: item.lines,
                    merged_unix: item.merged_unix,
                    due_unix: item.due_unix,
                    overdue: item.overdue,
                    proof: scrub.json(&item.proof),
                    not_verified: scrub.texts(&item.not_verified),
                    cost: scrub.json(&item.cost),
                    watch,
                    needs_person: item.needs_person.as_deref().map(|n| scrub.text(n)),
                    area_modes,
                    promoted_areas,
                    engine,
                    model,
                    certain_run,
                    task_id: item.task_id,
                }
            })
            .collect();
        Ok(wire::AutopilotReviewQueue {
            items,
            total: to_u32(total),
            next_offset,
            background_runs,
            background_total: to_u32(background_total),
            // KC3: the Inbox's waits, from the one needs-you field the queue already read.
            waiting_elsewhere: all
                .waiting_elsewhere
                .into_iter()
                .map(|(kind, count)| wire::AutopilotWaitingElsewhere { kind, count })
                .collect(),
            now_unix: now,
            promoted_areas: promotions.banners,
        })
    }

    fn active_promoted_areas(&self, now: i64, scrub: &Scrub) -> ActivePromotions {
        let since = now - PROMOTE_WINDOW_DAYS * 86_400;
        let events = match self.store.promoted_area_events_since(since, MODES_MAX) {
            Ok(events) => events,
            Err(error) => {
                tracing::warn!(%error, "could not read promoted area events for the Review queue");
                return ActivePromotions::default();
            }
        };
        let mut seen = BTreeSet::new();
        let mut ceilings: HashMap<String, Mode> = HashMap::new();
        let mut banners = Vec::new();
        let mut keys = BTreeSet::new();
        for event in events {
            let key = (event.project_id.clone(), event.area.clone());
            if !seen.insert(key.clone()) {
                continue;
            }
            let ceiling = *ceilings
                .entry(event.project_id.clone())
                .or_insert_with(|| self.crew_project_mode(&event.project_id));
            if ceiling != Mode::Full {
                continue;
            }
            let trail = match self
                .store
                .area_events(&event.project_id, &event.area, MODES_MAX)
            {
                Ok(rows) => rows,
                Err(error) => {
                    tracing::warn!(%error, project = %event.project_id, area = %event.area, "could not read area events for the Review queue");
                    continue;
                }
            };
            if !trail
                .first()
                .is_some_and(|e| matches!(e.kind.as_str(), "promoted" | "override_cleared"))
            {
                continue;
            }
            let Some(promoted_pos) = trail.iter().position(|e| e.id == event.id) else {
                continue;
            };
            if trail[..promoted_pos]
                .iter()
                .any(|e| matches!(e.kind.as_str(), "demoted" | "recovery_reset" | "restored"))
            {
                continue;
            }
            let mode = match self.store.area_mode(&event.project_id, &event.area) {
                Ok(mode) => mode,
                Err(error) => {
                    tracing::warn!(%error, project = %event.project_id, area = %event.area, "could not read area mode for the Review queue");
                    continue;
                }
            };
            if !mode.is_some_and(|m| m.state == "follows" && m.person_override.is_none()) {
                continue;
            }
            let record = event_record(&event);
            let area = scrub.text(&event.area);
            keys.insert(key);
            banners.push(wire::AutopilotPromotedArea {
                project_id: event.project_id,
                area,
                area_key: event.area,
                promoted_at: event.at,
                record,
            });
        }
        banners.sort_by_key(|p| std::cmp::Reverse(p.promoted_at));
        ActivePromotions { banners, keys }
    }

    /// The merges after this one on its branch, which a revert has to leave alone or ask about. A read: the check that decides is
    /// the revert's own.
    pub async fn autopilot_revert_check(
        &self,
        task_id: &str,
    ) -> Result<wire::AutopilotRevertCheck> {
        self.crew_preview_only()?;
        valid_id(task_id)?;
        let record = self
            .store
            .crew_merge(task_id)?
            .ok_or_else(|| CoreError::NotFound("merge".into()))?;
        let later_records = super::super::revert_scope::later_merges(self, &record)?;
        // The same verdict the refusal uses, so the read and the answer always agree.
        let verdicts = super::super::revert_scope::depends(&record, &later_records).await;
        let later: Vec<wire::AutopilotLaterMerge> = later_records
            .into_iter()
            .zip(verdicts)
            .map(|(m, depends)| wire::AutopilotLaterMerge {
                risk: risk_wire(&m.risk),
                task_id: m.task_id,
                merge_commit: m.merge_commit,
                depends,
            })
            .collect();
        let (later_merges, truncated) = cap(later, LATER_MAX);
        Ok(wire::AutopilotRevertCheck {
            task_id: record.task_id,
            merge_commit: record.merge_commit,
            already_reverted: record.review_state == "reverted",
            later_merges,
            truncated,
            // The core stores no cost of a revert (no duration, no engine use), and a revert is not the task's own cost: unknown.
            revert_estimate: None,
        })
    }

    /// A person's answer to a merge. The merge's repository and branch come from the stored merge, never from the request, and the
    /// request must name the merge commit it was shown. The rules (a revert is made and checked in a scratch checkout and refused
    /// when a later merge needs it, a branch that is checked out is never moved) are `crew_answer_review`'s.
    pub async fn autopilot_answer(
        self: &Arc<Self>,
        task_id: &str,
        body: &wire::AutopilotAnswerBody,
        answering: Answering,
        now: i64,
    ) -> Result<wire::AutopilotAnswered> {
        self.crew_preview_only()?;
        valid_id(task_id)?;
        valid_commit(&body.merge_commit)?;
        let record = self
            .store
            .crew_merge(task_id)?
            .ok_or_else(|| CoreError::NotFound("merge".into()))?;
        if !record.merge_commit.eq_ignore_ascii_case(&body.merge_commit) {
            return Err(CoreError::Invalid(
                "This merge changed since it was shown. Reload the Review queue.".into(),
            ));
        }
        if (body.reason.is_some() || body.scope.is_some())
            && !matches!(answering, Answering::Revert)
        {
            return Err(CoreError::Invalid(
                "Only a revert takes a reason or a scope.".into(),
            ));
        }
        let mut reason = None;
        let answer = match answering {
            Answering::LooksGood => ReviewAnswer::LooksGood,
            Answering::Revert => {
                if let Some(text) = body.reason.as_deref() {
                    let text = text.trim();
                    if text.is_empty() || text.chars().count() > REVERT_REASON_MAX {
                        return Err(CoreError::Invalid(format!(
                            "A reason is 1 to {REVERT_REASON_MAX} characters."
                        )));
                    }
                    let needles = Scrubs::for_storing(self).of(task_id).needles.clone();
                    reason = Some(withhold(&redact(text), &needles));
                }
                ReviewAnswer::Revert(reason.clone())
            }
            Answering::Comment => ReviewAnswer::Comment(self.clean_comment(task_id, body)?),
        };
        let target = MergeTarget {
            repo: PathBuf::from(&record.repo),
            branch: record.branch.clone(),
            owed: None,
        };
        let scope = body.scope.unwrap_or(wire::AutopilotRevertScope::Alone);
        let forge = self.store.crew_forge_merge(task_id)?.is_some();
        if forge && scope == wire::AutopilotRevertScope::WithLater {
            return Err(CoreError::Invalid(
                "A forge merge is reverted by its corrective PR, alone; it cannot be reverted with later merges.".into(),
            ));
        }
        // A local revert goes through the scoped path, which learns from each revert it makes; a forge revert only queues the
        // corrective PR, so nothing is reverted yet and nothing is learned.
        let (commit, revert_commits) = if matches!(answering, Answering::Revert) && !forge {
            let made = self
                .crew_revert_scoped(task_id, reason.as_deref(), scope, &target, now)
                .await?;
            let commits: Vec<String> = made.into_iter().map(|(_, commit)| commit).collect();
            (commits.last().cloned(), commits)
        } else {
            let commit = self
                .crew_answer_review(task_id, answer, &target, now)
                .await?;
            if matches!(answering, Answering::Revert) && commit.is_some() {
                self.learn_person_merge_revert(task_id);
            }
            let commits = commit.iter().cloned().collect();
            (commit, commits)
        };
        // A forge revert queues a corrective PR: show exactly which commit will be pushed onto which base.
        let correction = if matches!(answering, Answering::Revert) {
            self.store.crew_forge_correction(task_id)?
        } else {
            None
        };
        Ok(wire::AutopilotAnswered {
            task_id: task_id.to_owned(),
            review_state: self
                .store
                .crew_merge(task_id)?
                .ok_or_else(|| CoreError::NotFound("merge".into()))?
                .review_state,
            revert_commit: commit,
            reason,
            revert_commits,
            candidate: correction.as_ref().map(|c| c.candidate.clone()),
            base: correction.map(|c| c.base),
        })
    }

    /// The comment as it is stored and shown: 1 to `COMMENT_MAX` characters, a secret redacted and the answer key's text
    /// withheld. The one rule for the answer and its preview.
    fn clean_comment(&self, task_id: &str, body: &wire::AutopilotAnswerBody) -> Result<String> {
        let text = body.text.as_deref().map(str::trim).unwrap_or_default();
        if text.is_empty() || text.chars().count() > COMMENT_MAX {
            return Err(CoreError::Invalid(format!(
                "A comment is 1 to {COMMENT_MAX} characters."
            )));
        }
        let needles = Scrubs::for_storing(self).of(task_id).needles.clone();
        Ok(withhold(&redact(text), &needles))
    }

    /// The brief a Comment would give the crew's fix task, for the person to read before sending it. A read: the same
    /// checks as the answer (the merge, the whole commit the person saw, the comment's bounds), the same function builds
    /// the brief, and nothing is stored, started or logged.
    pub fn autopilot_comment_preview(
        &self,
        task_id: &str,
        body: &wire::AutopilotCommentPreviewBody,
    ) -> Result<wire::AutopilotCommentPreview> {
        self.crew_preview_only()?;
        valid_id(task_id)?;
        valid_commit(&body.merge_commit)?;
        let record = self
            .store
            .crew_merge(task_id)?
            .ok_or_else(|| CoreError::NotFound("merge".into()))?;
        if !record.merge_commit.eq_ignore_ascii_case(&body.merge_commit) {
            return Err(CoreError::Invalid(
                "This merge changed since it was shown. Reload the Review queue.".into(),
            ));
        }
        if record.review_state == "reverted" {
            return Err(CoreError::Invalid("this merge was already reverted".into()));
        }
        let comment = self.clean_comment(
            task_id,
            &wire::AutopilotAnswerBody {
                merge_commit: body.merge_commit.clone(),
                text: body.text.clone(),
                reason: None,
                scope: None,
            },
        )?;
        let original = self
            .store
            .crew_brief(task_id)?
            .ok_or_else(|| CoreError::NotFound("original brief".into()))?;
        let brief = super::super::comment::comment_fix_draft(&original, task_id, &comment);
        // The same mask every other field of the Review read goes through.
        let brief = Scrubs::new(self)?.of(task_id).json(&brief);
        Ok(wire::AutopilotCommentPreview { brief })
    }
}
