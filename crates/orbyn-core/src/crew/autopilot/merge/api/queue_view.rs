use std::collections::HashMap;
use std::path::Path;

use orbyn_contracts as wire;
use serde_json::Value;

use super::scrub::{Scrub, Scrubs, log_row};
use super::{
    ACTIVE, ACTIVE_MAX, DIGEST_HOURS_MAX, FORECAST_MAX, Page, RECENT, ROWS_MAX, mode_wire,
    risk_wire, slice, strings, to_u32,
};
use crate::app::Core;
use crate::crew::autopilot::merge::gitops;
use crate::crew::autopilot::merge::risk::{
    HIGH_REVERT_PERMILLE, LARGE_FILES, LARGE_LINES, MIN_SAMPLE, Risk, WINDOW_DAYS,
};
use crate::crew::autopilot::{IN_A_ROW, IN_A_RUN, RULES, review_window};
use crate::crew::needs_you::Scope;
use crate::crew::{redact, valid_id};
use crate::error::{CoreError, Result};
use crate::store::{EVENT_KINDS, MergeEntry, MergeRecord};

impl Core {
    /// What waits to merge, in the order queued, one page, with what the queue will do next and what a dry run of the
    /// queued candidates' merges onto the branch says.
    pub async fn autopilot_merge_queue(&self, page: Page) -> Result<wire::AutopilotMergeQueue> {
        self.crew_preview_only()?;
        let (all, _) = self.store.merge_entries_page(&ACTIVE, ACTIVE_MAX, 0)?;
        let mut scrubs = Scrubs::new(self)?;
        let mut ahead: HashMap<(String, String), u32> = HashMap::new();
        let mut rows = Vec::with_capacity(all.len());
        for entry in &all {
            let key = (entry.repo.clone(), entry.branch.clone());
            let before = ahead.get(&key).copied().unwrap_or(0);
            let forge = self.store.crew_forge_merge(&entry.task_id)?;
            // The forge lane skips an intent that waits on a person, so it is not ahead of anything.
            let skipped = forge
                .as_ref()
                .is_some_and(|f| f.phase == crate::store::ForgePhase::NeedsPerson);
            if matches!(entry.state.as_str(), "queued" | "blocked") && !skipped {
                *ahead.entry(key).or_default() += 1;
            }
            let scrub = scrubs.of(&entry.task_id)?;
            let mut row = queue_entry(entry, before, &scrub);
            let leftover = self
                .store
                .crew_correction_for_task(&entry.task_id)?
                .map(|c| wire::AutopilotCorrectionLeftovers {
                    checkout: c.checkout,
                    reference: format!(
                        "refs/orbyn/corrections/{}",
                        c.task_id.get(7..).unwrap_or_default()
                    ),
                    branch: forge.as_ref().map(|f| f.source.clone()),
                });
            row.forge = forge.map(|f| wire::AutopilotForgeIntent {
                phase: crate::crew::wire_name(&f.phase),
                revision: f.revision,
                pull: f.pull,
                correction: leftover,
            });
            rows.push(row);
        }
        let count = |state: &str| to_u32(all.iter().filter(|e| e.state == state).count());
        let (checked, conflicts) = self.queue_conflicts(&all, &mut scrubs).await?;
        let forecast = wire::AutopilotForecast {
            next_task_id: all
                .iter()
                .find(|e| e.state == "queued")
                .map(|e| e.task_id.clone()),
            queued: count("queued"),
            blocked: count("blocked"),
            waiting_for_person: count("waiting"),
            checked,
            conflict_forecast: !conflicts.is_empty(),
            conflicts,
        };
        Ok(wire::AutopilotMergeQueue {
            entries: slice(&rows, page),
            total: to_u32(rows.len()),
            next_offset: page.next(rows.len()),
            forecast,
        })
    }

    /// A dry-run merge of each queued candidate onto its branch tip, up to [`FORECAST_MAX`], so the queue view says what
    /// would conflict now. A candidate whose repository or commit cannot be read locally is left out, never guessed at.
    async fn queue_conflicts(
        &self,
        entries: &[MergeEntry],
        scrubs: &mut Scrubs<'_>,
    ) -> Result<(u32, Vec<wire::AutopilotForecastConflict>)> {
        let mut tips: HashMap<(String, String), Option<String>> = HashMap::new();
        let mut checked = 0u32;
        // Every git call made here, so a run of failing candidates cannot make one read cost a call per queue entry.
        let mut attempts = 0u32;
        let mut conflicts = Vec::new();
        for entry in entries
            .iter()
            .filter(|e| matches!(e.state.as_str(), "queued" | "blocked"))
        {
            if attempts >= FORECAST_MAX {
                break;
            }
            // A forge merge is tried on the forge; its candidate may not be in this repository.
            if !matches!(self.store.crew_forge_merge(&entry.task_id), Ok(None)) {
                continue;
            }
            let key = (entry.repo.clone(), entry.branch.clone());
            let tip = match tips.get(&key) {
                Some(tip) => tip.clone(),
                None => {
                    attempts += 1;
                    let found = gitops::rev(
                        Path::new(&entry.repo),
                        &format!("refs/heads/{}", entry.branch),
                    )
                    .await
                    .ok();
                    tips.insert(key, found.clone());
                    found
                }
            };
            let Some(tip) = tip else { continue };
            // A custom merge driver would run a program of the repository's choosing during the dry run.
            if gitops::has_merge_driver(Path::new(&entry.repo)).await {
                continue;
            }
            attempts += 1;
            let Ok(paths) =
                gitops::conflict_paths(Path::new(&entry.repo), &tip, &entry.candidate).await
            else {
                continue;
            };
            checked += 1;
            if paths.is_empty() {
                continue;
            }
            conflicts.push(wire::AutopilotForecastConflict {
                task_id: entry.task_id.clone(),
                merge_commit: entry.candidate.clone(),
                paths: scrubs
                    .of(&entry.task_id)?
                    .texts(&paths)
                    .into_iter()
                    .take(gitops::CONFLICT_PATHS_MAX)
                    .collect(),
            });
        }
        Ok((checked, conflicts))
    }

    /// The watch on main: what it found for each merge, newest first, the latest breaks and reverts, and the bisect a watch
    /// is running now, if any.
    pub fn autopilot_watch(&self, page: Page) -> Result<wire::AutopilotWatch> {
        self.crew_preview_only()?;
        let (records, total) = self.store.crew_merges_page(page.limit, page.offset)?;
        let task_ids: Vec<String> = records.iter().map(|m| m.task_id.clone()).collect();
        let breaks = self
            .store
            .crew_autopilot_events_of_tasks(&task_ids, &["main_broken"])?;
        let mut scrubs = Scrubs::new(self)?;
        let rows = records
            .iter()
            .map(|m| {
                let flaky = m.watch == "broken"
                    && breaks
                        .get(&m.task_id)
                        .and_then(|events| events.last())
                        .is_some_and(|event| {
                            event.body.get("flaky").and_then(Value::as_bool) == Some(true)
                        });
                let scrub = scrubs.of(&m.task_id)?;
                Ok(watch_row(m, flaky, &scrub))
            })
            .collect::<Result<Vec<_>>>()?;
        let counts = self.store.crew_watch_counts()?;
        let of = |watch: &str| {
            counts
                .iter()
                .find(|(w, _)| w == watch)
                .map_or(0, |(_, n)| *n)
        };
        let recent = self
            .log_page(None, &["main_broken", "reverted", "person_told"], 0, RECENT)?
            .0;
        Ok(wire::AutopilotWatch {
            rows,
            total,
            next_offset: page.next(total as usize),
            broken: of("broken"),
            unwatched: of("unknown"),
            recent,
            // In memory and written only while a watch runs, so a restart shows no stale bisect.
            bisect: self
                .crew
                .bisect
                .lock()
                .ok()
                .and_then(|progress| progress.clone()),
        })
    }

    fn log_page(
        &self,
        task_id: Option<&str>,
        kinds: &[&str],
        offset: u32,
        limit: u32,
    ) -> Result<(Vec<wire::AutopilotLogRow>, u32)> {
        let (events, total) = self
            .store
            .crew_autopilot_events_page(task_id, kinds, limit, offset)?;
        let mut scrubs = Scrubs::new(self)?;
        let rows = events
            .iter()
            .map(|e| {
                let scrub = scrubs.of(&e.task_id)?;
                Ok(log_row(e, &scrub))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok((rows, total))
    }

    /// The approval ledger, newest first, for a task or for all. `kind` limits it to one kind of row.
    pub fn autopilot_log(
        &self,
        task_id: Option<&str>,
        kind: Option<&str>,
        page: Page,
    ) -> Result<wire::AutopilotLog> {
        self.crew_preview_only()?;
        if let Some(task) = task_id {
            valid_id(task)?;
        }
        let kinds: Vec<&str> =
            match kind {
                None => Vec::new(),
                Some(kind) => vec![*EVENT_KINDS.iter().find(|k| **k == kind).ok_or_else(|| {
                    CoreError::Invalid("that is not a kind of ledger row".into())
                })?],
            };
        let (rows, total) = self.log_page(task_id, &kinds, page.offset, page.limit)?;
        Ok(wire::AutopilotLog {
            rows,
            total,
            next_offset: page.next(total as usize),
        })
    }

    /// How close each running task is to a trip wire, and the wires that fired lately.
    pub fn autopilot_tripwires(&self) -> Result<wire::AutopilotTripwires> {
        self.crew_preview_only()?;
        let mut running = Vec::new();
        for (task, _) in self
            .store
            .crew_tasks_in_flight()?
            .into_iter()
            .take(ROWS_MAX)
        {
            let (in_a_row, in_a_run) = self.store.crew_autopilot_denials(&task.id)?;
            running.push(wire::AutopilotTripwireTask {
                task_id: task.id,
                crew_id: task.crew_id,
                state: task.state,
                in_a_row,
                in_a_run,
            });
        }
        Ok(wire::AutopilotTripwires {
            in_a_row_limit: IN_A_ROW,
            in_a_run_limit: IN_A_RUN,
            running,
            recent: self.log_page(None, &["tripwire"], 0, RECENT)?.0,
        })
    }

    /// The limits Autopilot works within, fixed in code, and who answers for the lead and as a second key.
    pub fn autopilot_guards(&self) -> Result<wire::AutopilotGuards> {
        self.crew_preview_only()?;
        let approvers = self
            .crew
            .autopilot
            .approvers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let window = |risk: Risk| wire::AutopilotReviewWindow {
            risk: risk_wire(risk.name()),
            hours: review_window(risk).and_then(|s| u32::try_from(s / 3600).ok()),
        };
        Ok(wire::AutopilotGuards {
            always_denied: RULES
                .iter()
                .map(|(id, rule)| wire::AutopilotRule {
                    id: (*id).to_owned(),
                    rule: (*rule).to_owned(),
                })
                .collect(),
            in_a_row_limit: IN_A_ROW,
            in_a_run_limit: IN_A_RUN,
            review_windows: vec![window(Risk::High), window(Risk::Medium), window(Risk::Low)],
            large_files: LARGE_FILES,
            large_lines: LARGE_LINES,
            high_revert_permille: HIGH_REVERT_PERMILLE,
            min_sample: MIN_SAMPLE,
            window_days: u32::try_from(WINDOW_DAYS).unwrap_or(60),
            default_mode: mode_wire(self.saved_default()?.unwrap_or_default()),
            lead_engine: approvers.lead.as_ref().map(|a| redact(a.engine())),
            second_key_engines: approvers
                .others
                .iter()
                .take(10)
                .map(|a| redact(a.engine()))
                .collect(),
        })
    }

    /// What merged, what was reverted and what waits for review in the last `hours` (1 to 720; 24 when absent). The
    /// `needs_person` count is the one needs-you field (KC3), not a recount of this digest's merge records.
    pub fn autopilot_digest(&self, now: i64, hours: Option<u32>) -> Result<wire::AutopilotDigest> {
        self.crew_preview_only()?;
        let hours = hours.unwrap_or(24);
        if !(1..=DIGEST_HOURS_MAX).contains(&hours) {
            return Err(CoreError::Invalid(format!(
                "hours is 1 to {DIGEST_HOURS_MAX}"
            )));
        }
        let since = now - i64::from(hours) * 3600;
        let merges = self.store.crew_all_merges()?;
        let digest_merge = |m: &MergeRecord| wire::AutopilotDigestMerge {
            task_id: m.task_id.clone(),
            risk: risk_wire(&m.risk),
            merge_commit: m.merge_commit.clone(),
            merged_unix: m.merged_unix,
        };
        let mut merged: Vec<&MergeRecord> =
            merges.iter().filter(|m| m.merged_unix >= since).collect();
        merged.sort_by_key(|m| std::cmp::Reverse(m.merged_unix));
        let waiting: Vec<&MergeRecord> = merges
            .iter()
            .filter(|m| m.review_state == "waiting")
            .collect();
        let since_text = time::OffsetDateTime::from_unix_timestamp(since)
            .ok()
            .and_then(|t| {
                t.format(&time::format_description::well_known::Rfc3339)
                    .ok()
            })
            .ok_or_else(|| CoreError::Invalid("that window is not valid".into()))?;
        let counts = self.store.crew_autopilot_counts_since(&since_text)?;
        let of = |kind: &str| {
            counts
                .iter()
                .find(|(k, _)| k == kind)
                .map_or(0, |(_, n)| *n)
        };
        let (reverted_events, _) =
            self.store
                .crew_autopilot_events_page(None, &["reverted"], to_u32(ROWS_MAX), 0)?;
        let reverted: Vec<wire::AutopilotDigestMerge> = reverted_events
            .iter()
            .filter(|e| crate::util::parse_time(&e.at).is_some_and(|t| t >= since))
            .filter_map(|e| merges.iter().find(|m| m.task_id == e.task_id))
            .map(digest_merge)
            .collect();
        let overdue = waiting
            .iter()
            .filter(|m| m.due_unix.is_some_and(|due| now > due))
            .count();
        // KC3: what waits for a person is the one needs-you field, the same read the Inbox, the Taskboard, the Review queue and
        // the dashboard take (dismissals included), not a count of this digest's own merge records that could drift from it.
        let needs_person = self.needs_you_all(Scope::Device)?.len();
        let mut digest = wire::AutopilotDigest {
            since_unix: since,
            until_unix: now,
            merged_count: to_u32(merged.len()),
            merged: merged
                .iter()
                .take(ROWS_MAX)
                .map(|m| digest_merge(m))
                .collect(),
            reverted_count: of("reverted"),
            reverted,
            waiting_review: to_u32(waiting.len()),
            overdue: to_u32(overdue),
            needs_person: to_u32(needs_person),
            denied: of("denied"),
            tripwires: of("tripwire"),
            areas_changed: self
                .store
                .area_events_since(since, to_u32(ROWS_MAX))?
                .into_iter()
                .map(|e| wire::AutopilotAreaChanged {
                    project: e.project_id,
                    area: redact(&e.area),
                    kind: e.kind,
                    from_mode: e.from_mode,
                    to_mode: e.to_mode,
                    decided_by: e.decided_by,
                    at: e.at,
                })
                .collect(),
            waited: 0,
            still_open: 0,
            quiet: false,
        };
        (digest.waited, digest.still_open) = self.digest_waited(since)?;
        digest.quiet = digest.waited == 0
            && digest.merged_count == 0
            && digest.reverted_count == 0
            && digest.waiting_review == 0
            && digest.needs_person == 0
            && digest.denied == 0
            && digest.tripwires == 0
            && digest.areas_changed.is_empty();
        Ok(digest)
    }
}

fn queue_entry(entry: &MergeEntry, ahead: u32, scrub: &Scrub) -> wire::AutopilotQueueEntry {
    wire::AutopilotQueueEntry {
        task_id: entry.task_id.clone(),
        crew_id: entry.crew_id.clone(),
        state: entry.state.clone(),
        risk: risk_wire(&entry.risk),
        reasons: scrub.texts(&strings(&entry.reasons)),
        areas: scrub.texts(&entry.areas),
        samples: scrub.texts(&entry.samples),
        engine: scrub.text(&entry.engine),
        files: entry.files,
        lines: entry.lines,
        mode: entry.mode.clone(),
        note: entry.note.as_deref().map(|n| scrub.text(n)),
        released: entry.released,
        queued_unix: entry.queued_unix,
        ahead,
        forge: None,
    }
}

fn watch_row(record: &MergeRecord, flaky: bool, scrub: &Scrub) -> wire::AutopilotWatchRow {
    wire::AutopilotWatchRow {
        task_id: record.task_id.clone(),
        merge_commit: record.merge_commit.clone(),
        risk: risk_wire(&record.risk),
        watch: record.watch.clone(),
        review_state: record.review_state.clone(),
        needs_person: record.needs_person.as_deref().map(|n| scrub.text(n)),
        reverted_commit: record.reverted_commit.clone(),
        reverted_reason: if record.review_state == "reverted" {
            record.reverted_reason.as_deref().map(|r| scrub.text(r))
        } else {
            None
        },
        flaky,
        merged_unix: record.merged_unix,
    }
}
