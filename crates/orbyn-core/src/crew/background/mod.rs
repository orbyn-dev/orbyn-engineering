//! Background crews, their state at rest (docs/crew.md, "Background crews"). A background crew is a crew the person defines once for a
//! repository: a template, what would start it, a run budget set at creation and an on/off switch. It lives in the service's data
//! folder, never in the repository (architecture rule 4), so nothing here writes a file into a target.
//!
//! This module validates and redacts what the person sends, then hands it to `store::crew_background`, which audits every change
//! in the same transaction and holds the rules that must stand whatever the caller does. **No trigger fires and no engine starts
//! here:** the run functions are the seam slice 4h will call, and today only tests do. A run that reaches its budget stops with the
//! reason `budget` and waits for the person's review; the person settles that wait by acknowledging it, and the run keeps why it
//! waited. It has no merge authority (there is nothing to merge until a later slice brings a result through the Autopilot merge
//! queue). The crew also carries what each engine may spend on it in a day, fixed here and enforced by `background_daily`. With
//! the Crew Preview flag off every function answers "not found".

use orbyn_contracts as wire;

use std::path::Path;
use std::sync::Arc;

use crate::app::Core;
use crate::crew::autopilot::Screened;
use crate::crew::background_daily::local_day_and_reset;
use crate::crew::{Page, redact, valid_id, wire_name};
use crate::error::{CoreError, Result};
use crate::store::{BackgroundRow, BackgroundRunRow, NewBackground, RunEnd};

pub(in crate::crew) mod daily;
pub(in crate::crew) mod listeners;
pub(in crate::crew) mod start;
pub use orbyn_crew::background::triggers;
pub(in crate::crew) mod watch;
pub(in crate::crew) use orbyn_crew::background::wire_helpers;

#[cfg(debug_assertions)]
pub use wire_helpers::window_start_secs;
pub use wire_helpers::{
    BackgroundEnd, EVERY_HOURS_MAX, MINUTES_MAX, NAME_MAX, SETTING_MAX, TURNS_MAX,
    WATCH_COMMAND_MAX, window_start,
};
pub(in crate::crew) use wire_helpers::{
    DAILY_RUNS_MAX, DAILY_TURNS_MAX, OFFSET_MINUTES_MAX, invisible, is_daily_budget_run,
    next_offset, parse_wire, text,
};
use wire_helpers::{budget_wire, daily_wire, run_wire, trigger, trigger_wire, watch_refusal};

impl Core {
    /// Screens a watch's stored command the way the gate screens a command before it starts: the always-denied list (N1 to N10) and
    /// the blast-radius guard. The refusal names the rule and never the command, and a command the screen cannot read is refused.
    async fn screen_watch_command(&self, worktree: &str, command: &str) -> Result<()> {
        if let Screened::Refused(rule) = self
            .crew_screen_command(Path::new(worktree), None, &[], command)
            .await
        {
            return Err(CoreError::Invalid(watch_refusal(rule)));
        }
        Ok(())
    }

    pub(in crate::crew) fn background_run_wire(
        &self,
        run: BackgroundRunRow,
    ) -> Result<wire::BackgroundRun> {
        let task_id = self
            .store
            .crew_tasks_in_crew(&run.id)?
            .into_iter()
            .next()
            .map(|(task, _)| task.id);
        let daily_budget_reached = is_daily_budget_run(&run);
        let next_window_at = if daily_budget_reached {
            self.store
                .background_crew(&run.background_id)?
                .and_then(|crew| {
                    local_day_and_reset(crew.utc_offset_minutes, crate::util::unix_now())
                })
                .map(|(_, reset)| reset)
        } else {
            None
        };
        run_wire(run, task_id, daily_budget_reached, next_window_at)
    }

    fn background_wire(&self, crew: BackgroundRow) -> Result<wire::BackgroundCrew> {
        let (newest, waiting) = self.store.background_standing(&crew.id)?;
        let daily_info = (crew.daily_runs > 0 || crew.daily_turns > 0)
            .then(|| local_day_and_reset(crew.utc_offset_minutes, crate::util::unix_now()))
            .flatten();
        let daily_budget_reached = if let Some((ref day, _)) = daily_info {
            let live_capped = self.store.background_daily_cap_reached(
                &crew.id,
                day,
                crew.daily_runs,
                crew.daily_turns,
            )?;
            let newest_today_capped = newest.as_ref().is_some_and(|run| {
                is_daily_budget_run(run)
                    && crate::util::parse_time(run.ended_at.as_deref().unwrap_or(&run.started_at))
                        .and_then(|at| local_day_and_reset(crew.utc_offset_minutes, at))
                        .is_some_and(|(run_day, _)| run_day == *day)
            });
            live_capped || newest_today_capped
        } else {
            false
        };
        let next_window_at = daily_budget_reached
            .then(|| daily_info.map(|(_, reset)| reset))
            .flatten();
        // `idle`: nothing is running, nothing waits for the person, and the newest run did not stop for a reason that still needs them.
        // A run stopped by the person's own switch (`disabled`) needs nothing; a stop for the budget or a failure does. A run that
        // never started needs nothing either: the disk guard refused it, so it has a `reason_code` and no stop reason, the crew never
        // ran, and only the history row shows the refusal. A run that finished with work needs the person only while its review
        // waits: once the person acknowledges it, the crew reads idle.
        let state = match newest.as_ref().map(|run| {
            (
                run.state.as_str(),
                run.stop_reason.as_deref(),
                run.reason_code.as_deref(),
            )
        }) {
            Some(("running", _, _)) => wire::BackgroundState::Running,
            Some(("needs_review", _, _)) if waiting > 0 => wire::BackgroundState::NeedsReview,
            Some(("needs_review", _, _)) => wire::BackgroundState::Idle,
            Some(("stopped", None, Some(_))) if waiting == 0 => wire::BackgroundState::Idle,
            Some(("stopped", None, Some(_))) => wire::BackgroundState::NeedsReview,
            Some(("stopped", Some("disabled"), _)) | None if waiting == 0 => {
                wire::BackgroundState::Idle
            }
            Some(("stopped", Some("disabled"), _)) | None => wire::BackgroundState::NeedsReview,
            Some(("stopped", _, _)) => wire::BackgroundState::Stopped,
            Some((other, _, _)) => {
                return Err(CoreError::Internal(format!(
                    "a stored background run state is unknown: {other}"
                )));
            }
        };
        Ok(wire::BackgroundCrew {
            trigger: trigger_wire(&crew.trigger_kind, &crew.trigger_settings)?,
            budget: budget_wire(crew.budget_turns, crew.budget_minutes),
            daily: daily_wire(crew.daily_runs, crew.daily_turns),
            template: parse_wire(&crew.template)?,
            id: crew.id,
            project_id: crew.project_id,
            name: crew.name,
            enabled: crew.enabled,
            state,
            reviews_waiting: waiting,
            daily_budget_reached,
            next_window_at,
            created_at: crew.created_at,
            updated_at: crew.updated_at,
        })
    }

    pub(in crate::crew) fn background_row(&self, id: &str) -> Result<BackgroundRow> {
        valid_id(id)?;
        self.store
            .background_crew(id)?
            .ok_or_else(|| CoreError::NotFound("background crew".into()))
    }

    /// The background crews, by name, one page. `project` narrows the list to one project.
    pub fn background_list(
        &self,
        project: Option<&str>,
        page: Page,
    ) -> Result<wire::BackgroundCrewList> {
        self.crew_preview_only()?;
        if let Some(project) = project {
            valid_id(project)?;
        }
        let (rows, total) = self
            .store
            .background_crews_page(project, page.limit, page.offset)?;
        Ok(wire::BackgroundCrewList {
            crews: rows
                .into_iter()
                .map(|row| self.background_wire(row))
                .collect::<Result<_>>()?,
            total,
            next_offset: next_offset(page, total),
        })
    }

    pub fn background_get(&self, id: &str) -> Result<wire::BackgroundCrew> {
        self.crew_preview_only()?;
        self.background_wire(self.background_row(id)?)
    }

    /// Creates a background crew, off. The project must be a live project; every bound is checked here and again by the table. A
    /// watch's command is screened here, before anything is stored.
    pub async fn background_create(
        &self,
        create: &wire::BackgroundCrewCreate,
    ) -> Result<wire::BackgroundCrew> {
        self.crew_preview_only()?;
        valid_id(&create.project_id)?;
        let name = text("name", &create.name, NAME_MAX)?;
        let (kind, settings) = trigger(&create.trigger)?;
        if !(1..=TURNS_MAX).contains(&create.budget.turns) {
            return Err(CoreError::Invalid(format!(
                "the budget is 1 to {TURNS_MAX} turns"
            )));
        }
        if !(1..=MINUTES_MAX).contains(&create.budget.minutes) {
            return Err(CoreError::Invalid(format!(
                "the budget is 1 to {MINUTES_MAX} minutes"
            )));
        }
        // The daily budget is per engine, fixed like the run budget, and the day is the person's.
        if !(1..=DAILY_RUNS_MAX).contains(&create.daily.runs) {
            return Err(CoreError::Invalid(format!(
                "the daily budget is 1 to {DAILY_RUNS_MAX} runs"
            )));
        }
        if !(1..=DAILY_TURNS_MAX).contains(&create.daily.turns) {
            return Err(CoreError::Invalid(format!(
                "the daily budget is 1 to {DAILY_TURNS_MAX} turns"
            )));
        }
        if !(-OFFSET_MINUTES_MAX..=OFFSET_MINUTES_MAX).contains(&create.utc_offset_minutes) {
            return Err(CoreError::Invalid(format!(
                "utc_offset_minutes is -{OFFSET_MINUTES_MAX} to {OFFSET_MINUTES_MAX}"
            )));
        }
        let project = self.store.project(&create.project_id)?;
        if kind == "watch" {
            self.screen_watch_command(
                &project.path,
                settings["command"].as_str().unwrap_or_default(),
            )
            .await?;
        }
        let row = self.store.create_background_crew(
            &NewBackground {
                project_id: &create.project_id,
                name: &name,
                template: &wire_name(&create.template),
                trigger_kind: &kind,
                trigger_settings: &settings,
                budget_turns: create.budget.turns,
                budget_minutes: create.budget.minutes,
                daily_runs: create.daily.runs,
                daily_turns: create.daily.turns,
                utc_offset_minutes: create.utc_offset_minutes,
            },
            "user",
        )?;
        self.background_wire(row)
    }

    /// Changes a crew's name and, or, trigger. The project, template and budget are fixed at creation. A watch's command is screened
    /// here too, before anything is stored.
    pub async fn background_update(
        &self,
        id: &str,
        update: &wire::BackgroundCrewUpdate,
    ) -> Result<wire::BackgroundCrew> {
        self.crew_preview_only()?;
        let current = self.background_row(id)?;
        if update.name.is_none() && update.trigger.is_none() {
            return Err(CoreError::Invalid(
                "send a name or a trigger to change".into(),
            ));
        }
        let name = update
            .name
            .as_deref()
            .map(|name| text("name", name, NAME_MAX))
            .transpose()?;
        let trigger = update.trigger.as_ref().map(trigger).transpose()?;
        if let Some((kind, settings)) = &trigger
            && kind.as_str() == "watch"
        {
            let project = self.store.project(&current.project_id)?;
            self.screen_watch_command(
                &project.path,
                settings["command"].as_str().unwrap_or_default(),
            )
            .await?;
        }
        let row = self.store.update_background_crew(
            id,
            name.as_deref(),
            trigger
                .as_ref()
                .map(|(kind, settings)| (kind.as_str(), settings)),
            "user",
        )?;
        self.background_wire(row)
    }

    /// Turns a crew on or off, as the record only: turning it off ends a run in progress with the reason `disabled`, logged as the
    /// person, and (for a watch) writes one `turned_off` row to its change history. A person's turn-off goes through
    /// `background_turn_off`, which also stops the run's worker.
    pub fn background_set_enabled(&self, id: &str, enabled: bool) -> Result<wire::BackgroundCrew> {
        self.crew_preview_only()?;
        self.background_row(id)?;
        let row = self.store.set_background_enabled(id, enabled, "user")?;
        self.background_wire(row)
    }

    /// A person turns a crew off: the run in progress ends `disabled`, and every task of it that has not ended is cancelled, so the
    /// worker stops spending with the record. Cancelling after the record is safe: a task's end finds its run no longer running. A
    /// watch's change history gets one `turned_off` row, written with the switch.
    pub async fn background_turn_off(self: &Arc<Self>, id: &str) -> Result<wire::BackgroundCrew> {
        self.crew_preview_only()?;
        self.background_row(id)?;
        // The newest run whatever its state: a turn-off whose cancel failed leaves a `disabled` run with a live task, and pressing Off
        // again must try that cancel again.
        let running = self.store.background_standing(id)?.0.map(|run| run.id);
        let row = self.store.set_background_enabled(id, false, "user")?;
        if let Some(run) = running {
            self.cancel_background_tasks(&run).await;
        }
        self.background_wire(row)
    }

    /// Deletes a crew and its runs. Refused only while a run is in progress; waiting reviews go with the crew.
    pub fn background_delete(&self, id: &str) -> Result<()> {
        self.crew_preview_only()?;
        self.background_row(id)?;
        self.store.delete_background_crew(id, "user")
    }

    /// A crew's runs, newest first, one page.
    pub fn background_runs(&self, id: &str, page: Page) -> Result<wire::BackgroundRunList> {
        self.crew_preview_only()?;
        self.background_row(id)?;
        let (rows, total) = self
            .store
            .background_runs_page(id, page.limit, page.offset)?;
        Ok(wire::BackgroundRunList {
            runs: rows
                .into_iter()
                .map(|row| self.background_run_wire(row))
                .collect::<Result<_>>()?,
            total,
            next_offset: next_offset(page, total),
        })
    }

    /// One background run with the crew it belongs to, for "Open the run": the run's own state, times, reason and spend, and
    /// the crew's name and template. Behind the Crew Preview flag. An unknown run, or a run whose crew is not stored, is NotFound.
    pub fn background_run_detail(&self, run_id: &str) -> Result<wire::BackgroundRunDetail> {
        self.crew_preview_only()?;
        valid_id(run_id)?;
        let run = self
            .store
            .background_run(run_id)?
            .ok_or_else(|| CoreError::NotFound("background run".into()))?;
        let crew = self
            .store
            .background_crew(&run.background_id)?
            .ok_or_else(|| CoreError::NotFound("background crew".into()))?;
        let run = self.background_run_wire(run)?;
        let task_id = run.task_id.clone();
        Ok(wire::BackgroundRunDetail {
            crew_id: crew.id,
            name: redact(&crew.name),
            template: parse_wire(&crew.template)?,
            task_id,
            run,
        })
    }

    /// Opens a run of an enabled crew with the crew's budget. Not reachable over HTTP and fired by nothing yet: slice 4h's triggers
    /// call it.
    pub fn crew_background_start_run(&self, id: &str) -> Result<wire::BackgroundRun> {
        self.crew_preview_only()?;
        self.background_row(id)?;
        self.background_run_wire(self.store.start_background_run(id)?)
    }

    /// Adds what a run spent. Reaching its budget stops it with the reason `budget` and queues it for the person's review. One call
    /// adds at most one run's whole budget, and something.
    pub fn crew_background_spend(
        &self,
        run_id: &str,
        turns: u32,
        minutes: u32,
    ) -> Result<wire::BackgroundRun> {
        self.crew_preview_only()?;
        valid_id(run_id)?;
        if turns == 0 && minutes == 0 {
            return Err(CoreError::Invalid("spend something".into()));
        }
        if turns > TURNS_MAX || minutes > MINUTES_MAX {
            return Err(CoreError::Invalid(
                "that is more than a run may spend".into(),
            ));
        }
        self.background_run_wire(self.store.add_background_spend(run_id, turns, minutes)?)
    }

    /// Ends a run that is running: stopped for a reason other than the budget (that is `crew_background_spend`'s), or finished with
    /// work for review.
    pub fn crew_background_end_run(
        &self,
        run_id: &str,
        end: BackgroundEnd,
    ) -> Result<wire::BackgroundRun> {
        self.crew_preview_only()?;
        valid_id(run_id)?;
        let reason;
        let end = match end {
            BackgroundEnd::Stopped(why) => {
                reason = wire_name(&why);
                RunEnd::Stopped(&reason)
            }
            BackgroundEnd::NeedsReview => {
                RunEnd::NeedsReview("The run finished and has work to review.")
            }
        };
        self.background_run_wire(self.store.end_background_run(run_id, end)?)
    }

    /// The person's acknowledgement of one background run's waiting review: the wait is cleared and the run is returned as it now
    /// stands. The run keeps its state, its stop reason, its spend and why it waited, and the crew's state follows: a crew whose
    /// newest run finished with work reads idle once nothing waits. A run that is not waiting is refused plainly and nothing changes.
    pub fn background_acknowledge_review(&self, run_id: &str) -> Result<wire::BackgroundRun> {
        self.crew_preview_only()?;
        valid_id(run_id)?;
        self.background_run_wire(self.store.acknowledge_background_review(run_id, "user")?)
    }
}
