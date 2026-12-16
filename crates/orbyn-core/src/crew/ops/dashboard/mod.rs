//! The Crew dashboard read (`GET /api/crew/dashboard`, W12 in `docs/crew.md`, row G18 in
//! `docs/parity.md`): one repository's figures for one window, from this device's own Crew
//! records. The contract is [docs/crew-dashboard.md](../../../docs/crew-dashboard.md), and its
//! "Answers to the open questions" section says which record each figure comes from.
//!
//! The read writes nothing, needs no person key, and is refused as not found while Crew Preview
//! is off, like every Crew route. Nothing here decides anything and nothing is invented: a
//! figure the records cannot measure is left out (`cycle`, `cost`) rather than sent as `0`, and
//! free text is redacted, stripped of the task's answer-key text, masked by the person's
//! Settings › Secrets patterns, and capped. A store read that fails is `500 history_unreadable`.

use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts as wire;
use orbyn_contracts::{AnswerKey, Brief};
use serde_json::Value;

use crate::app::Core;
use crate::crew::autopilot::ledger;
use crate::crew::needs_you::Scope;
use crate::crew::working::working;
use crate::crew::{valid_id, wire_name};
use crate::error::{CoreError, Result};
use crate::redaction::Redactor;
use crate::store::{AutopilotEvent, LIVE_WORKERS_MAX, LiveWorker, MergeRecord};
use crate::util::parse_time;

/// A rate shows from this many merges; it is in the answer so the page never hard-codes it.
pub(super) const MIN_RATE_SAMPLE: u32 = 10;
/// A median shows from this many merges.
pub(super) const MIN_MEDIAN_SAMPLE: u32 = 5;
/// The longest free text the read sends, in characters. The page caps again at 60.
const TEXT_MAX: usize = 200;
/// What each list holds.
pub(super) const ENGINES_MAX: usize = 12;
pub(super) const AREAS_MAX: usize = 50;
pub(super) const REVERTS_MAX: usize = 20;
pub(super) const RECENT_MAX: usize = 20;
/// The most weeks one answer holds: 90 days is thirteen weeks and a part.
pub(super) const WEEKS_MAX: usize = 14;
/// The most repositories the project menu's counts answer. A person's project list is far shorter,
/// so this bound is never reached in practice; it is here so one answer is always small, and
/// `truncated` says when a list this long was cut rather than drawn as whole.
const PROJECTS_MAX: usize = 200;
/// The widest UTC offset a person can name, in minutes.
pub(super) const OFFSET_MINUTES_MAX: i32 = 840;
pub(super) const DAY_SECS: i64 = 86_400;
pub(super) const WEEK_SECS: i64 = 7 * DAY_SECS;

/// Ledger kinds that mean a person allowed, denied or dismissed a held command.
const APPROVAL_KINDS: [&str; 5] = [
    "held",
    "approved_once",
    "denied_by_person",
    "dismissed_by_person",
    "hold_used",
];

/// Ledger kinds that mean something waited on the person and none of them is an approval. A trip wire is one: the
/// crew stopped the task and a person had to deal with it, and a task merged by hand after such a stop still carries
/// the row. Leaving it out made that merge read as one that needed nothing.
const OTHER_NEEDED_KINDS: [&str; 4] = ["person", "main_broken", "merge_waiting", "tripwire"];

/// The ledger kinds this read looks at. The window's rows are fetched in one query over these,
/// never one task at a time and never the whole ledger. `tripwire` is here so a stop the person had to handle is
/// counted among what a merge needed; without it the row was never read and the merge read as unaided.
const DASHBOARD_KINDS: [&str; 11] = [
    "held",
    "approved_once",
    "denied_by_person",
    "dismissed_by_person",
    "hold_used",
    "person",
    "main_broken",
    "merge_waiting",
    "person_told",
    "reverted",
    "tripwire",
];

/// One merge with the records the answer needs beside it.
pub(super) struct Merge {
    record: MergeRecord,
    /// The brief's outcome, which the page shows as the title: scrubbed, withheld and capped.
    title: String,
    /// The model the brief named, when it named one: scrubbed, withheld and capped.
    model: Option<String>,
    /// The engine that did the work, scrubbed, withheld and capped.
    engine: String,
    /// The areas the merge touched, each scrubbed, withheld and capped.
    areas: Vec<String>,
    /// The moment the brief was accepted, in Unix seconds. Cycle time starts here.
    created_unix: Option<i64>,
    /// The task's rows in the approval ledger.
    events: Vec<AutopilotEvent>,
    /// The person answered an engine's question in this task.
    answered: bool,
}

impl Merge {
    /// Every ledger row of one kind.
    pub(super) fn events_of<'a>(
        &'a self,
        kind: &'a str,
    ) -> impl DoubleEndedIterator<Item = &'a AutopilotEvent> {
        self.events.iter().filter(move |e| e.kind == kind)
    }

    /// What the merge needed from the person after its brief. An approval and an answer come
    /// before "other"; everything else that waited on the person is "other".
    pub(super) fn needed(&self) -> wire::CrewNeeded {
        if self
            .events
            .iter()
            .any(|e| APPROVAL_KINDS.contains(&e.kind.as_str()))
        {
            wire::CrewNeeded::Approval
        } else if self.answered {
            wire::CrewNeeded::Answer
        } else if self
            .events
            .iter()
            .any(|e| OTHER_NEEDED_KINDS.contains(&e.kind.as_str()))
        {
            wire::CrewNeeded::Other
        } else {
            wire::CrewNeeded::Nothing
        }
    }

    /// True when nothing waited on the person after the brief.
    pub(super) fn unaided(&self) -> bool {
        self.needed() == wire::CrewNeeded::Nothing
    }

    /// True when the watch on main reverted the merge by itself: it tells the person after
    /// reverting what it reverted, and a person's own Revert writes no such row.
    pub(super) fn reverted_by_auto(&self) -> bool {
        self.events_of("person_told")
            .any(|e| e.body.get("about").and_then(Value::as_str) == Some("reverted"))
    }

    /// Whether the cause of the revert was certain. The watch reverts by itself only from a
    /// certain break; a person's revert is `false` when the watch recorded a break without
    /// certainty, `true` when it recorded one, and `null` when nothing recorded a cause.
    pub(super) fn revert_certain(&self) -> Option<bool> {
        if self.reverted_by_auto() {
            return Some(true);
        }
        self.events_of("main_broken").next_back().map(|event| {
            event
                .body
                .get("certain")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        })
    }

    /// When the revert was recorded, in Unix seconds. The merge's own time stands in when the
    /// ledger row carries no readable stamp, so the revert still has its place in the list.
    pub(super) fn reverted_at(&self) -> i64 {
        self.events_of("reverted")
            .filter_map(|e| parse_time(&e.at))
            .next_back()
            .unwrap_or(self.record.merged_unix)
    }

    /// The seconds from the brief to the merge, when both moments are known.
    pub(super) fn cycle_secs(&self) -> Option<i64> {
        let secs = self.record.merged_unix - self.created_unix?;
        (secs >= 0).then_some(secs)
    }

    /// The task's own checks, as the proof written at the merge records them.
    pub(super) fn checks(&self) -> wire::CrewChecks {
        let outcomes: Vec<&str> = self
            .record
            .proof
            .get("task_checks")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|check| check.get("outcome").and_then(Value::as_str))
            .collect();
        if outcomes
            .iter()
            .any(|outcome| matches!(*outcome, "fail" | "error"))
        {
            wire::CrewChecks::Failed
        } else if outcomes.is_empty() {
            wire::CrewChecks::None_
        } else {
            wire::CrewChecks::Passed
        }
    }

    /// The cost the merge's result reported, in its own unit. Tokens are summed from the two
    /// directions an engine may report; failing that, the billing unit's millionths.
    pub(super) fn cost(&self) -> Option<(String, u64)> {
        let cost = self.record.proof.get("cost")?.as_object()?;
        let field = |key: &str| cost.get(key).and_then(Value::as_u64);
        let (tokens_in, tokens_out) = (field("tokens_in"), field("tokens_out"));
        if tokens_in.is_some() || tokens_out.is_some() {
            return Some((
                "tokens".to_owned(),
                tokens_in.unwrap_or(0) + tokens_out.unwrap_or(0),
            ));
        }
        field("cost_micros").map(|micros| ("micros".to_owned(), micros))
    }
}

/// One engine's running total, and the one unit its cost may be added in.
pub(super) struct EngineTotal {
    model: Option<String>,
    row: wire::CrewDashboardEngine,
    amount: u64,
    unit: Option<String>,
    /// The engine reported two units, so no total is sent: a cost is never added across units.
    mixed: bool,
}

/// The first day of the week `unix` falls in, counted from Monday, in the person's own local
/// time: the offset the client sends, as the daily digest takes it. Returned as Unix seconds,
/// so the page draws the week the person sees and not a UTC one.
pub(super) fn local_week_start(unix: i64, offset_minutes: i32) -> i64 {
    let local = unix + i64::from(offset_minutes) * 60;
    // 1970-01-01 was a Thursday, so Monday is 0 and the day number moves by three.
    let weekday = (local.div_euclid(DAY_SECS) + 3).rem_euclid(7);
    (local.div_euclid(DAY_SECS) - weekday) * DAY_SECS - i64::from(offset_minutes) * 60
}

/// The median of a sorted, non-empty list.
pub(super) fn median(sorted: &[i64]) -> i64 {
    let middle = sorted.len() / 2;
    if sorted.len().is_multiple_of(2) {
        (sorted[middle - 1] + sorted[middle]) / 2
    } else {
        sorted[middle]
    }
}

/// The nearest-rank 90th percentile of a sorted, non-empty list.
pub(super) fn p90(sorted: &[i64]) -> i64 {
    sorted[(sorted.len() * 9).div_ceil(10).max(1) - 1]
}

/// Free text the page draws: the task's answer-key text is withheld, the person's own Settings ›
/// Secrets patterns mask it, the whole is redacted and checked once more, then capped, so a long
/// or a hostile outcome can be neither a whole screen nor a megabyte. Text that still fails the
/// check is withheld by [`ledger::shown_masked`] rather than sent.
pub(super) fn shown(text: &str, needles: &[String], person: &Redactor) -> String {
    ledger::shown_masked(text, needles, person)
        .chars()
        .take(TEXT_MAX)
        .collect()
}

/// The largest list each answer sends, lowered as one by the test hook.
#[derive(Clone, Copy)]
pub(super) struct Caps {
    pub(super) engines: usize,
    pub(super) areas: usize,
    pub(super) reverts: usize,
    pub(super) recent: usize,
}

impl Default for Caps {
    fn default() -> Self {
        Self {
            engines: ENGINES_MAX,
            areas: AREAS_MAX,
            reverts: REVERTS_MAX,
            recent: RECENT_MAX,
        }
    }
}

/// A store read that failed in this read: the Crew records on this device could not be read, and
/// the answer is the contract's `500 history_unreadable`, never a bare `internal`.
fn history_unreadable(error: CoreError) -> CoreError {
    match error {
        CoreError::Store(_)
        | CoreError::Io(_)
        | CoreError::Json(_)
        | CoreError::Internal(_)
        | CoreError::StoredDataDamaged(_)
        | CoreError::Unreadable(_) => CoreError::Refused {
            status: 500,
            code: "history_unreadable",
            message: "The Crew records on this device could not be read.".into(),
            detail: Value::Null,
        },
        other => other,
    }
}

/// Every record one window's merges need, read in a few queries for the whole window rather than
/// six per merge.
pub(super) struct WindowFacts {
    pub(super) briefs: BTreeMap<String, Brief>,
    pub(super) created: BTreeMap<String, String>,
    pub(super) keys: BTreeMap<String, AnswerKey>,
    pub(super) events: BTreeMap<String, Vec<AutopilotEvent>>,
    pub(super) answered: BTreeSet<String>,
}

impl Core {
    /// One repository's dashboard figures for a window: `days` of 30, 60 or 90 (60 when absent),
    /// with the weeks counted from the person's local Monday through `utc_offset_minutes`.
    pub fn crew_dashboard(
        &self,
        project: &str,
        days: Option<u32>,
        utc_offset_minutes: i32,
        now: i64,
    ) -> Result<wire::CrewDashboard> {
        self.crew_dashboard_with(project, days, utc_offset_minutes, now, Caps::default())
    }

    /// The same read with every bounded list cut at `cap`, so a test can prove `truncated` without
    /// writing more rows than production holds.
    #[cfg(test)]
    pub(crate) fn crew_dashboard_with_caps(
        &self,
        project: &str,
        days: Option<u32>,
        utc_offset_minutes: i32,
        now: i64,
        cap: usize,
    ) -> Result<wire::CrewDashboard> {
        self.crew_dashboard_with(
            project,
            days,
            utc_offset_minutes,
            now,
            Caps {
                engines: cap,
                areas: cap,
                reverts: cap,
                recent: cap,
            },
        )
    }

    fn crew_dashboard_with(
        &self,
        project: &str,
        days: Option<u32>,
        utc_offset_minutes: i32,
        now: i64,
        caps: Caps,
    ) -> Result<wire::CrewDashboard> {
        self.crew_preview_only()?;
        valid_id(project)?;
        let days = days.unwrap_or(wire::CREW_DASHBOARD_DAYS_DEFAULT);
        if !wire::CREW_DASHBOARD_DAYS.contains(&days) {
            return Err(CoreError::Invalid("days is 30, 60 or 90".into()));
        }
        if !(-OFFSET_MINUTES_MAX..=OFFSET_MINUTES_MAX).contains(&utc_offset_minutes) {
            return Err(CoreError::Invalid(format!(
                "utc_offset_minutes is -{OFFSET_MINUTES_MAX} to {OFFSET_MINUTES_MAX}"
            )));
        }
        // A project the service does not list is not found; a project whose record cannot be read
        // is an error, never a repository with no merges.
        self.store.project(project).map_err(history_unreadable)?;
        let since = now - i64::from(days) * DAY_SECS;
        // The project and the window are in SQL: the whole merge history is never handed back.
        let records = self
            .store
            .crew_merges_of_project_since(project, since)
            .map_err(history_unreadable)?;
        let task_ids: Vec<String> = records
            .iter()
            .map(|record| record.task_id.clone())
            .collect();
        let facts = self.window_facts(&task_ids)?;
        let person = self.display_redactor().map_err(history_unreadable)?;
        let window: Vec<Merge> = records
            .into_iter()
            .map(|record| merge_facts(record, &facts, &person))
            .collect();
        let mut answer = figures(project, days, now, utc_offset_minutes, window, caps);
        // KC3: the live row is read after the window and never narrowed by it. It is refused with the same
        // `history_unreadable` as the rest when a record cannot be read.
        answer.live = self.dashboard_live(project).map_err(history_unreadable)?;
        Ok(answer)
    }

    /// The project menu's counts (issue 975): every repository the service lists with its merges in
    /// the window, in one answer. The menu would otherwise read each repository's `trust` or
    /// `dashboard` before it could draw a count beside a name, which is why the built page shows no
    /// count at all. Counts only: nothing here is scrubbed because nothing here is text, and a
    /// repository with no Crew use answers `0` rather than being left out.
    pub fn crew_dashboard_projects(
        &self,
        days: Option<u32>,
        now: i64,
    ) -> Result<wire::CrewDashboardProjects> {
        self.crew_dashboard_projects_with(days, now, PROJECTS_MAX)
    }

    /// The same read with the repository list cut at `cap`, so a test can prove `truncated` without
    /// writing more projects than production holds.
    #[cfg(test)]
    pub(crate) fn crew_dashboard_projects_with_cap(
        &self,
        days: Option<u32>,
        now: i64,
        cap: usize,
    ) -> Result<wire::CrewDashboardProjects> {
        self.crew_dashboard_projects_with(days, now, cap)
    }

    fn crew_dashboard_projects_with(
        &self,
        days: Option<u32>,
        now: i64,
        cap: usize,
    ) -> Result<wire::CrewDashboardProjects> {
        self.crew_preview_only()?;
        let days = days.unwrap_or(wire::CREW_DASHBOARD_DAYS_DEFAULT);
        if !wire::CREW_DASHBOARD_DAYS.contains(&days) {
            return Err(CoreError::Invalid("days is 30, 60 or 90".into()));
        }
        let since = now - i64::from(days) * DAY_SECS;
        // Every project's count in one query, bounded in SQL by the window.
        let counts: BTreeMap<String, u32> = self
            .store
            .crew_merge_counts_since(since)
            .map_err(history_unreadable)?
            .into_iter()
            .collect();
        // The list itself is the service's projects, so the menu names every repository it can show. A list
        // that cannot be read is an error, never an empty menu, which would read as "no repository has merges".
        let projects = self.store.list_projects().map_err(history_unreadable)?;
        let truncated = projects.len() > cap;
        let rows = projects
            .iter()
            .take(cap)
            .map(|project| wire::CrewDashboardProjectCount {
                project: project.id.clone(),
                merges: counts.get(&project.id).copied().unwrap_or(0),
            })
            .collect();
        Ok(wire::CrewDashboardProjects {
            days,
            as_of: now,
            projects: rows,
            truncated,
        })
    }

    /// What waits and what works right now, for one repository (KC3): the dashboard's "Right now" row. Both
    /// counts come from one place: the one needs-you list (`needs_you_all`, the field `crew_needs_you` answers from, before its 200 cap)
    /// for the waits, so it agrees with the Inbox and the Taskboard including dismissals, and the one `working`
    /// function over this project's tasks for the workers. It is not windowed, writes nothing and starts nothing.
    fn dashboard_live(&self, project: &str) -> Result<wire::CrewDashboardLive> {
        let mut waits: BTreeMap<String, (wire::NeedsYouKind, u32)> = BTreeMap::new();
        for item in self.needs_you_all(Scope::Project(project))? {
            let row = waits.entry(wire_name(&item.kind)).or_insert((item.kind, 0));
            row.1 = row.1.saturating_add(1);
        }
        let mut needs_you: Vec<wire::CrewDashboardWaiting> = waits
            .into_values()
            .map(|(kind, count)| wire::CrewDashboardWaiting { kind, count })
            .collect();
        needs_you.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then_with(|| wire_name(&a.kind).cmp(&wire_name(&b.kind)))
        });

        let (workers, cut) = self
            .store
            .crew_live_workers_of_project(project, LIVE_WORKERS_MAX)?;
        let mut works: BTreeMap<String, (wire::FlowWorking, u32)> = BTreeMap::new();
        for LiveWorker { state, fix_state } in workers {
            let Some(word) = working(&state, fix_state.as_deref()) else {
                continue;
            };
            let word = word.wire();
            let row = works.entry(wire_name(&word)).or_insert((word, 0));
            row.1 = row.1.saturating_add(1);
        }
        let mut working: Vec<wire::CrewDashboardWorking> = works
            .into_values()
            .map(|(why, count)| wire::CrewDashboardWorking { why, count })
            .collect();
        working.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then_with(|| wire_name(&a.why).cmp(&wire_name(&b.why)))
        });
        // Idle (M23): this repository has run Crew work, none of it owns live work now and nothing waits for the person.
        // A repository that never ran a task has no workers yet, and a cut live read cannot say none is working.
        let idle = !cut
            && needs_you.is_empty()
            && working.is_empty()
            && self.store.crew_project_has_tasks(project)?;
        Ok(wire::CrewDashboardLive {
            needs_you,
            working,
            idle,
            truncated: cut,
        })
    }

    /// Every record the window's merges need, read for all their task ids at once. A store read
    /// that fails stops the answer with `history_unreadable` rather than counting that merge as
    /// one that needed nothing.
    fn window_facts(&self, task_ids: &[String]) -> Result<WindowFacts> {
        Ok(WindowFacts {
            briefs: self
                .store
                .crew_briefs_of_tasks(task_ids)
                .map_err(history_unreadable)?,
            created: self
                .store
                .crew_task_created_at(task_ids)
                .map_err(history_unreadable)?,
            keys: self
                .store
                .crew_answer_keys_of_tasks(task_ids)
                .map_err(history_unreadable)?,
            events: self
                .store
                .crew_autopilot_events_of_tasks(task_ids, &DASHBOARD_KINDS)
                .map_err(history_unreadable)?,
            answered: self
                .store
                .crew_answered_question_tasks(task_ids)
                .map_err(history_unreadable)?,
        })
    }
}

pub(super) fn capped<T>(mut rows: Vec<T>, max: usize) -> (Vec<T>, bool) {
    let more = rows.len() > max;
    rows.truncate(max);
    (rows, more)
}

mod figures;
use figures::{figures, merge_facts};

#[cfg(test)]
mod tests;
