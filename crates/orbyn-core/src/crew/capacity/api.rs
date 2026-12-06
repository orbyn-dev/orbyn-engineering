//! Review capacity as the routes read and write it: the state a person sees, the coverage map and the person's own
//! settings. Preview only: with the flag off every call answers "not found", like the routes.

use std::collections::BTreeMap;

use orbyn_contracts as wire;

use super::{
    CapacitySettings, MergeProvenance, PausedKind, Priority, Sampling, StartDecision,
    area_coverage_files, coverage, plan_size, start_allowed, waiting_count,
};
use crate::app::Core;
use crate::crew::autopilot::valid_id;
use crate::error::{CoreError, Result};
use crate::util::unix_now;

/// Rows of the sampling plan shown to a person: batches of 1 to 4, 5 to 8, 9 to 12 and 13 to 16.
const PLAN_ROWS: u32 = 4;
const AREA_MAX: usize = 300;

fn valid_area(area: &str) -> Result<()> {
    let fine = !area.is_empty()
        && area.len() <= AREA_MAX
        && !area.chars().any(char::is_control)
        && !area.contains('\\')
        && area.split('/').count() <= 2
        && area
            .split('/')
            .all(|s| !s.is_empty() && s != "." && s != "..");
    if fine {
        Ok(())
    } else {
        Err(CoreError::Invalid("that area is not valid".into()))
    }
}

struct ProjectMergesProvenance {
    merges: Vec<crate::store::MergeRecord>,
    hunks: Vec<Vec<crate::store::StoredHunk>>,
    began: BTreeMap<String, i64>,
}

fn sampling_wire(sampling: Sampling) -> wire::CapacitySampling {
    match sampling {
        Sampling::Off => wire::CapacitySampling::Off,
        Sampling::OneInFour => wire::CapacitySampling::OneInFour,
    }
}

fn sampling_of(sampling: wire::CapacitySampling) -> Sampling {
    match sampling {
        wire::CapacitySampling::Off => Sampling::Off,
        wire::CapacitySampling::OneInFour => Sampling::OneInFour,
    }
}

fn priority_wire(priority: Priority) -> wire::CapacityPriority {
    match priority {
        Priority::High => wire::CapacityPriority::High,
        Priority::Medium => wire::CapacityPriority::Medium,
        Priority::Low => wire::CapacityPriority::Low,
    }
}

fn priority_of(priority: wire::CapacityPriority) -> Priority {
    match priority {
        wire::CapacityPriority::High => Priority::High,
        wire::CapacityPriority::Medium => Priority::Medium,
        wire::CapacityPriority::Low => Priority::Low,
    }
}

fn held_wire(row: crate::store::PausedStartRow) -> wire::HeldStart {
    wire::HeldStart {
        id: row.id,
        kind: match row.kind {
            PausedKind::CommentFix => wire::HeldStartKind::CommentFix,
            PausedKind::ReviewFix => wire::HeldStartKind::ReviewFix,
            PausedKind::EscapeCheck => wire::HeldStartKind::EscapeCheck,
            PausedKind::Background => wire::HeldStartKind::Background,
            PausedKind::Unknown => wire::HeldStartKind::Unknown,
        },
        key: row.key,
        state: if row.started {
            wire::HeldStartState::Started
        } else {
            wire::HeldStartState::Held
        },
        waiting: row.waiting,
        limit: row.limit,
        first_seen_unix: row.first_seen_unix,
        last_seen_unix: row.last_seen_unix,
        started_unix: row.started_unix,
    }
}

impl Core {
    /// A project's capacity settings and what the pause rule reads now. A new Low, Crew-started start is `paused`
    /// only when pausing is on and more merges wait than the limit.
    pub fn crew_capacity_state(&self, project_id: &str) -> Result<wire::CapacityState> {
        self.crew_preview_only()?;
        self.store.project(project_id)?;
        let settings = self.store.crew_capacity_settings(project_id)?;
        let waiting = waiting_count(&self.store.crew_waiting_merges_of_project(project_id)?);
        let paused = match start_allowed(settings, waiting, Priority::Low, true) {
            StartDecision::Paused { waiting, limit } if settings.pause_enabled => {
                Some(wire::PausedStart { waiting, limit })
            }
            _ => None,
        };
        let plan = (1..=PLAN_ROWS)
            .map(|row| {
                let to = row * 4;
                wire::SamplePlan {
                    from: to - 3,
                    to,
                    sampled: plan_size(Sampling::OneInFour, to),
                }
            })
            .collect();
        Ok(wire::CapacityState {
            project: project_id.to_owned(),
            waiting,
            limit: settings.limit,
            sampling: sampling_wire(settings.sampling),
            pause_enabled: settings.pause_enabled,
            settings_saved: self.store.crew_capacity_settings_saved(project_id)?,
            paused,
            plan,
            held: self
                .store
                .crew_paused_starts(project_id)?
                .into_iter()
                .map(held_wire)
                .collect(),
            picked: self.store.crew_picked_for_review(project_id)?,
        })
    }

    fn load_merges_with_provenance(&self, project_id: &str) -> Result<ProjectMergesProvenance> {
        self.store.project(project_id)?;
        let merges = self.store.crew_merges_of_project(project_id)?;
        let mut hunks = Vec::with_capacity(merges.len());
        let mut began = BTreeMap::new();
        for merge in &merges {
            hunks.push(self.store.crew_hunks_of_merge(merge.id)?);
            if !began.contains_key(&merge.repo)
                && let Some(at) = self.store.crew_provenance_began(&merge.repo)?
            {
                began.insert(merge.repo.clone(), at);
            }
        }
        Ok(ProjectMergesProvenance {
            merges,
            hunks,
            began,
        })
    }

    /// The project's review coverage since `since` (unix seconds, 0 for all). Merge-level review only.
    pub fn crew_review_coverage(
        &self,
        project_id: &str,
        since: i64,
    ) -> Result<wire::ReviewCoverage> {
        self.crew_preview_only()?;
        let loaded = self.load_merges_with_provenance(project_id)?;
        let items: Vec<_> = loaded
            .merges
            .iter()
            .zip(&loaded.hunks)
            .map(|(merge, hunks)| MergeProvenance { merge, hunks })
            .collect();
        let map = coverage(&items, &loaded.began, since);
        Ok(wire::ReviewCoverage {
            project: project_id.to_owned(),
            began_unix: map.began_unix,
            as_of_unix: unix_now(),
            merges: map.merges,
            not_measured_merges: map.not_measured_merges,
            agent_lines: map.agent_lines,
            reviewed_lines: map.reviewed_lines,
            in_queue_lines: map.in_queue_lines,
            areas: map
                .areas
                .into_iter()
                .map(|a| wire::AreaCoverage {
                    area: a.area,
                    merges: a.merges,
                    agent_lines: a.agent_lines,
                    reviewed_lines: a.reviewed_lines,
                    in_queue_lines: a.in_queue_lines,
                    not_measured_merges: a.not_measured_merges,
                })
                .collect(),
            engines: map
                .engines
                .into_iter()
                .map(|e| wire::EngineCoverage {
                    engine: e.engine,
                    model: e.model,
                    agent_lines: e.agent_lines,
                    reviewed_lines: e.reviewed_lines,
                })
                .collect(),
        })
    }

    /// Per-file review coverage inside one `area` since `since` (unix seconds, 0 for all).
    pub fn crew_capacity_coverage_area(
        &self,
        project_id: &str,
        area: &str,
        since: i64,
    ) -> Result<wire::AreaCoverageDetail> {
        self.crew_preview_only()?;
        valid_id(project_id)?;
        valid_area(area)?;
        if since < 0 {
            return Err(CoreError::Invalid("since is unix seconds".into()));
        }
        let loaded = self.load_merges_with_provenance(project_id)?;
        let items: Vec<_> = loaded
            .merges
            .iter()
            .zip(&loaded.hunks)
            .map(|(merge, hunks)| MergeProvenance { merge, hunks })
            .collect();
        let detail = area_coverage_files(&items, &loaded.began, area, since);
        Ok(wire::AreaCoverageDetail {
            project_id: project_id.to_owned(),
            area: area.to_owned(),
            since_unix: since,
            merges: detail.merges,
            agent_lines: detail.agent_lines,
            reviewed_lines: detail.reviewed_lines,
            in_queue_lines: detail.in_queue_lines,
            not_measured_merges: detail.not_measured_merges,
            files: detail
                .files
                .into_iter()
                .map(|f| wire::AreaFileCoverage {
                    path: f.path,
                    merges: f.merges,
                    agent_lines: f.agent_lines,
                    reviewed_lines: f.reviewed_lines,
                    in_queue_lines: f.in_queue_lines,
                    not_in_queue_lines: f.not_in_queue_lines,
                })
                .collect(),
            truncated: detail.truncated,
        })
    }

    /// A person's settings for one project. The route is person-only; nothing an agent can call reaches this.
    pub fn crew_set_capacity_settings(
        &self,
        input: &wire::CapacitySettingsInput,
    ) -> Result<wire::CapacityState> {
        self.crew_preview_only()?;
        self.store.set_crew_capacity_settings(
            &input.project,
            CapacitySettings {
                limit: input.limit,
                sampling: sampling_of(input.sampling),
                pause_enabled: input.pause_enabled,
            },
        )?;
        self.crew_capacity_state(&input.project)
    }

    /// A person sets a task's priority and whether Crew began it. A field left out stays as it is.
    pub fn crew_set_task_capacity(
        &self,
        task_id: &str,
        input: &wire::CapacityTaskInput,
    ) -> Result<wire::CapacityTaskAnswer> {
        self.crew_preview_only()?;
        let (priority, crew_started) = self.store.set_crew_task_capacity(
            task_id,
            input.priority.map(priority_of),
            input.crew_started,
        )?;
        Ok(wire::CapacityTaskAnswer {
            task: task_id.to_owned(),
            priority: priority_wire(priority),
            crew_started,
        })
    }
}
